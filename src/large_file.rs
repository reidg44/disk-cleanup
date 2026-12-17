//! Large files: irreplaceable clutter. The scan walk flags files of at least
//! `large_file_min` under the scan roots (see `scan`); this module also finds
//! unopened downloads, sizeable files in `~/Downloads` left unopened for a
//! while (the `stale_download_*` config keys).

use std::fs::{self, DirEntry};
use std::path::Path;
use std::time::SystemTime;

use crate::exclude::Excludes;
use crate::progress::{self, Phase};
use crate::reclaimable;
use crate::scan::{Candidate, ClutterKind, Found, ScanReport, walk_tree};

/// Default `large_file_min`: 1 GB.
pub const DEFAULT_LARGE_FILE_MIN: u64 = 1_000_000_000;
/// Default `stale_download_min`: 100 MB.
pub const DEFAULT_STALE_DOWNLOAD_MIN: u64 = 100_000_000;
/// Default `stale_download_days`: 90.
pub const DEFAULT_STALE_DOWNLOAD_DAYS: u64 = 90;

/// `entry` as a large file when it is a regular file (never a symlink) whose
/// reclaimable size is at least `min`.
pub(crate) fn large_file(entry: &DirEntry, min: u64) -> Option<Candidate> {
    // DirEntry::metadata does not follow symlinks.
    let meta = entry.metadata().ok().filter(fs::Metadata::is_file)?;
    let reclaimable_size = reclaimable::of_file(&meta);
    (reclaimable_size >= min).then(|| Candidate {
        clutter_kind: ClutterKind::LargeFile,
        path: entry.path(),
        reclaimable_size,
        owners: Vec::new(),
        in_use: false,
        never_pre_ticked: None,
    })
}

/// When the file was last opened or changed, whichever is later.
fn last_used(meta: &fs::Metadata) -> Option<SystemTime> {
    match (meta.accessed().ok(), meta.modified().ok()) {
        (Some(a), Some(m)) => Some(a.max(m)),
        (a, m) => a.or(m),
    }
}

/// Walks `downloads` and returns its unopened downloads as large files,
/// largest first: files of at least `min` reclaimable size, last opened and
/// last changed before `cutoff`.
///
/// Like the scan, never follows symlinks, never enters an exclude or a build
/// artifact, and changes nothing. A missing folder finds nothing.
#[must_use]
pub fn find_unopened_downloads(
    downloads: &Path,
    excludes: &Excludes,
    min: u64,
    cutoff: SystemTime,
) -> ScanReport {
    progress::phase(&Phase::Downloads(downloads.to_path_buf()));
    walk_tree(downloads, excludes, |found, report| {
        let Found::File(entry) = found else { return };
        let unopened = entry
            .metadata()
            .ok()
            .and_then(|meta| last_used(&meta))
            .is_some_and(|used| used < cutoff);
        if unopened && let Some(candidate) = large_file(entry, min) {
            report.candidates.push(candidate);
        }
    })
}
