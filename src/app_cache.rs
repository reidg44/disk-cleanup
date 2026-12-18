//! App caches: each app's folder in the system's per-user cache location
//! (`~/Library/Caches` on macOS, `$XDG_CACHE_HOME` or `~/.cache` on Linux),
//! plus any the config adds. Like a tool cache, an app cache whose owner is
//! running is in use. App caches are never pre-ticked (see `plan`): clearing
//! one can log the user out of its app.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::owner::OwnerCheck;
use crate::scan::{ClutterKind, ScanReport};
use crate::tool_cache::{CacheLocation, Os, find_caches, os_cache_dir};

/// Default `app_cache_min`: 10 MB.
pub const DEFAULT_APP_CACHE_MIN: u64 = 10_000_000;

/// Leaves out of `report` the app caches smaller than `min`, in use or not,
/// and records them in [`ScanReport::hidden_app_caches`]. One at a path in
/// `always_listed` (the config's `app_caches`) stays, whatever its size.
pub fn hide_small(report: &mut ScanReport, min: u64, always_listed: &[PathBuf]) {
    let hidden = &mut report.hidden_app_caches;
    report.candidates.retain(|c| {
        let small = c.clutter_kind == ClutterKind::AppCache
            && c.reclaimable_size < min
            && !always_listed.contains(&c.path);
        if small {
            hidden.count += 1;
            hidden.reclaimable_size += c.reclaimable_size;
            hidden.min = min;
        }
        !small
    });
}

/// The folder that holds app caches, one folder per app: the system's
/// per-user cache location.
#[must_use]
pub fn root(home: &Path, os: Os, env: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    os_cache_dir(home, os, env)
}

/// One app cache per folder directly inside `root` (the cache location on
/// `os`), owned by the app its name points to (see [`owners_from_name`]).
/// Files and symlinks aren't app caches.
///
/// Returns the app caches, by path, and a report with no candidates that
/// counts `root` as skipped when it exists but can't be read. A missing
/// `root` holds none. Changes nothing on disk.
#[must_use]
pub fn in_folder(root: &Path, os: Os) -> (Vec<CacheLocation>, ScanReport) {
    let mut skipped = ScanReport::default();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Vec::new(), skipped),
        Err(e) => {
            skipped.skip(root, &e);
            return (Vec::new(), skipped);
        }
    };
    let mut caches: Vec<CacheLocation> = entries
        .flatten()
        // DirEntry::file_type does not follow symlinks.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            CacheLocation {
                path: e.path(),
                owners: owners_from_name(&name, os),
                never_pre_ticked: None,
            }
        })
        .collect();
    caches.sort_by(|a, b| a.path.cmp(&b.path));
    (caches, skipped)
}

/// Linux app cache folders whose name isn't their app's process name, with
/// the process names that own them.
const LINUX_OWNERS: &[(&str, &[&str])] = &[
    ("mozilla", &["firefox", "thunderbird"]),
    ("google-chrome", &["chrome"]),
    ("chromium", &["chromium", "chromium-browser"]),
    ("BraveSoftware", &["brave"]),
    ("microsoft-edge", &["msedge"]),
];

/// The owner names an app cache folder's name points to on `os`. On macOS
/// the name is usually the app's bundle id (`com.spotify.client`): the bundle
/// id matches a running app, and its last part (`client`) a running process
/// of that name. Any other name (`Google`, `spotify` on Linux) is the app's
/// or process's name. On Linux a folder in [`LINUX_OWNERS`] (`mozilla`) also
/// gets its app's process names (`firefox`). A stray match only marks a
/// cache in use, the safe side.
#[must_use]
pub fn owners_from_name(name: &str, os: Os) -> Vec<String> {
    let mut owners = vec![name.to_owned()];
    if let Some((_, last)) = name.rsplit_once('.')
        && !last.is_empty()
    {
        owners.push(last.to_owned());
    }
    if os == Os::Linux
        && let Some((_, extra)) = LINUX_OWNERS.iter().find(|(folder, _)| *folder == name)
    {
        for owner in *extra {
            if !owners.iter().any(|o| o == owner) {
                owners.push((*owner).to_owned());
            }
        }
    }
    owners
}

/// Measures each app cache in `caches` that exists as a real folder, and
/// marks it in use when its owner is running or a process has a file in it
/// open.
///
/// Skips, as [`crate::find_tool_caches`] does, a missing location, a symlink,
/// one inside `excludes`, and one that overlaps an app cache listed earlier;
/// and also one that overlaps any of `tool_caches` (the tool cache
/// locations), so no folder is a tool cache and an app cache, or counted as
/// unreadable twice. A folder that can't be read is skipped and counted as
/// unreadable. Changes nothing on disk.
#[must_use]
pub fn find(
    caches: &[CacheLocation],
    excludes: &[PathBuf],
    tool_caches: &[PathBuf],
    owner_check: &dyn OwnerCheck,
) -> ScanReport {
    find_caches(
        ClutterKind::AppCache,
        caches,
        excludes,
        tool_caches,
        owner_check,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_ids_add_their_last_part() {
        for os in [Os::MacOs, Os::Linux] {
            assert_eq!(
                owners_from_name("com.spotify.client", os),
                vec!["com.spotify.client", "client"]
            );
            assert_eq!(owners_from_name("Google", os), vec!["Google"]);
            assert_eq!(owners_from_name("trailing.", os), vec!["trailing."]);
        }
    }

    #[test]
    fn linux_folders_in_the_map_add_their_process_names() {
        let owners = |name| owners_from_name(name, Os::Linux);
        assert_eq!(owners("mozilla"), vec!["mozilla", "firefox", "thunderbird"]);
        assert_eq!(owners("google-chrome"), vec!["google-chrome", "chrome"]);
        assert_eq!(owners("chromium"), vec!["chromium", "chromium-browser"]);
        assert_eq!(owners("BraveSoftware"), vec!["BraveSoftware", "brave"]);
        assert_eq!(owners("microsoft-edge"), vec!["microsoft-edge", "msedge"]);
        assert_eq!(owners("spotify"), vec!["spotify"]);
    }

    #[test]
    fn macos_owners_ignore_the_linux_map() {
        assert_eq!(owners_from_name("mozilla", Os::MacOs), vec!["mozilla"]);
        assert_eq!(
            owners_from_name("google-chrome", Os::MacOs),
            vec!["google-chrome"]
        );
    }

    #[test]
    fn root_is_the_os_cache_location() {
        let none = |_: &str| None;
        let xdg = |k: &str| (k == "XDG_CACHE_HOME").then(|| OsString::from("/xc"));
        let home = Path::new("/h");
        assert_eq!(root(home, Os::MacOs, &none), Path::new("/h/Library/Caches"));
        assert_eq!(root(home, Os::MacOs, &xdg), Path::new("/h/Library/Caches"));
        assert_eq!(root(home, Os::Linux, &none), Path::new("/h/.cache"));
        assert_eq!(root(home, Os::Linux, &xdg), Path::new("/xc"));
    }

    #[test]
    fn a_missing_root_holds_nothing() {
        let dir = tempfile::TempDir::new().unwrap();
        let (found, skipped) = in_folder(&dir.path().join("none"), Os::Linux);
        assert_eq!(found, Vec::new());
        assert_eq!(skipped.unreadable, 0);
    }
}
