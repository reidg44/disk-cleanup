//! Reclaimable size: the disk blocks a folder occupies that trashing it frees.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The result of measuring one folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Measurement {
    /// Bytes of disk blocks that trashing the folder frees.
    pub reclaimable_size: u64,
    /// Folders inside it that couldn't be read (their contents aren't counted).
    pub unreadable: usize,
    /// The unreadable folders the OS refused to let us read (denied
    /// folders, see `ScanReport::denied`).
    pub denied: Vec<PathBuf>,
}

/// Bytes per block in `st_blocks`, which POSIX fixes at 512.
const BLOCK_BYTES: u64 = 512;

/// The reclaimable size of one file from its (not followed) metadata: its
/// disk blocks, or nothing when another hardlink to it lives on, since
/// trashing this one frees none of its blocks.
pub(crate) fn of_file(meta: &fs::Metadata) -> u64 {
    if meta.nlink() > 1 {
        0
    } else {
        meta.blocks() * BLOCK_BYTES
    }
}

/// A hardlinked file met during the walk: links seen so far, of how many.
struct LinkedFile {
    seen: u64,
    links: u64,
    bytes: u64,
}

/// Hardlinked files met under one root, by device and inode.
type Linked = HashMap<(u64, u64), LinkedFile>;

/// Measures the reclaimable size of `root`, never following symlinks.
///
/// A hardlinked file counts once, and only when every link to it sits inside
/// `root`: if a link lives elsewhere (a pnpm or uv store, say), trashing `root`
/// frees none of its blocks.
pub(crate) fn measure(root: &Path) -> Measurement {
    measure_on(
        crate::pool::threads(),
        std::slice::from_ref(&root.to_path_buf()),
    )
    .pop()
    .unwrap_or_default()
}

/// [`measure`] for each of `roots`, side by side on the scan's threads, in
/// the order given. The roots must not overlap.
pub(crate) fn measure_all(roots: &[PathBuf]) -> Vec<Measurement> {
    measure_on(crate::pool::threads(), roots)
}

/// One thread's part of a [`measure_on`]: a partial measurement and
/// hardlink map per root.
struct ThreadPart {
    measured: Vec<Measurement>,
    linked: Vec<Linked>,
}

/// [`measure_all`] on `threads` threads. The result doesn't depend on
/// `threads`: each thread's partial sizes, unreadable counts, denied folders,
/// and hardlink counts are added up per root afterwards, and the denied
/// folders sorted.
fn measure_on(threads: usize, roots: &[PathBuf]) -> Vec<Measurement> {
    let seeds = roots.iter().cloned().enumerate().collect();
    let shares = crate::pool::run(
        threads,
        seeds,
        || ThreadPart {
            measured: vec![Measurement::default(); roots.len()],
            linked: std::iter::repeat_with(Linked::new)
                .take(roots.len())
                .collect(),
        },
        |(i, dir): (usize, PathBuf), share, more| {
            crate::progress::folder(&dir);
            let out = &mut share.measured[i];
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) => {
                    out.unreadable += 1;
                    if crate::scan::is_os_refusal(&e) {
                        out.denied.push(dir);
                    }
                    return;
                }
            };
            for entry in entries.flatten() {
                // DirEntry::metadata does not follow symlinks, so a symlink
                // counts only its own (tiny) inode and is never entered.
                let Ok(meta) = entry.metadata() else { continue };
                let bytes = meta.blocks() * BLOCK_BYTES;
                if meta.is_dir() {
                    out.reclaimable_size += bytes;
                    more.push((i, entry.path()));
                } else if meta.nlink() > 1 {
                    share.linked[i]
                        .entry((meta.dev(), meta.ino()))
                        .or_insert(LinkedFile {
                            seen: 0,
                            links: meta.nlink(),
                            bytes,
                        })
                        .seen += 1;
                } else {
                    out.reclaimable_size += bytes;
                }
            }
        },
    );
    let mut measured: Vec<Measurement> = roots
        .iter()
        .map(|root| Measurement {
            reclaimable_size: fs::symlink_metadata(root).map_or(0, |m| m.blocks() * BLOCK_BYTES),
            ..Measurement::default()
        })
        .collect();
    let mut linked: Vec<Linked> = std::iter::repeat_with(Linked::new)
        .take(roots.len())
        .collect();
    for share in shares {
        for (out, part) in measured.iter_mut().zip(share.measured) {
            out.reclaimable_size += part.reclaimable_size;
            out.unreadable += part.unreadable;
            out.denied.extend(part.denied);
        }
        for (all, part) in linked.iter_mut().zip(share.linked) {
            for (inode, file) in part {
                all.entry(inode)
                    .and_modify(|f| f.seen += file.seen)
                    .or_insert(file);
            }
        }
    }
    for (out, files) in measured.iter_mut().zip(linked) {
        out.reclaimable_size += files
            .values()
            .filter(|f| f.seen >= f.links)
            .map(|f| f.bytes)
            .sum::<u64>();
        out.denied.sort();
    }
    measured
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::Write as _;

    use tempfile::TempDir;

    use super::*;

    fn write(path: &Path, len: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create(path)
            .unwrap()
            .write_all(&vec![7; len])
            .unwrap();
    }

    fn blocks(path: &Path) -> u64 {
        fs::symlink_metadata(path).unwrap().blocks() * BLOCK_BYTES
    }

    /// Two roots, many folders each so every thread gets some, with
    /// hardlinks inside one root, across roots, and to a store outside both.
    /// Returns the roots and their expected reclaimable sizes.
    fn tree(base: &Path) -> (Vec<PathBuf>, Vec<u64>) {
        let (a, b, store) = (base.join("a"), base.join("b"), base.join("store"));
        for i in 0..40 {
            write(&a.join(format!("d{i}/e/f")), 3_000);
        }
        // Three links, all inside `a`: counted once, in `a`.
        write(&a.join("d0/linked"), 90_000);
        fs::hard_link(a.join("d0/linked"), a.join("d39/e/linked")).unwrap();
        fs::hard_link(a.join("d0/linked"), a.join("d20/linked")).unwrap();
        // Linked from `a` to `b`, and from a store to `b`: counted nowhere.
        write(&a.join("d5/shared"), 90_000);
        fs::create_dir_all(b.join("x")).unwrap();
        fs::hard_link(a.join("d5/shared"), b.join("x/shared")).unwrap();
        write(&store.join("big"), 90_000);
        fs::hard_link(store.join("big"), b.join("big")).unwrap();
        write(&b.join("x/own"), 5_000);
        let expected = vec![
            blocks_by_hand(&a) + blocks(&a.join("d0/linked")),
            blocks_by_hand(&b),
        ];
        (vec![a, b], expected)
    }

    /// Every folder's and single-link file's blocks under `dir`, by hand.
    fn blocks_by_hand(dir: &Path) -> u64 {
        let mut total = blocks(dir);
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                total += blocks_by_hand(&path);
            } else if meta.nlink() == 1 {
                total += meta.blocks() * BLOCK_BYTES;
            }
        }
        total
    }

    #[test]
    fn the_same_sizes_on_one_thread_or_eight() {
        let dir = TempDir::new().unwrap();
        let (roots, expected) = tree(dir.path());
        for threads in [1, 2, 8] {
            let sizes: Vec<u64> = measure_on(threads, &roots)
                .iter()
                .map(|m| m.reclaimable_size)
                .collect();
            assert_eq!(sizes, expected, "{threads} threads");
        }
    }

    #[test]
    fn unreadable_folders_are_counted_whatever_the_thread_count() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("r");
        for i in 0..20 {
            write(&root.join(format!("d{i}/x")), 10);
        }
        for i in [3, 11, 17] {
            fs::set_permissions(
                root.join(format!("d{i}")),
                fs::Permissions::from_mode(0o000),
            )
            .unwrap();
        }
        let results: Vec<usize> = [1, 8]
            .iter()
            .map(|&t| measure_on(t, std::slice::from_ref(&root))[0].unreadable)
            .collect();
        for i in [3, 11, 17] {
            fs::set_permissions(
                root.join(format!("d{i}")),
                fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        assert_eq!(results, vec![3, 3]);
    }
}
