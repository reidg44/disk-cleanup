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

/// Measures the reclaimable size of `root`, never following symlinks.
///
/// A hardlinked file counts once, and only when every link to it sits inside
/// `root`: if a link lives elsewhere (a pnpm or uv store, say), trashing `root`
/// frees none of its blocks.
pub(crate) fn measure(root: &Path) -> Measurement {
    let mut out = Measurement::default();
    let mut linked: HashMap<(u64, u64), LinkedFile> = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    if let Ok(meta) = fs::symlink_metadata(root) {
        out.reclaimable_size += meta.blocks() * BLOCK_BYTES;
    }
    while let Some(dir) = stack.pop() {
        crate::progress::folder(&dir);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                out.unreadable += 1;
                if crate::scan::is_os_refusal(&e) {
                    out.denied.push(dir);
                }
                continue;
            }
        };
        for entry in entries.flatten() {
            // DirEntry::metadata does not follow symlinks, so a symlink counts
            // only its own (tiny) inode and is never entered.
            let Ok(meta) = entry.metadata() else { continue };
            let bytes = meta.blocks() * BLOCK_BYTES;
            if meta.is_dir() {
                out.reclaimable_size += bytes;
                stack.push(entry.path());
            } else if meta.nlink() > 1 {
                linked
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
    }
    out.reclaimable_size += linked
        .values()
        .filter(|f| f.seen >= f.links)
        .map(|f| f.bytes)
        .sum::<u64>();
    out
}
