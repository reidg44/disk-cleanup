//! Excludes: folders the scan never enters.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Names of cloud-sync folders that sit directly in the home folder. A trailing
/// `*` matches any suffix (`Dropbox (Work)`, `OneDrive - Acme`).
const CLOUD_SYNC_NAMES: &[&str] = &[
    "Dropbox",
    "Dropbox (*",
    "Google Drive",
    "Google Drive (*",
    "OneDrive",
    "OneDrive - *",
    "iCloud Drive",
];

/// The set of folders the scan never enters.
#[derive(Debug, Clone)]
pub struct Excludes {
    home: PathBuf,
    paths: Vec<PathBuf>,
}

impl Excludes {
    /// The built-in excludes for a user whose home folder is `home`:
    /// `~/Library`, the Trash (macOS and XDG, plus per-volume Trash folders),
    /// and cloud-sync folders (iCloud Drive, Dropbox, Google Drive, `OneDrive`).
    #[must_use]
    pub fn builtin(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            paths: vec![
                home.join("Library"),
                home.join(".Trash"),
                home.join(".local/share/Trash"),
            ],
        }
    }

    /// Adds `path` as an exclude.
    pub fn add(&mut self, path: PathBuf) {
        self.paths.push(path);
    }

    /// Whether `path` is an exclude or sits inside one.
    #[must_use]
    pub fn covers(&self, path: &Path) -> bool {
        path.ancestors().any(|p| self.contains(p))
    }

    /// Whether the scan must not enter the folder at `path`.
    #[must_use]
    pub fn contains(&self, path: &Path) -> bool {
        if self.paths.iter().any(|p| p == path) {
            return true;
        }
        let Some(name) = path.file_name().and_then(OsStr::to_str) else {
            return false;
        };
        if is_trash_name(name) {
            return true;
        }
        path.parent() == Some(self.home.as_path()) && is_cloud_sync_name(name)
    }
}

/// Trash folders that can sit at the top of any volume.
fn is_trash_name(name: &str) -> bool {
    name == ".Trash" || name == ".Trashes" || name.starts_with(".Trash-")
}

fn is_cloud_sync_name(name: &str) -> bool {
    CLOUD_SYNC_NAMES
        .iter()
        .any(|pattern| match pattern.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => name == *pattern,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_sync_names_only_match_directly_in_home() {
        let ex = Excludes::builtin(Path::new("/home/u"));
        assert!(ex.contains(Path::new("/home/u/Dropbox")));
        assert!(ex.contains(Path::new("/home/u/OneDrive - Acme")));
        assert!(!ex.contains(Path::new("/home/u/code/Dropbox")));
        assert!(!ex.contains(Path::new("/home/u/OneDriveNotes")));
    }

    #[test]
    fn covers_paths_inside_an_exclude() {
        let mut ex = Excludes::builtin(Path::new("/home/u"));
        assert!(ex.covers(Path::new("/home/u/Library/Developer")));
        assert!(!ex.covers(Path::new("/home/u/code")));
        ex.add(PathBuf::from("/data/xdg/Trash"));
        assert!(ex.covers(Path::new("/data/xdg/Trash/files")));
    }

    #[test]
    fn trash_folders_match_anywhere() {
        let ex = Excludes::builtin(Path::new("/home/u"));
        assert!(ex.contains(Path::new("/media/usb/.Trash-1000")));
        assert!(ex.contains(Path::new("/Volumes/x/.Trashes")));
        assert!(!ex.contains(Path::new("/home/u/Trash")));
    }
}
