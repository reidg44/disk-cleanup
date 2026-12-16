//! History: one JSON line per trashed candidate, in
//! `~/.local/state/disk-cleanup/history.jsonl` (or under `$XDG_STATE_HOME`).

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;

use crate::scan::{Candidate, ClutterKind};

/// Where the history file lives: `$XDG_STATE_HOME/disk-cleanup/history.jsonl`
/// when that variable holds an absolute path, otherwise
/// `~/.local/state/disk-cleanup/history.jsonl`.
#[must_use]
pub fn default_path(home: &Path, xdg_state_home: Option<&OsStr>) -> PathBuf {
    crate::xdg::base_dir(home, xdg_state_home, ".local/state").join("disk-cleanup/history.jsonl")
}

/// The history file, appended to as candidates are trashed.
#[derive(Debug, Clone)]
pub struct History {
    file: PathBuf,
}

#[derive(Serialize)]
struct Entry<'a> {
    path: &'a Path,
    clutter_kind: ClutterKind,
    reclaimable_size: u64,
    time: String,
}

impl History {
    /// The history kept in `file`. Nothing is written until [`History::record`].
    #[must_use]
    pub fn new(file: PathBuf) -> Self {
        Self { file }
    }

    /// The file this history writes to.
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Appends one line saying `candidate` was trashed at `time` (UTC,
    /// RFC 3339), creating the file and its folders if needed.
    ///
    /// # Errors
    ///
    /// When the folder or file can't be created or written.
    pub fn record(&self, candidate: &Candidate, time: SystemTime) -> io::Result<()> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let entry = Entry {
            path: &candidate.path,
            clutter_kind: candidate.clutter_kind,
            reclaimable_size: candidate.reclaimable_size,
            time: humantime::format_rfc3339_seconds(time).to_string(),
        };
        let mut line = serde_json::to_string(&entry).map_err(io::Error::other)?;
        line.push('\n');
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)?
            .write_all(line.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn default_path_respects_absolute_xdg_state_home() {
        let home = Path::new("/home/u");
        let default = PathBuf::from("/home/u/.local/state/disk-cleanup/history.jsonl");
        assert_eq!(default_path(home, None), default);
        assert_eq!(default_path(home, Some(OsStr::new("rel"))), default);
        assert_eq!(
            default_path(home, Some(OsStr::new("/s"))),
            PathBuf::from("/s/disk-cleanup/history.jsonl")
        );
    }

    #[test]
    fn record_appends_one_json_line_per_candidate() {
        let dir = tempfile::TempDir::new().unwrap();
        let history = History::new(dir.path().join("state/disk-cleanup/history.jsonl"));
        let candidate = Candidate {
            clutter_kind: ClutterKind::BuildArtifact,
            path: PathBuf::from("/p/target"),
            reclaimable_size: 42,
            owners: Vec::new(),
            in_use: false,
        };
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_000_000);
        history.record(&candidate, time).unwrap();
        history.record(&candidate, time).unwrap();
        let text = fs::read_to_string(history.file()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let value: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(value["path"], "/p/target");
        assert_eq!(value["clutter_kind"], "build_artifact");
        assert_eq!(value["reclaimable_size"], 42);
        assert_eq!(value["time"], "2025-12-06T05:46:40Z");
    }
}
