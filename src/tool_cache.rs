//! Tool caches: found at known locations per OS (plus any the config adds),
//! not by walking the scan roots. A tool cache whose owner is running is in
//! use.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::owner::OwnerCheck;
use crate::reclaimable;
use crate::scan::{Candidate, ClutterKind, ScanReport, sort_largest_first};

/// Environment variables that move a built-in tool cache. Tests clear them so
/// no real cache is scanned.
pub const TOOL_CACHE_VARS: &[&str] = &[
    "CARGO_HOME",
    "HOMEBREW_CACHE",
    "UV_CACHE_DIR",
    "PIP_CACHE_DIR",
    "BUN_INSTALL_CACHE_DIR",
    "BUN_INSTALL",
    "npm_config_cache",
    "NPM_CONFIG_CACHE",
    "XDG_CACHE_HOME",
];

/// Where a tool cache lives and the process names of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCache {
    /// The cache folder, trashed as a whole.
    pub path: PathBuf,
    /// Process names of the owner. The cache is in use while any one runs.
    pub owners: Vec<String>,
}

impl ToolCache {
    /// A tool cache at `path` owned by processes named `owners`.
    #[must_use]
    pub fn new(path: PathBuf, owners: &[&str]) -> Self {
        Self {
            path,
            owners: owners.iter().map(|o| (*o).to_owned()).collect(),
        }
    }
}

/// Which OS's known locations to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// macOS: per-user caches under `~/Library/Caches`.
    MacOs,
    /// Linux: per-user caches under `$XDG_CACHE_HOME` (`~/.cache`).
    Linux,
}

impl Os {
    /// The OS this binary was built for.
    #[must_use]
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// The built-in tool caches for a user whose home folder is `home`: Cargo
/// (registry and git), Homebrew, uv, pip, bun, and npm. `env` reads an
/// environment variable; a tool's own variable moves its cache when it holds
/// an absolute path, as the tool itself does.
#[must_use]
pub fn known(home: &Path, os: Os, env: &dyn Fn(&str) -> Option<OsString>) -> Vec<ToolCache> {
    let var = |name: &str| env(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let xdg_cache = var("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
    let os_cache = match os {
        Os::MacOs => home.join("Library/Caches"),
        Os::Linux => xdg_cache.clone(),
    };
    let cargo_home = var("CARGO_HOME").unwrap_or_else(|| home.join(".cargo"));
    // bun keeps its cache under $XDG_CACHE_HOME when that is set.
    let bun_install = var("XDG_CACHE_HOME")
        .map(|x| x.join(".bun"))
        .or_else(|| var("BUN_INSTALL"))
        .unwrap_or_else(|| home.join(".bun"));
    let npm_cache = var("npm_config_cache")
        .or_else(|| var("NPM_CONFIG_CACHE"))
        .unwrap_or_else(|| home.join(".npm"));
    vec![
        ToolCache::new(cargo_home.join("registry"), &["cargo"]),
        ToolCache::new(cargo_home.join("git"), &["cargo"]),
        ToolCache::new(
            var("HOMEBREW_CACHE").unwrap_or_else(|| os_cache.join("Homebrew")),
            &["brew"],
        ),
        // uv uses ~/.cache on macOS too.
        ToolCache::new(
            var("UV_CACHE_DIR").unwrap_or_else(|| xdg_cache.join("uv")),
            &["uv", "uvx"],
        ),
        ToolCache::new(
            var("PIP_CACHE_DIR").unwrap_or_else(|| os_cache.join("pip")),
            &["pip"],
        ),
        ToolCache::new(
            var("BUN_INSTALL_CACHE_DIR").unwrap_or_else(|| bun_install.join("install/cache")),
            &["bun", "bunx"],
        ),
        ToolCache::new(npm_cache.join("_cacache"), &["npm", "npx"]),
    ]
}

/// Measures each tool cache in `caches` that exists as a real folder, and
/// marks it in use when its owner is running.
///
/// Skips, without a word: a location that doesn't exist or isn't a folder
/// (a symlink included), one inside `excludes`, and one that overlaps a cache
/// listed earlier (so nothing is counted twice). Changes nothing on disk.
#[must_use]
pub fn find(
    caches: &[ToolCache],
    excludes: &[PathBuf],
    owner_check: &dyn OwnerCheck,
) -> ScanReport {
    let mut report = ScanReport::default();
    let mut kept: Vec<&Path> = Vec::new();
    for cache in caches {
        let path = cache.path.as_path();
        let is_folder = fs::symlink_metadata(path).is_ok_and(|m| m.is_dir());
        let in_exclude = excludes.iter().any(|e| path.starts_with(e));
        let overlaps = kept
            .iter()
            .any(|k| path.starts_with(k) || k.starts_with(path));
        if !is_folder || in_exclude || overlaps {
            continue;
        }
        kept.push(path);
        let measured = reclaimable::measure(path);
        report.unreadable += measured.unreadable;
        report.candidates.push(Candidate {
            clutter_kind: ClutterKind::ToolCache,
            path: path.to_path_buf(),
            reclaimable_size: measured.reclaimable_size,
            owners: cache.owners.clone(),
            in_use: owner_check.any_running(&cache.owners),
        });
    }
    sort_largest_first(&mut report.candidates);
    report
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn paths(caches: &[ToolCache]) -> Vec<String> {
        caches
            .iter()
            .map(|c| c.path.display().to_string())
            .collect()
    }

    fn no_env(_: &str) -> Option<OsString> {
        None
    }

    #[test]
    fn macos_defaults() {
        assert_eq!(
            paths(&known(Path::new("/Users/u"), Os::MacOs, &no_env)),
            vec![
                "/Users/u/.cargo/registry",
                "/Users/u/.cargo/git",
                "/Users/u/Library/Caches/Homebrew",
                "/Users/u/.cache/uv",
                "/Users/u/Library/Caches/pip",
                "/Users/u/.bun/install/cache",
                "/Users/u/.npm/_cacache",
            ]
        );
    }

    #[test]
    fn linux_defaults_follow_xdg_cache_home() {
        let env = |k: &str| (k == "XDG_CACHE_HOME").then(|| OsString::from("/xc"));
        assert_eq!(
            paths(&known(Path::new("/home/u"), Os::Linux, &env)),
            vec![
                "/home/u/.cargo/registry",
                "/home/u/.cargo/git",
                "/xc/Homebrew",
                "/xc/uv",
                "/xc/pip",
                "/xc/.bun/install/cache",
                "/home/u/.npm/_cacache",
            ]
        );
    }

    #[test]
    fn tool_variables_move_their_caches_when_absolute() {
        let vars: HashMap<&str, &str> = HashMap::from([
            ("CARGO_HOME", "/c"),
            ("HOMEBREW_CACHE", "/h"),
            ("UV_CACHE_DIR", "/uv"),
            ("PIP_CACHE_DIR", "relative/pip"),
            ("BUN_INSTALL", "/b"),
            ("npm_config_cache", "/n"),
        ]);
        let env = |k: &str| vars.get(k).map(OsString::from);
        assert_eq!(
            paths(&known(Path::new("/home/u"), Os::Linux, &env)),
            vec![
                "/c/registry",
                "/c/git",
                "/h",
                "/uv",
                "/home/u/.cache/pip",
                "/b/install/cache",
                "/n/_cacache",
            ]
        );
    }

    #[test]
    fn every_variable_read_is_listed_for_tests_to_clear() {
        let read = std::cell::RefCell::new(Vec::new());
        let env = |k: &str| {
            read.borrow_mut().push(k.to_owned());
            None
        };
        let _ = known(Path::new("/h"), Os::MacOs, &env);
        let _ = known(Path::new("/h"), Os::Linux, &env);
        for var in read.borrow().iter() {
            assert!(TOOL_CACHE_VARS.contains(&var.as_str()), "{var}");
        }
    }
}
