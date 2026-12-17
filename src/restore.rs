//! Putting trashed candidates back where they were, from the history. Only
//! ever renames out of the Trash, and never onto something that exists.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::history::HistoryEntry;
use crate::reclaimable;

/// Which trashed candidates to put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    /// Everything the last `clean` run trashed.
    LastRun,
    /// Everything in the history.
    All,
    /// These original paths.
    Paths(Vec<PathBuf>),
}

/// One candidate put back (or that a dry run would put back).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// Where it was, and is again.
    pub path: PathBuf,
    /// Where it was in the Trash.
    pub from: PathBuf,
    /// Its reclaimable size when it was trashed.
    pub reclaimable_size: u64,
}

/// What a restore did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// Candidates put back.
    pub restored: Vec<Restored>,
    /// Candidates left in the Trash because something is at their path now.
    pub already_there: Vec<Restored>,
    /// Candidates no longer in the Trash (emptied, or already put back).
    pub not_in_trash: Vec<PathBuf>,
    /// Candidates trashed before the history said where they landed, with
    /// more than one item in the Trash that could be them.
    pub ambiguous: Vec<PathBuf>,
    /// Paths asked for that the history doesn't list.
    pub not_in_history: Vec<PathBuf>,
    /// Candidates that failed to move back, with the reason.
    pub failed: Vec<(PathBuf, String)>,
    /// Why the Trash couldn't be listed, when finding an older candidate
    /// needed it (on macOS: Full Disk Access).
    pub trash_unreadable: Option<String>,
}

impl RestoreOutcome {
    /// Whether anything failed to move back, or couldn't be looked for.
    #[must_use]
    pub fn had_errors(&self) -> bool {
        !self.failed.is_empty() || self.trash_unreadable.is_some()
    }
}

/// Puts back the candidates `which` picks from the history `entries`.
/// `trash_items` is the folder trashed items sit in (`~/.Trash` on macOS),
/// searched for entries that don't say where they landed: an item there
/// named like the candidate whose reclaimable size matches exactly is it,
/// unless more than one does. With `dry_run`, nothing moves.
#[must_use]
pub fn restore(
    entries: &[HistoryEntry],
    which: &Which,
    trash_items: &Path,
    dry_run: bool,
) -> RestoreOutcome {
    let mut outcome = RestoreOutcome::default();
    let mut finder = Finder::new(trash_items);
    for entry in select(entries, which, &mut outcome.not_in_history) {
        let from = match &entry.trashed_to {
            Some(landed) if landed.symlink_metadata().is_ok() => landed.clone(),
            Some(_) => {
                outcome.not_in_trash.push(entry.path.clone());
                continue;
            }
            None => match finder.find(entry) {
                Ok(Found::One(from)) => from,
                Ok(Found::None) => {
                    outcome.not_in_trash.push(entry.path.clone());
                    continue;
                }
                Ok(Found::Several) => {
                    outcome.ambiguous.push(entry.path.clone());
                    continue;
                }
                Err(why) => {
                    outcome.trash_unreadable.get_or_insert(why);
                    continue;
                }
            },
        };
        let item = Restored {
            path: entry.path.clone(),
            from,
            reclaimable_size: entry.reclaimable_size,
        };
        if item.path.symlink_metadata().is_ok() {
            outcome.already_there.push(item);
        } else if dry_run {
            outcome.restored.push(item);
        } else {
            match move_back(&item.from, &item.path, trash_items) {
                Ok(()) => outcome.restored.push(item),
                Err(e) => outcome.failed.push((item.path, e.to_string())),
            }
        }
    }
    outcome
}

/// Whether a candidate the history lists can be put back now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restorability {
    /// It is in the Trash and nothing is at its path.
    Ready,
    /// Something is at its path now, so it stays in the Trash.
    PathTaken,
    /// It is no longer in the Trash (emptied, or already put back).
    NotInTrash,
    /// More than one item in the Trash could be it.
    Ambiguous,
}

/// One candidate the history lists (its latest entry) and whether it can be
/// put back now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restorable {
    /// The candidate's latest history entry.
    pub entry: HistoryEntry,
    /// Whether it can be put back now.
    pub state: Restorability,
}

/// Every candidate the history lists, by its latest entry, oldest first,
/// with whether it can be put back now: a dry run of restoring them all, so
/// nothing moves. The second value is why the Trash couldn't be listed (see
/// [`RestoreOutcome::trash_unreadable`]); the entries that needed it are left
/// out.
#[must_use]
pub fn restorable(
    entries: &[HistoryEntry],
    trash_items: &Path,
) -> (Vec<Restorable>, Option<String>) {
    let outcome = restore(entries, &Which::All, trash_items, true);
    let mut states: HashMap<&Path, Restorability> = HashMap::new();
    for item in &outcome.restored {
        states.insert(&item.path, Restorability::Ready);
    }
    for item in &outcome.already_there {
        states.insert(&item.path, Restorability::PathTaken);
    }
    for path in &outcome.not_in_trash {
        states.insert(path, Restorability::NotInTrash);
    }
    for path in &outcome.ambiguous {
        states.insert(path, Restorability::Ambiguous);
    }
    let items = select(entries, &Which::All, &mut Vec::new())
        .into_iter()
        .filter_map(|entry| {
            let state = *states.get(entry.path.as_path())?;
            Some(Restorable {
                entry: entry.clone(),
                state,
            })
        })
        .collect();
    (items, outcome.trash_unreadable)
}

/// The entries `which` picks, the latest per path, oldest first. Paths the
/// history doesn't list go to `not_in_history`.
fn select<'a>(
    entries: &'a [HistoryEntry],
    which: &Which,
    not_in_history: &mut Vec<PathBuf>,
) -> Vec<&'a HistoryEntry> {
    let mut latest: HashMap<&Path, usize> = HashMap::new();
    for (i, entry) in entries.iter().enumerate() {
        latest.insert(&entry.path, i);
    }
    let picked = |entry: &HistoryEntry| match which {
        Which::All => true,
        Which::LastRun => entries.last().is_some_and(|last| last.time == entry.time),
        Which::Paths(paths) => paths.contains(&entry.path),
    };
    if let Which::Paths(paths) = which {
        not_in_history.extend(
            paths
                .iter()
                .filter(|p| !latest.contains_key(p.as_path()))
                .cloned(),
        );
    }
    let mut chosen: Vec<usize> = latest
        .into_values()
        .filter(|&i| picked(&entries[i]))
        .collect();
    chosen.sort_unstable();
    chosen.into_iter().map(|i| &entries[i]).collect()
}

/// What a search of the Trash found for one candidate.
enum Found {
    One(PathBuf),
    None,
    Several,
}

/// Finds candidates in the Trash by name and reclaimable size. Lists the
/// Trash once, measures each item at most once, and never hands out the same
/// item twice.
struct Finder<'a> {
    trash_items: &'a Path,
    names: Option<Result<Vec<PathBuf>, String>>,
    sizes: HashMap<PathBuf, u64>,
    claimed: HashSet<PathBuf>,
}

impl<'a> Finder<'a> {
    fn new(trash_items: &'a Path) -> Self {
        Self {
            trash_items,
            names: None,
            sizes: HashMap::new(),
            claimed: HashSet::new(),
        }
    }

    fn find(&mut self, entry: &HistoryEntry) -> Result<Found, String> {
        let Some(base) = entry.path.file_name().and_then(|n| n.to_str()) else {
            return Ok(Found::None);
        };
        let trash_items = self.trash_items;
        let items = self
            .names
            .get_or_insert_with(|| list(trash_items))
            .as_ref()
            .map_err(Clone::clone)?;
        let mut matches = Vec::new();
        for item in items {
            if self.claimed.contains(item) || !trash_name_matches(item, base) {
                continue;
            }
            let size = *self
                .sizes
                .entry(item.clone())
                .or_insert_with(|| measure(item));
            if size == entry.reclaimable_size {
                matches.push(item.clone());
            }
        }
        Ok(match matches.len() {
            0 => Found::None,
            1 => {
                let one = matches.remove(0);
                self.claimed.insert(one.clone());
                Found::One(one)
            }
            _ => Found::Several,
        })
    }
}

/// The reclaimable size of a Trash item, measured as the scan measured it:
/// a folder walked, a file (a large file) on its own.
fn measure(item: &Path) -> u64 {
    match fs::symlink_metadata(item) {
        Ok(meta) if meta.is_file() => reclaimable::of_file(&meta),
        _ => reclaimable::measure(item).reclaimable_size,
    }
}

/// Every item in the Trash folder.
fn list(trash_items: &Path) -> Result<Vec<PathBuf>, String> {
    match fs::read_dir(trash_items) {
        Ok(read) => Ok(read.flatten().map(|e| e.path()).collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("can't list {}: {e}", trash_items.display())),
    }
}

/// Whether the Trash item `item` could be a candidate named `base`: the same
/// name, or the name plus what the Trash adds when the name is taken (macOS:
/// the time it was trashed, ` 18-15-08-123` or Finder's ` 9.24.45 PM`;
/// Linux: `.2`).
fn trash_name_matches(item: &Path, base: &str) -> bool {
    let Some(name) = item.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some(rest) = name.strip_prefix(base) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let suffix = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('.'));
    let suffix = suffix.map(|s| {
        s.strip_suffix(" AM")
            .or_else(|| s.strip_suffix(" PM"))
            .unwrap_or(s)
    });
    suffix.is_some_and(|s| {
        s.starts_with(|c: char| c.is_ascii_digit())
            && s.chars()
                .all(|c| c.is_ascii_digit() || c == '-' || c == '.')
    })
}

/// Renames `from` back to `to`, creating `to`'s parent folders. On Linux it
/// also drops the item's `.trashinfo`, which now describes nothing.
fn move_back(from: &Path, to: &Path, trash_items: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(from, to)?;
    if cfg!(not(target_os = "macos"))
        && from.parent() == Some(trash_items)
        && let (Some(trash), Some(name)) = (trash_items.parent(), from.file_name())
    {
        let mut info = name.to_os_string();
        info.push(".trashinfo");
        let _ = fs::remove_file(trash.join("info").join(info)); // trashinfo cleanup
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::ClutterKind;
    use tempfile::TempDir;

    fn entry(path: &Path, size: u64, time: &str, trashed_to: Option<&Path>) -> HistoryEntry {
        HistoryEntry {
            path: path.to_path_buf(),
            clutter_kind: ClutterKind::BuildArtifact,
            reclaimable_size: size,
            time: time.into(),
            trashed_to: trashed_to.map(Path::to_path_buf),
        }
    }

    /// A folder at `path` holding one file of `len` bytes; returns its
    /// reclaimable size.
    fn folder(path: &Path, len: usize) -> u64 {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("f"), vec![b'x'; len]).unwrap();
        reclaimable::measure(path).reclaimable_size
    }

    #[test]
    fn puts_back_the_last_run_from_where_it_landed() {
        let dir = TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        let old = dir.path().join("p/old/target");
        let new = dir.path().join("p/new/target");
        folder(&trash.join("target"), 10);
        folder(&trash.join("target 18-15-08-123"), 10);
        let entries = [
            entry(&old, 1, "t1", Some(&trash.join("target"))),
            entry(&new, 1, "t2", Some(&trash.join("target 18-15-08-123"))),
        ];

        let outcome = restore(&entries, &Which::LastRun, &trash, false);

        assert_eq!(outcome.restored.len(), 1);
        assert!(new.join("f").is_file(), "created the parent folders too");
        assert!(!old.exists());
        assert!(trash.join("target").is_dir());
        assert!(!outcome.had_errors());
    }

    #[test]
    fn restorable_says_what_can_go_back_and_moves_nothing() {
        let dir = TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        let ready = dir.path().join("a/target");
        let taken = dir.path().join("b/target");
        let gone = dir.path().join("c/target");
        folder(&trash.join("target"), 10);
        folder(&trash.join("target 2"), 10);
        folder(&taken, 5);
        let entries = [
            // An older entry for the same path: only the latest counts.
            entry(&ready, 1, "t0", Some(&trash.join("old"))),
            entry(&ready, 1, "t1", Some(&trash.join("target"))),
            entry(&taken, 1, "t1", Some(&trash.join("target 2"))),
            entry(&gone, 1, "t2", Some(&trash.join("emptied"))),
        ];

        let (items, unreadable) = restorable(&entries, &trash);

        let states: Vec<(&Path, &str, Restorability)> = items
            .iter()
            .map(|r| (r.entry.path.as_path(), r.entry.time.as_str(), r.state))
            .collect();
        assert_eq!(
            states,
            vec![
                (ready.as_path(), "t1", Restorability::Ready),
                (taken.as_path(), "t1", Restorability::PathTaken),
                (gone.as_path(), "t2", Restorability::NotInTrash),
            ]
        );
        assert_eq!(unreadable, None);
        assert!(!ready.exists(), "nothing moved");
        assert!(trash.join("target/f").is_file());
    }

    #[test]
    fn never_overwrites_and_skips_what_is_gone() {
        let dir = TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        let back = dir.path().join("a/node_modules");
        folder(&trash.join("node_modules"), 10);
        folder(&back, 5);
        let gone = dir.path().join("b/node_modules");
        let entries = [
            entry(&back, 1, "t", Some(&trash.join("node_modules"))),
            entry(&gone, 1, "t", Some(&trash.join("emptied"))),
        ];

        let outcome = restore(&entries, &Which::All, &trash, false);

        assert_eq!(outcome.already_there.len(), 1);
        assert_eq!(outcome.not_in_trash, vec![gone]);
        assert!(trash.join("node_modules/f").is_file(), "left in the Trash");
        assert_eq!(fs::read(back.join("f")).unwrap().len(), 5, "untouched");
    }

    #[test]
    fn finds_older_entries_by_name_and_size() {
        let dir = TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        let small = folder(&trash.join(".venv 18-15-08-001"), 10);
        let big = folder(&trash.join(".venv"), 100_000);
        folder(&trash.join(".venv-other"), 10);
        let (a, b) = (dir.path().join("a/.venv"), dir.path().join("b/.venv"));
        let entries = [entry(&a, big, "t", None), entry(&b, small, "t", None)];

        let outcome = restore(&entries, &Which::All, &trash, false);

        assert_eq!(outcome.restored.len(), 2, "{outcome:?}");
        assert_eq!(fs::read(a.join("f")).unwrap().len(), 100_000);
        assert_eq!(fs::read(b.join("f")).unwrap().len(), 10);
        assert!(trash.join(".venv-other").is_dir(), "not a Trash rename");
    }

    #[test]
    fn two_items_of_the_same_name_and_size_are_left_alone() {
        let dir = TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        let size = folder(&trash.join("target"), 10);
        folder(&trash.join("target 18-15-08-001"), 10);
        let a = dir.path().join("a/target");
        let outcome = restore(&[entry(&a, size, "t", None)], &Which::All, &trash, false);
        assert_eq!(outcome.ambiguous, vec![a.clone()]);
        assert!(!a.exists());
    }

    #[test]
    fn a_dry_run_moves_nothing() {
        let dir = TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        folder(&trash.join("target"), 10);
        let a = dir.path().join("a/target");
        let entries = [entry(&a, 1, "t", Some(&trash.join("target")))];
        let outcome = restore(&entries, &Which::LastRun, &trash, true);
        assert_eq!(outcome.restored.len(), 1);
        assert!(!a.exists());
        assert!(trash.join("target").is_dir());
    }

    #[test]
    fn named_paths_pick_their_latest_entry() {
        let dir = TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        folder(&trash.join("target 2"), 10);
        let a = dir.path().join("a/target");
        let unknown = dir.path().join("nope");
        let entries = [
            entry(&a, 1, "t1", Some(&trash.join("emptied"))),
            entry(&dir.path().join("b/target"), 1, "t2", None),
            entry(&a, 1, "t2", Some(&trash.join("target 2"))),
        ];
        let which = Which::Paths(vec![a.clone(), unknown.clone()]);
        let outcome = restore(&entries, &which, &trash, false);
        assert_eq!(outcome.restored.len(), 1);
        assert!(a.join("f").is_file());
        assert_eq!(outcome.not_in_history, vec![unknown]);
    }

    #[test]
    fn an_unlistable_trash_is_reported() {
        let dir = TempDir::new().unwrap();
        let not_a_folder = dir.path().join("Trash");
        fs::write(&not_a_folder, "").unwrap();
        let a = dir.path().join("a/target");
        let outcome = restore(
            &[entry(&a, 1, "t", None)],
            &Which::All,
            &not_a_folder,
            false,
        );
        assert!(outcome.trash_unreadable.is_some());
        assert!(outcome.had_errors());
    }

    #[test]
    fn trash_names_match_only_trash_renames() {
        let item = |name: &str| PathBuf::from("/T").join(name);
        assert!(trash_name_matches(&item("target"), "target"));
        assert!(trash_name_matches(&item("target 18-15-08-123"), "target"));
        assert!(trash_name_matches(&item("target.2"), "target"));
        assert!(trash_name_matches(&item("target 9.24.45 PM"), "target"));
        assert!(!trash_name_matches(&item("target-old"), "target"));
        assert!(!trash_name_matches(&item("target copy"), "target"));
        assert!(!trash_name_matches(&item("target "), "target"));
        assert!(!trash_name_matches(&item("target PM"), "target"));
    }
}
