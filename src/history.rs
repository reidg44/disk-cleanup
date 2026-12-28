//! History: one JSON line per trashed candidate, in
//! `~/.local/state/disk-cleanup/history.jsonl` (or under `$XDG_STATE_HOME`),
//! plus one per Docker prune. A prune line has no path or clutter kind, so
//! [`History::entries`] skips it and `restore` never offers it.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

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
    #[serde(skip_serializing_if = "Option::is_none")]
    trashed_to: Option<&'a Path>,
}

#[derive(Serialize)]
struct PruneEntry {
    docker_prune: bool,
    freed: u64,
    time: String,
}

/// One history line read back: a candidate that was trashed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HistoryEntry {
    /// Where the candidate was before it was trashed.
    pub path: PathBuf,
    /// Its clutter kind.
    pub clutter_kind: ClutterKind,
    /// Its reclaimable size when it was trashed.
    pub reclaimable_size: u64,
    /// When the run that trashed it ran (UTC, RFC 3339). Every candidate of
    /// one run shares it.
    pub time: String,
    /// Where it landed in the Trash. Missing from lines written before the
    /// tool recorded it.
    #[serde(default)]
    pub trashed_to: Option<PathBuf>,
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
    /// RFC 3339) and landed at `trashed_to`, creating the file and its
    /// folders if needed.
    ///
    /// # Errors
    ///
    /// When the folder or file can't be created or written.
    pub fn record(
        &self,
        candidate: &Candidate,
        time: SystemTime,
        trashed_to: Option<&Path>,
    ) -> io::Result<()> {
        let entry = Entry {
            path: &candidate.path,
            clutter_kind: candidate.clutter_kind,
            reclaimable_size: candidate.reclaimable_size,
            time: humantime::format_rfc3339_seconds(time).to_string(),
            trashed_to,
        };
        self.append(&entry)
    }

    /// Appends one line saying `docker system prune` ran at `time` and
    /// freed `freed` bytes. Nothing can put it back, so [`History::entries`]
    /// leaves it out.
    ///
    /// # Errors
    ///
    /// When the folder or file can't be created or written.
    pub fn record_docker_prune(&self, freed: u64, time: SystemTime) -> io::Result<()> {
        let entry = PruneEntry {
            docker_prune: true,
            freed,
            time: humantime::format_rfc3339_seconds(time).to_string(),
        };
        self.append(&entry)
    }

    /// Appends `entry` as one JSON line, creating the file and its folders
    /// if needed.
    fn append(&self, entry: &impl Serialize) -> io::Result<()> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut line = serde_json::to_string(entry).map_err(io::Error::other)?;
        line.push('\n');
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)?
            .write_all(line.as_bytes())
    }

    /// Every line of the history, oldest first. A missing file is an empty
    /// history; a line that doesn't parse is skipped.
    ///
    /// # Errors
    ///
    /// When the file exists but can't be read.
    pub fn entries(&self) -> io::Result<Vec<HistoryEntry>> {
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
            never_pre_ticked: None,
        };
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_000_000);
        history.record(&candidate, time, None).unwrap();
        history
            .record(&candidate, time, Some(Path::new("/T/target 1")))
            .unwrap();
        let text = fs::read_to_string(history.file()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let value: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(value["path"], "/p/target");
        assert_eq!(value["clutter_kind"], "build_artifact");
        assert_eq!(value["reclaimable_size"], 42);
        assert_eq!(value["time"], "2025-12-06T05:46:40Z");
        assert!(value.get("trashed_to").is_none());
        let second: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(second["trashed_to"], "/T/target 1");
    }

    #[test]
    fn entries_reads_back_old_and_new_lines() {
        let dir = tempfile::TempDir::new().unwrap();
        let history = History::new(dir.path().join("history.jsonl"));
        assert_eq!(history.entries().unwrap(), Vec::new());
        fs::write(
            history.file(),
            concat!(
                r#"{"path":"/a","clutter_kind":"tool_cache","reclaimable_size":1,"time":"t1"}"#,
                "\nnot json\n",
                r#"{"path":"/b","clutter_kind":"build_artifact","reclaimable_size":2,"time":"t2","trashed_to":"/T/b"}"#,
                "\n"
            ),
        )
        .unwrap();
        let entries = history.entries().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].trashed_to, None);
        assert_eq!(entries[1].path, PathBuf::from("/b"));
        assert_eq!(entries[1].trashed_to, Some(PathBuf::from("/T/b")));
    }

    #[test]
    fn a_docker_prune_line_is_recorded_but_never_read_back_as_an_entry() {
        let dir = tempfile::TempDir::new().unwrap();
        let history = History::new(dir.path().join("state/history.jsonl"));
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_000_000);
        history.record_docker_prune(1_500, time).unwrap();
        let text = fs::read_to_string(history.file()).unwrap();
        let value: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(value["docker_prune"], true);
        assert_eq!(value["freed"], 1_500);
        assert_eq!(value["time"], "2025-12-06T05:46:40Z");
        assert_eq!(history.entries().unwrap(), Vec::new());
    }
}
