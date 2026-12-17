//! Moving candidates to the operating system's Trash: the only way the tool
//! removes anything (ADR 0002). Nothing here deletes a candidate.

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Why a candidate wasn't trashed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrashError {
    /// It sits on another disk than the Trash (Linux). It is skipped rather
    /// than copied into the Trash.
    OtherDisk,
    /// Trashing it failed; the message says why.
    Failed(String),
}

impl fmt::Display for TrashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OtherDisk => f.write_str("can't trash (other disk)"),
            Self::Failed(why) => write!(f, "couldn't trash: {why}"),
        }
    }
}

/// Moves one path to a Trash. Tests swap in a fake.
pub trait Trasher {
    /// Moves `path` to the Trash and returns where it landed there, when
    /// known (`restore` moves it back from there).
    ///
    /// # Errors
    ///
    /// [`TrashError::OtherDisk`] when `path` can't reach the Trash without a
    /// copy, or [`TrashError::Failed`] when the move fails.
    fn trash(&self, path: &Path) -> Result<Option<PathBuf>, TrashError>;
}

/// How macOS is asked to trash (ADR 0003). Linux ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashMethod {
    /// Ask Finder, so Finder's "Put Back" works. macOS asks once for
    /// Automation access, so only runs with someone there use it (the picker).
    Finder,
    /// `NSFileManager`: needs no permission, so unattended runs work, but
    /// Finder offers no "Put Back" (`disk-cleanup restore` still does).
    FileManager,
}

/// The operating system's Trash: the Finder Trash on macOS, the XDG home
/// Trash on Linux.
#[derive(Debug)]
pub struct SystemTrash {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    home_trash: PathBuf,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    method: TrashMethod,
    /// Why Finder refused, the first time it did. The rest of the run then
    /// uses `NSFileManager`, so a denied permission doesn't fail every item.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    finder_refused: RefCell<Option<String>>,
}

impl SystemTrash {
    /// The Trash for a user whose home folder is `home`. On Linux that is
    /// `$XDG_DATA_HOME/Trash` (default `~/.local/share/Trash`).
    #[must_use]
    pub fn new(home: &Path, xdg_data_home: Option<&OsStr>, method: TrashMethod) -> Self {
        Self {
            home_trash: home_trash(home, xdg_data_home),
            method,
            finder_refused: RefCell::new(None),
        }
    }

    /// Why Finder refused to trash, if it did: everything from then on was
    /// trashed without "Put Back".
    #[must_use]
    pub fn finder_refused(&self) -> Option<String> {
        self.finder_refused.borrow().clone()
    }
}

/// The folder holding the user's trashed items: `~/.Trash` on macOS,
/// `$XDG_DATA_HOME/Trash/files` (default `~/.local/share/Trash/files`) on
/// Linux.
#[must_use]
pub fn home_trash_items(home: &Path, xdg_data_home: Option<&OsStr>) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join(".Trash")
    } else {
        home_trash(home, xdg_data_home).join("files")
    }
}

fn home_trash(home: &Path, xdg_data_home: Option<&OsStr>) -> PathBuf {
    crate::xdg::base_dir(home, xdg_data_home, ".local/share").join("Trash")
}

impl Trasher for SystemTrash {
    #[cfg(target_os = "macos")]
    fn trash(&self, path: &Path) -> Result<Option<PathBuf>, TrashError> {
        if self.method == TrashMethod::Finder && self.finder_refused.borrow().is_none() {
            match macos::trash_with_finder(path) {
                Ok(location) => return Ok(location),
                // Still there: Finder never moved it, so try NSFileManager.
                Err(why) if path.symlink_metadata().is_ok() => {
                    *self.finder_refused.borrow_mut() = Some(why);
                }
                Err(why) => return Err(TrashError::Failed(why)),
            }
        }
        macos::trash_with_file_manager(path)
    }

    #[cfg(not(target_os = "macos"))]
    fn trash(&self, path: &Path) -> Result<Option<PathBuf>, TrashError> {
        move_to_xdg_trash(path, &self.home_trash, SystemTime::now()).map(Some)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::os::unix::process::CommandExt as _;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use objc2_foundation::{NSFileManager, NSURL};

    use super::TrashError;

    /// Trashes `path` with `NSFileManager`, returning where it landed.
    pub(super) fn trash_with_file_manager(path: &Path) -> Result<Option<PathBuf>, TrashError> {
        let url = if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            NSURL::from_directory_path(path)
        } else {
            NSURL::from_file_path(path)
        }
        .ok_or_else(|| TrashError::Failed("macOS can't name this path".into()))?;
        let mut landed = None;
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, Some(&mut landed))
            .map_err(|e| TrashError::Failed(e.localizedDescription().to_string()))?;
        Ok(landed.and_then(|url| url.to_file_path()))
    }

    /// Asks Finder to trash `path`, so "Put Back" works, returning where it
    /// landed. Errs with Finder's message (such as a denied Automation
    /// permission).
    pub(super) fn trash_with_finder(path: &Path) -> Result<Option<PathBuf>, String> {
        let text = path
            .to_str()
            .ok_or("the path isn't valid UTF-8, which Finder needs")?;
        let script = format!(
            "tell application \"Finder\" to return POSIX path of \
             ((delete (POSIX file \"{}\" as alias)) as alias)",
            applescript_escape(text)
        );
        // Its own process group, so Ctrl-C in the terminal doesn't kill it
        // mid-move: Finder could finish the move with no history line.
        let output = Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .process_group(0)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        let landed = String::from_utf8_lossy(&output.stdout);
        let landed = landed.trim_end_matches('\n').trim_end_matches('/');
        Ok((!landed.is_empty()).then(|| PathBuf::from(landed)))
    }

    /// Escapes quotes and backslashes for an `AppleScript` string.
    pub(super) fn applescript_escape(text: &str) -> String {
        text.replace('\\', "\\\\").replace('"', "\\\"")
    }
}

/// Moves `path` into the XDG Trash folder `trash` (its `files/` and `info/`),
/// following the freedesktop.org Trash spec, and returns where it landed.
///
/// Uses `rename` only, which never copies: a path on another disk fails with
/// [`TrashError::OtherDisk`] and stays where it is (ADR 0002).
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn move_to_xdg_trash(path: &Path, trash: &Path, now: SystemTime) -> Result<PathBuf, TrashError> {
    let failed = |e: std::io::Error| TrashError::Failed(e.to_string());
    let files = trash.join("files");
    let info = trash.join("info");
    fs::create_dir_all(&files).map_err(failed)?;
    fs::create_dir_all(&info).map_err(failed)?;
    let name = path
        .file_name()
        .ok_or_else(|| TrashError::Failed("the path has no file name".into()))?;
    // The spec asks for local time; UTC is close enough to show when.
    let date = humantime::format_rfc3339_seconds(now).to_string();
    let date = date.trim_end_matches('Z');

    for n in 1u32.. {
        let mut trash_name = name.to_os_string();
        if n > 1 {
            trash_name.push(format!(".{n}"));
        }
        let mut info_name = trash_name.clone();
        info_name.push(".trashinfo");
        let info_file = info.join(&info_name);
        // Claiming the .trashinfo name first reserves the name in files/.
        let mut handle = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_file)
        {
            Ok(handle) => handle,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(failed(e)),
        };
        let dest = files.join(&trash_name);
        let written = write!(
            handle,
            "[Trash Info]\nPath={}\nDeletionDate={date}\n",
            percent_encode(path)
        );
        let attempt = if let Err(e) = written {
            Attempt::Failed(failed(e))
        } else if dest.symlink_metadata().is_ok() {
            // A leftover in files/ without its .trashinfo: try the next name.
            Attempt::NameTaken
        } else {
            match fs::rename(path, &dest) {
                Ok(()) => return Ok(dest),
                Err(e) if e.kind() == ErrorKind::CrossesDevices => {
                    Attempt::Failed(TrashError::OtherDisk)
                }
                Err(e) => Attempt::Failed(failed(e)),
            }
        };
        drop(handle);
        // Only our own .trashinfo file, never the candidate.
        let _ = fs::remove_file(&info_file); // trashinfo cleanup
        if let Attempt::Failed(e) = attempt {
            return Err(e);
        }
    }
    unreachable!("u32 names run out")
}

/// What one try at a trash name came to, when it didn't succeed.
enum Attempt {
    NameTaken,
    Failed(TrashError),
}

/// URL-escapes a path for a `.trashinfo` file, keeping `/` and unreserved
/// characters.
fn percent_encode(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn time() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_000_000)
    }

    #[test]
    fn moves_into_files_and_writes_trashinfo() {
        let dir = tempfile::TempDir::new().unwrap();
        let candidate = dir.path().join("my proj/target");
        fs::create_dir_all(&candidate).unwrap();
        fs::write(candidate.join("a"), "x").unwrap();
        let trash = dir.path().join("share/Trash");

        let landed = move_to_xdg_trash(&candidate, &trash, time()).unwrap();

        assert_eq!(landed, trash.join("files/target"));
        assert!(!candidate.exists());
        assert_eq!(
            fs::read_to_string(trash.join("files/target/a")).unwrap(),
            "x"
        );
        let info = fs::read_to_string(trash.join("info/target.trashinfo")).unwrap();
        let expected_path = percent_encode(&candidate);
        assert!(
            expected_path.contains("my%20proj/target"),
            "{expected_path}"
        );
        assert_eq!(
            info,
            format!("[Trash Info]\nPath={expected_path}\nDeletionDate=2025-12-06T05:46:40\n")
        );
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = tempfile::TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        for project in ["a", "b", "c"] {
            let candidate = dir.path().join(project).join("target");
            fs::create_dir_all(&candidate).unwrap();
            move_to_xdg_trash(&candidate, &trash, time()).unwrap();
        }
        // A leftover in files/ with no .trashinfo is skipped, not replaced.
        let d = dir.path().join("d/target");
        fs::create_dir_all(&d).unwrap();
        fs::create_dir_all(trash.join("files/target.4")).unwrap();
        let landed = move_to_xdg_trash(&d, &trash, time()).unwrap();
        assert_eq!(landed, trash.join("files/target.5"));
        for name in ["target", "target.2", "target.3", "target.5"] {
            assert!(trash.join("files").join(name).is_dir(), "{name}");
            assert!(
                trash
                    .join("info")
                    .join(format!("{name}.trashinfo"))
                    .is_file(),
                "{name}"
            );
        }
        assert!(!trash.join("info/target.4.trashinfo").exists());
    }

    #[test]
    fn a_single_file_moves_like_a_folder() {
        let dir = tempfile::TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        let file = dir.path().join("movie.mov");
        fs::write(&file, b"frames").unwrap();
        move_to_xdg_trash(&file, &trash, time()).unwrap();
        assert!(!file.exists());
        assert_eq!(fs::read(trash.join("files/movie.mov")).unwrap(), b"frames");
        assert!(trash.join("info/movie.mov.trashinfo").is_file());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn applescript_escape_handles_quotes_and_backslashes() {
        assert_eq!(macos::applescript_escape(r#"/a "b"\c"#), r#"/a \"b\"\\c"#);
    }

    #[test]
    fn a_failed_move_leaves_the_candidate_and_no_trashinfo() {
        let dir = tempfile::TempDir::new().unwrap();
        let trash = dir.path().join("Trash");
        let err = move_to_xdg_trash(&dir.path().join("gone"), &trash, time()).unwrap_err();
        assert!(matches!(err, TrashError::Failed(_)), "{err:?}");
        assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 0);
    }
}
