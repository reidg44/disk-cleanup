//! Tool caches: found at known locations per OS (plus any the config adds),
//! not by walking the scan roots. A tool cache whose owner is running is in
//! use.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::owner::OwnerCheck;
use crate::progress::{self, Phase};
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
    "npm_config_userconfig",
    "NPM_CONFIG_USERCONFIG",
    "NPM_CONFIG_CACHE",
    "XDG_CACHE_HOME",
];

/// Where a tool cache or app cache lives and the names of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheLocation {
    /// The cache folder, trashed as a whole.
    pub path: PathBuf,
    /// Names of the owner: process names, or for an app its name or bundle
    /// id. The cache is in use while any one runs.
    pub owners: Vec<String>,
}

impl CacheLocation {
    /// A cache at `path` whose owner goes by any of `owners`.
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
/// an absolute path, as the tool itself does. npm's cache also moves by a
/// `cache=` line in the user's npmrc, read from disk.
#[must_use]
pub fn known(home: &Path, os: Os, env: &dyn Fn(&str) -> Option<OsString>) -> Vec<CacheLocation> {
    let var = |name: &str| absolute_var(env, name);
    let xdg_cache = var("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
    let os_cache = os_cache_dir(home, os, env);
    let cargo_home = var("CARGO_HOME").unwrap_or_else(|| home.join(".cargo"));
    // bun keeps its cache under $XDG_CACHE_HOME when that is set.
    let bun_install = var("XDG_CACHE_HOME")
        .map(|x| x.join(".bun"))
        .or_else(|| var("BUN_INSTALL"))
        .unwrap_or_else(|| home.join(".bun"));
    let npm_cache = var("npm_config_cache")
        .or_else(|| var("NPM_CONFIG_CACHE"))
        .or_else(|| npmrc_cache(home, env))
        .unwrap_or_else(|| home.join(".npm"));
    vec![
        CacheLocation::new(cargo_home.join("registry"), &["cargo"]),
        CacheLocation::new(cargo_home.join("git"), &["cargo"]),
        CacheLocation::new(
            var("HOMEBREW_CACHE").unwrap_or_else(|| os_cache.join("Homebrew")),
            &["brew"],
        ),
        // uv uses ~/.cache on macOS too.
        CacheLocation::new(
            var("UV_CACHE_DIR").unwrap_or_else(|| xdg_cache.join("uv")),
            &["uv", "uvx"],
        ),
        CacheLocation::new(
            var("PIP_CACHE_DIR").unwrap_or_else(|| os_cache.join("pip")),
            &["pip"],
        ),
        CacheLocation::new(
            var("BUN_INSTALL_CACHE_DIR").unwrap_or_else(|| bun_install.join("install/cache")),
            &["bun", "bunx"],
        ),
        CacheLocation::new(npm_cache.join("_cacache"), &["npm", "npx"]),
    ]
}

/// npm's cache folder from a `cache=` line in the user's npmrc:
/// `$npm_config_userconfig` or `$NPM_CONFIG_USERCONFIG` when absolute, else
/// `~/.npmrc`. The last `cache=` line wins. A leading `~/` expands to `home`;
/// a relative value, one with `${...}`, or a missing file gives `None`.
fn npmrc_cache(home: &Path, env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let file = absolute_var(env, "npm_config_userconfig")
        .or_else(|| absolute_var(env, "NPM_CONFIG_USERCONFIG"))
        .unwrap_or_else(|| home.join(".npmrc"));
    let text = fs::read_to_string(file).ok()?;
    let mut value = None;
    let mut in_section = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = true;
        } else if let Some((key, raw)) = line.split_once('=')
            && !in_section
            && key.trim() == "cache"
        {
            value = Some(npmrc_value(raw));
        }
    }
    let value = value?;
    if value.contains("${") {
        return None;
    }
    let path = match value.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(value),
    };
    path.is_absolute().then_some(path)
}

/// An npmrc value as npm reads it: a quoted value is taken whole, an
/// unquoted one ends at an inline ` ;` or ` #` comment.
fn npmrc_value(raw: &str) -> &str {
    let raw = raw.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = raw.strip_prefix(quote).and_then(|r| r.strip_suffix(quote)) {
            return inner;
        }
    }
    let end = [" ;", " #", "\t;", "\t#"]
        .iter()
        .filter_map(|c| raw.find(c))
        .min()
        .unwrap_or(raw.len());
    raw[..end].trim()
}

/// The system's per-user cache folder: `~/Library/Caches` on macOS,
/// `$XDG_CACHE_HOME` (when absolute) or `~/.cache` on Linux.
#[must_use]
pub fn os_cache_dir(home: &Path, os: Os, env: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    match os {
        Os::MacOs => home.join("Library/Caches"),
        Os::Linux => absolute_var(env, "XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache")),
    }
}

/// The variable `name` as a path, when it holds an absolute one.
fn absolute_var(env: &dyn Fn(&str) -> Option<OsString>, name: &str) -> Option<PathBuf> {
    env(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Measures each tool cache in `caches` that exists as a real folder, and
/// marks it in use when its owner is running.
///
/// Skips, without a word: a location that doesn't exist or isn't a folder
/// (a symlink included), one inside `excludes`, and one that overlaps a cache
/// listed earlier (so nothing is counted twice). A folder that can't be read
/// is skipped and counted as unreadable. Changes nothing on disk.
#[must_use]
pub fn find(
    caches: &[CacheLocation],
    excludes: &[PathBuf],
    owner_check: &dyn OwnerCheck,
) -> ScanReport {
    find_caches(ClutterKind::ToolCache, caches, excludes, &[], owner_check)
}

/// [`find`] for any cache clutter kind. A cache that overlaps one of
/// `already_found` (another clutter kind's caches) is skipped too.
pub(crate) fn find_caches(
    clutter_kind: ClutterKind,
    caches: &[CacheLocation],
    excludes: &[PathBuf],
    already_found: &[PathBuf],
    owner_check: &dyn OwnerCheck,
) -> ScanReport {
    progress::phase(&Phase::Measuring(clutter_kind));
    let mut report = ScanReport::default();
    let mut kept: Vec<&Path> = already_found.iter().map(PathBuf::as_path).collect();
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
        // Skip a folder the OS won't let us read (macOS privacy protection):
        // nothing in it can be measured.
        if let Err(e) = fs::read_dir(path) {
            report.skip(path, &e);
            continue;
        }
        let measured = reclaimable::measure(path);
        let reclaimable_size = measured.reclaimable_size;
        report.add_skipped(measured);
        report.candidates.push(Candidate {
            clutter_kind,
            path: path.to_path_buf(),
            reclaimable_size,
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

    fn paths(caches: &[CacheLocation]) -> Vec<String> {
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

    /// The path of the built-in tool cache npm owns.
    fn npm_entry(home: &Path, env: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
        known(home, Os::Linux, env)
            .into_iter()
            .find(|c| c.owners.iter().any(|o| o == "npm"))
            .unwrap()
            .path
    }

    /// The npm tool cache for a temp home whose `.npmrc` holds `npmrc`.
    fn npm_cache_with(npmrc: &str, env: &dyn Fn(&str) -> Option<OsString>) -> (PathBuf, PathBuf) {
        let dir = tempfile::TempDir::new().unwrap();
        let home = dir.path().to_path_buf();
        fs::write(home.join(".npmrc"), npmrc).unwrap();
        let npm = npm_entry(&home, env);
        (home, npm)
    }

    #[test]
    fn npmrc_cache_moves_the_npm_cache() {
        let (home, npm) = npm_cache_with("registry=https://x\ncache = ~/npm-cache\n", &no_env);
        assert_eq!(npm, home.join("npm-cache/_cacache"));
        let (_, npm) = npm_cache_with("; comment\ncache=\"/abs/c\"\n", &no_env);
        assert_eq!(npm, Path::new("/abs/c/_cacache"));
        // The last cache= line wins.
        let (_, npm) = npm_cache_with("cache=/one\ncache=/two\n", &no_env);
        assert_eq!(npm, Path::new("/two/_cacache"));
        // Inline comments end an unquoted value; a quoted one is kept whole.
        let (_, npm) = npm_cache_with("cache=/x ; note\n", &no_env);
        assert_eq!(npm, Path::new("/x/_cacache"));
        let (_, npm) = npm_cache_with("cache=\"/a #b\"\n", &no_env);
        assert_eq!(npm, Path::new("/a #b/_cacache"));
        // Look-alike keys don't count.
        let (home, npm) = npm_cache_with("cache-min=10\n//r/:_authToken=t\n", &no_env);
        assert_eq!(npm, home.join(".npm/_cacache"));
    }

    #[test]
    fn unusable_npmrc_values_fall_back_to_the_default() {
        for npmrc in [
            "[sect]\ncache=/in-section\n",
            "cache=rel/dir\n",
            "cache=${HOME}/c\n",
            "# cache=/x\n",
            "cache=\n",
        ] {
            let (home, npm) = npm_cache_with(npmrc, &no_env);
            assert_eq!(npm, home.join(".npm/_cacache"), "{npmrc}");
        }
    }

    #[test]
    fn npm_variables_win_over_npmrc() {
        let env = |k: &str| (k == "NPM_CONFIG_CACHE").then(|| OsString::from("/env"));
        let (_, npm) = npm_cache_with("cache=/rc\n", &env);
        assert_eq!(npm, Path::new("/env/_cacache"));
    }

    #[test]
    fn npm_userconfig_names_another_npmrc() {
        let dir = tempfile::TempDir::new().unwrap();
        let rc = dir.path().join("my.npmrc");
        fs::write(&rc, "cache=/from-userconfig\n").unwrap();
        let rc_var = rc.clone().into_os_string();
        let env = |k: &str| (k == "npm_config_userconfig").then(|| rc_var.clone());
        let npm = npm_entry(Path::new("/nonexistent-home"), &env);
        assert_eq!(npm, Path::new("/from-userconfig/_cacache"));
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
