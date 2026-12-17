//! Scan records: one JSON line per scan, in
//! `~/.local/state/disk-cleanup/scans.jsonl` (or under `$XDG_STATE_HOME`),
//! next to the history. Each line holds the scan's time, its scan roots, and
//! the reclaimable size per clutter kind, so `scan` can say what grew since
//! the last scan of the same roots.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::scan::{ClutterKind, ScanReport};

/// Writing drops scan records older than this many days.
pub const KEEP_DAYS: u64 = 365;

/// Where the scan records live: `$XDG_STATE_HOME/disk-cleanup/scans.jsonl`
/// when that variable holds an absolute path, otherwise
/// `~/.local/state/disk-cleanup/scans.jsonl`.
#[must_use]
pub fn default_path(home: &Path, xdg_state_home: Option<&OsStr>) -> PathBuf {
    crate::xdg::base_dir(home, xdg_state_home, ".local/state").join("disk-cleanup/scans.jsonl")
}

/// One value per clutter kind, written as an object keyed by the kind's JSON
/// name (`build_artifact`, …). A kind missing from a line reads as the
/// default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerKind<T> {
    /// Build artifacts.
    pub build_artifact: T,
    /// Tool caches.
    pub tool_cache: T,
    /// App caches.
    pub app_cache: T,
    /// Large files.
    pub large_file: T,
}

impl<T: Copy> PerKind<T> {
    /// The value for `kind`.
    #[must_use]
    pub fn get(&self, kind: ClutterKind) -> T {
        match kind {
            ClutterKind::BuildArtifact => self.build_artifact,
            ClutterKind::ToolCache => self.tool_cache,
            ClutterKind::AppCache => self.app_cache,
            ClutterKind::LargeFile => self.large_file,
        }
    }

    fn get_mut(&mut self, kind: ClutterKind) -> &mut T {
        match kind {
            ClutterKind::BuildArtifact => &mut self.build_artifact,
            ClutterKind::ToolCache => &mut self.tool_cache,
            ClutterKind::AppCache => &mut self.app_cache,
            ClutterKind::LargeFile => &mut self.large_file,
        }
    }
}

/// One line of `scans.jsonl`: what one scan found, per clutter kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanRecord {
    /// When the scan ran (UTC, RFC 3339).
    pub time: String,
    /// The scan roots it searched, sorted.
    pub scan_roots: Vec<PathBuf>,
    /// The reclaimable size of its candidates, per clutter kind.
    pub reclaimable_size: PerKind<u64>,
}

impl ScanRecord {
    /// The record of `report`, a scan of `scan_roots` that ran at `time`.
    #[must_use]
    pub fn new(report: &ScanReport, scan_roots: &[PathBuf], time: SystemTime) -> Self {
        let mut reclaimable_size = PerKind::<u64>::default();
        for c in &report.candidates {
            let size = reclaimable_size.get_mut(c.clutter_kind);
            *size = size.saturating_add(c.reclaimable_size);
        }
        Self {
            time: humantime::format_rfc3339_seconds(time).to_string(),
            scan_roots: sorted(scan_roots),
            reclaimable_size,
        }
    }

    fn parsed_time(&self) -> Option<SystemTime> {
        humantime::parse_rfc3339(&self.time).ok()
    }
}

/// How each clutter kind's reclaimable size changed between two scans of
/// the same scan roots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SinceLastScan {
    /// When the earlier scan ran (UTC, RFC 3339).
    pub time: String,
    /// The change in bytes per clutter kind: positive grew, negative shrank.
    pub change: PerKind<i64>,
}

impl SinceLastScan {
    /// What changed from `earlier` to `latest`.
    #[must_use]
    pub fn between(earlier: &ScanRecord, latest: &ScanRecord) -> Self {
        let mut change = PerKind::<i64>::default();
        for kind in ClutterKind::ALL {
            let delta = i128::from(latest.reclaimable_size.get(kind))
                - i128::from(earlier.reclaimable_size.get(kind));
            *change.get_mut(kind) =
                i64::try_from(delta).unwrap_or(if delta < 0 { i64::MIN } else { i64::MAX });
        }
        Self {
            time: earlier.time.clone(),
            change,
        }
    }
}

/// The scan records file.
#[derive(Debug, Clone)]
pub struct ScanRecords {
    file: PathBuf,
}

impl ScanRecords {
    /// The scan records kept in `file`. Nothing is written until
    /// [`ScanRecords::record`].
    #[must_use]
    pub fn new(file: PathBuf) -> Self {
        Self { file }
    }

    /// The file these records live in.
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Every record, oldest first. A missing file has none; a line that
    /// doesn't parse is skipped.
    ///
    /// # Errors
    ///
    /// When the file exists but can't be read.
    pub fn records(&self) -> io::Result<Vec<ScanRecord>> {
        let text = match fs::read_to_string(&self.file) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        Ok(text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect())
    }

    /// The newest record of a scan of exactly `scan_roots` (in any order).
    ///
    /// # Errors
    ///
    /// When the file exists but can't be read.
    pub fn latest_for(&self, scan_roots: &[PathBuf]) -> io::Result<Option<ScanRecord>> {
        let roots = sorted(scan_roots);
        Ok(self
            .records()?
            .into_iter()
            .rev()
            .find(|r| sorted(&r.scan_roots) == roots))
    }

    /// Adds `record` as the newest line and drops lines older than
    /// [`KEEP_DAYS`] before `now`, and lines that don't parse. Creates the
    /// file and its folders if needed. Writes a new file beside it and
    /// renames it into place, so a failed write leaves the old one whole.
    ///
    /// # Errors
    ///
    /// When the file can't be read, or the folder or file can't be written.
    pub fn record(&self, record: &ScanRecord, now: SystemTime) -> io::Result<()> {
        let cutoff = now
            .checked_sub(Duration::from_hours(KEEP_DAYS * 24))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let mut text = String::new();
        let kept = self
            .records()?
            .into_iter()
            .filter(|r| r.parsed_time().is_some_and(|t| t >= cutoff));
        for r in kept.chain(std::iter::once(record.clone())) {
            text.push_str(&serde_json::to_string(&r).map_err(io::Error::other)?);
            text.push('\n');
        }
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut new_file = self.file.clone().into_os_string();
        new_file.push(".new");
        fs::write(&new_file, text)?;
        fs::rename(&new_file, &self.file)
    }
}

fn sorted(scan_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = scan_roots.to_vec();
    roots.sort();
    roots.dedup();
    roots
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Candidate;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    const DAY: u64 = 24 * 3600;
    const NOW: u64 = 1_765_000_000;

    fn candidate(kind: ClutterKind, size: u64) -> Candidate {
        Candidate {
            clutter_kind: kind,
            path: PathBuf::from("/p"),
            reclaimable_size: size,
            owners: Vec::new(),
            in_use: false,
            never_pre_ticked: None,
        }
    }

    fn report(candidates: Vec<Candidate>) -> ScanReport {
        ScanReport {
            candidates,
            ..ScanReport::default()
        }
    }

    fn record_of(sizes: &[(ClutterKind, u64)], roots: &[&str], time: SystemTime) -> ScanRecord {
        let candidates = sizes.iter().map(|&(k, s)| candidate(k, s)).collect();
        let roots: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
        ScanRecord::new(&report(candidates), &roots, time)
    }

    #[test]
    fn default_path_sits_beside_the_history() {
        let home = Path::new("/home/u");
        assert_eq!(
            default_path(home, None),
            PathBuf::from("/home/u/.local/state/disk-cleanup/scans.jsonl")
        );
        assert_eq!(
            default_path(home, Some(OsStr::new("/s"))),
            PathBuf::from("/s/disk-cleanup/scans.jsonl")
        );
    }

    #[test]
    fn a_record_sums_reclaimable_size_per_clutter_kind() {
        let record = record_of(
            &[
                (ClutterKind::BuildArtifact, 5),
                (ClutterKind::BuildArtifact, 7),
                (ClutterKind::AppCache, 3),
            ],
            &["/b", "/a"],
            at(NOW),
        );
        assert_eq!(record.reclaimable_size.build_artifact, 12);
        assert_eq!(record.reclaimable_size.app_cache, 3);
        assert_eq!(record.reclaimable_size.tool_cache, 0);
        assert_eq!(
            record.scan_roots,
            [PathBuf::from("/a"), PathBuf::from("/b")]
        );
        let line: serde_json::Value = serde_json::to_value(&record).unwrap();
        assert_eq!(line["time"], "2025-12-06T05:46:40Z");
        assert_eq!(line["reclaimable_size"]["build_artifact"], 12);
        assert_eq!(line["scan_roots"][0], "/a");
    }

    #[test]
    fn since_last_scan_is_the_change_per_kind() {
        let earlier = record_of(
            &[
                (ClutterKind::BuildArtifact, 100),
                (ClutterKind::ToolCache, 50),
            ],
            &["/a"],
            at(NOW - DAY),
        );
        let now = record_of(
            &[
                (ClutterKind::BuildArtifact, 300),
                (ClutterKind::ToolCache, 20),
            ],
            &["/a"],
            at(NOW),
        );
        let since = SinceLastScan::between(&earlier, &now);
        assert_eq!(since.time, earlier.time);
        assert_eq!(since.change.build_artifact, 200);
        assert_eq!(since.change.tool_cache, -30);
        assert_eq!(since.change.large_file, 0);
    }

    #[test]
    fn latest_for_matches_only_the_same_scan_roots() {
        let dir = tempfile::TempDir::new().unwrap();
        let records = ScanRecords::new(dir.path().join("state/scans.jsonl"));
        assert_eq!(records.latest_for(&[PathBuf::from("/a")]).unwrap(), None);
        let first = record_of(&[(ClutterKind::LargeFile, 1)], &["/a"], at(NOW - 2 * DAY));
        let other = record_of(&[(ClutterKind::LargeFile, 2)], &["/b"], at(NOW - DAY));
        let both = record_of(&[(ClutterKind::LargeFile, 3)], &["/a", "/b"], at(NOW));
        records.record(&first, at(NOW - 2 * DAY)).unwrap();
        records.record(&other, at(NOW - DAY)).unwrap();
        records.record(&both, at(NOW)).unwrap();
        let a = [PathBuf::from("/a")];
        assert_eq!(records.latest_for(&a).unwrap(), Some(first));
        let ba = [PathBuf::from("/b"), PathBuf::from("/a")];
        assert_eq!(records.latest_for(&ba).unwrap(), Some(both));
    }

    #[test]
    fn writing_drops_lines_older_than_a_year_and_bad_lines() {
        let dir = tempfile::TempDir::new().unwrap();
        let records = ScanRecords::new(dir.path().join("scans.jsonl"));
        let old = record_of(&[], &["/a"], at(NOW - (KEEP_DAYS + 1) * DAY));
        let recent = record_of(&[], &["/a"], at(NOW - (KEEP_DAYS - 1) * DAY));
        let text = format!(
            "{}\nnot json\n{}\n",
            serde_json::to_string(&old).unwrap(),
            serde_json::to_string(&recent).unwrap()
        );
        fs::write(records.file(), text).unwrap();
        // Reading skips the bad line but keeps the old one until a write.
        assert_eq!(records.records().unwrap().len(), 2);
        let new = record_of(&[], &["/a"], at(NOW));
        records.record(&new, at(NOW)).unwrap();
        assert_eq!(records.records().unwrap(), vec![recent, new]);
        let text = fs::read_to_string(records.file()).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(!dir.path().join("scans.jsonl.new").exists());
    }

    #[test]
    fn a_line_missing_a_kind_reads_it_as_zero() {
        let dir = tempfile::TempDir::new().unwrap();
        let records = ScanRecords::new(dir.path().join("scans.jsonl"));
        fs::write(
            records.file(),
            r#"{"time":"2025-12-06T05:46:40Z","scan_roots":["/a"],"reclaimable_size":{"tool_cache":9}}"#,
        )
        .unwrap();
        let read = records.records().unwrap();
        assert_eq!(read[0].reclaimable_size.tool_cache, 9);
        assert_eq!(read[0].reclaimable_size.build_artifact, 0);
    }

    #[test]
    fn an_unwritable_folder_is_an_error_not_a_panic() {
        let dir = tempfile::TempDir::new().unwrap();
        let blocker = dir.path().join("file");
        fs::write(&blocker, "").unwrap();
        let records = ScanRecords::new(blocker.join("disk-cleanup/scans.jsonl"));
        let record = record_of(&[], &["/a"], at(NOW));
        assert!(records.record(&record, at(NOW)).is_err());
    }
}
