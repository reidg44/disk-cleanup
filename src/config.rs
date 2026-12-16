//! The config file: `~/.config/disk-cleanup/config.toml` (or under
//! `$XDG_CONFIG_HOME`), on both macOS and Linux.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::tool_cache::ToolCache;

/// Every key the config file accepts. Later slices add theirs here.
const KNOWN_KEYS: &[&str] = &["roots", "excludes", "dormant_days", "tool_caches"];

/// Days without changes before a project counts as dormant, by default.
pub const DEFAULT_DORMANT_DAYS: u64 = 30;

/// Settings read from the config file. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Scan roots (the `roots` key), replacing the home folder. `None` when
    /// the file sets none.
    pub scan_roots: Option<Vec<PathBuf>>,
    /// Excludes added on top of the built-in ones.
    pub excludes: Vec<PathBuf>,
    /// Days a project must go without changes to count as dormant.
    pub dormant_days: u64,
    /// Tool caches added on top of the built-in ones (the `tool_caches` key).
    pub tool_caches: Vec<ToolCache>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            scan_roots: None,
            excludes: Vec::new(),
            dormant_days: DEFAULT_DORMANT_DAYS,
            tool_caches: Vec::new(),
        }
    }
}

/// What [`Config::load`] does when the file doesn't exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfMissing {
    /// Use the default config (the default file is optional).
    UseDefaults,
    /// Fail (the user named the file with `--config`).
    Fail,
}

/// Why the config file couldn't be used. Its `Display` names the file.
#[derive(Debug)]
pub struct ConfigError {
    file: PathBuf,
    problem: Problem,
}

#[derive(Debug)]
enum Problem {
    Read(io::Error),
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = self.file.display();
        match &self.problem {
            Problem::Read(e) => write!(f, "can't read config file {file}: {e}"),
            Problem::Invalid(why) => write!(f, "invalid config file {file}: {why}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Where the config file lives when `--config` isn't given:
/// `$XDG_CONFIG_HOME/disk-cleanup/config.toml` when that variable holds an
/// absolute path, otherwise `~/.config/disk-cleanup/config.toml`.
#[must_use]
pub fn default_path(home: &Path, xdg_config_home: Option<&OsStr>) -> PathBuf {
    crate::xdg::base_dir(home, xdg_config_home, ".config").join("disk-cleanup/config.toml")
}

impl Config {
    /// Reads the config file at `file`, expanding `~` to `home`.
    ///
    /// `if_missing` says whether a missing file gives the default config.
    ///
    /// # Errors
    ///
    /// When the file can't be read, isn't valid TOML, has an unknown key, or a
    /// key holds the wrong kind of value.
    pub fn load(file: &Path, home: &Path, if_missing: IfMissing) -> Result<Self, ConfigError> {
        let error = |problem| ConfigError {
            file: file.to_path_buf(),
            problem,
        };
        let text = match fs::read_to_string(file) {
            Ok(text) => text,
            Err(e)
                if e.kind() == io::ErrorKind::NotFound && if_missing == IfMissing::UseDefaults =>
            {
                return Ok(Self::default());
            }
            Err(e) => return Err(error(Problem::Read(e))),
        };
        Self::parse(&text, home).map_err(|why| error(Problem::Invalid(why)))
    }

    /// Parses config text, expanding `~` to `home`. The error says which key
    /// is wrong and what it should hold.
    fn parse(text: &str, home: &Path) -> Result<Self, String> {
        let table: Table = toml::from_str(text).map_err(|e| e.to_string().trim().to_owned())?;
        if let Some(key) = table.keys().find(|k| !KNOWN_KEYS.contains(&k.as_str())) {
            let known: Vec<String> = KNOWN_KEYS.iter().map(|k| format!("`{k}`")).collect();
            return Err(format!(
                "unknown key `{key}`; the keys are {}",
                known.join(", ")
            ));
        }
        let scan_roots = table
            .get("roots")
            .map(|v| path_list("roots", v, home))
            .transpose()?;
        if scan_roots.as_ref().is_some_and(Vec::is_empty) {
            return Err("`roots` must list at least one path".to_owned());
        }
        let excludes = table
            .get("excludes")
            .map(|v| path_list("excludes", v, home))
            .transpose()?
            .unwrap_or_default();
        let dormant_days = table
            .get("dormant_days")
            .map(|v| positive_integer("dormant_days", v))
            .transpose()?
            .unwrap_or(DEFAULT_DORMANT_DAYS);
        let tool_caches = table
            .get("tool_caches")
            .map(|v| tool_cache_list(v, home))
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            scan_roots,
            excludes,
            dormant_days,
            tool_caches,
        })
    }
}

/// Reads `value` as a whole number of at least 1.
fn positive_integer(key: &str, value: &Value) -> Result<u64, String> {
    match value {
        Value::Integer(n) if *n >= 1 => Ok(n.unsigned_abs()),
        _ => Err(format!(
            "`{key}` must be a whole number of at least 1, like {key} = 30"
        )),
    }
}

/// Reads `tool_caches`: a list of `{ path = "...", owner = "..." }` tables.
fn tool_cache_list(value: &Value, home: &Path) -> Result<Vec<ToolCache>, String> {
    let expected = "`tool_caches` must be a list like tool_caches = [{ path = \"~/.gradle/caches\", owner = \"gradle\" }]";
    let Value::Array(items) = value else {
        return Err(format!("{expected}, not a {}", value.type_str()));
    };
    items
        .iter()
        .map(|item| {
            let Value::Table(entry) = item else {
                return Err(format!("{expected}, but it holds a {}", item.type_str()));
            };
            if let Some(key) = entry.keys().find(|k| *k != "path" && *k != "owner") {
                return Err(format!(
                    "`tool_caches` entries take `path` and `owner`, not `{key}`"
                ));
            }
            let (Some(Value::String(raw)), Some(Value::String(owner))) =
                (entry.get("path"), entry.get("owner"))
            else {
                return Err(format!(
                    "{expected}: each entry needs a `path` and an `owner` (the process name)"
                ));
            };
            if owner.trim().is_empty() || owner.contains('/') {
                return Err(format!(
                    "`tool_caches` owner \"{owner}\" must be a process name, like \"gradle\""
                ));
            }
            let path = expand_path(raw, home).ok_or_else(|| {
                format!("`tool_caches` holds \"{raw}\"; paths must be absolute or start with ~/")
            })?;
            Ok(ToolCache::new(path, &[owner.trim()]))
        })
        .collect()
}

/// Reads `value` as a list of absolute or `~`-relative paths.
fn path_list(key: &str, value: &Value, home: &Path) -> Result<Vec<PathBuf>, String> {
    let expected = format!("`{key}` must be a list of paths, like {key} = [\"~/code\"]");
    let Value::Array(items) = value else {
        return Err(format!("{expected}, not a {}", value.type_str()));
    };
    items
        .iter()
        .map(|item| {
            let Value::String(raw) = item else {
                return Err(format!("{expected}, but it holds a {}", item.type_str()));
            };
            expand_path(raw, home).ok_or_else(|| {
                format!("`{key}` holds \"{raw}\"; paths must be absolute or start with ~/")
            })
        })
        .collect()
}

/// Expands a leading `~` to `home`. `None` for a relative path (or `~user`).
fn expand_path(raw: &str, home: &Path) -> Option<PathBuf> {
    if raw == "~" {
        return Some(home.to_path_buf());
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return Some(home.join(rest));
    }
    let path = PathBuf::from(raw);
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/u";

    fn parse(text: &str) -> Result<Config, String> {
        Config::parse(text, Path::new(HOME))
    }

    #[test]
    fn empty_text_is_the_default() {
        assert_eq!(parse("").unwrap(), Config::default());
    }

    #[test]
    fn tilde_expands_and_absolute_paths_stay() {
        let config = parse("roots = [\"~\", \"~/code\", \"/data\"]").unwrap();
        assert_eq!(
            config.scan_roots.unwrap(),
            vec![
                PathBuf::from("/home/u"),
                PathBuf::from("/home/u/code"),
                PathBuf::from("/data"),
            ]
        );
    }

    #[test]
    fn relative_and_tilde_user_paths_are_refused() {
        assert!(
            parse("excludes = [\"code\"]")
                .unwrap_err()
                .contains("absolute")
        );
        assert!(
            parse("excludes = [\"~bob/x\"]")
                .unwrap_err()
                .contains("absolute")
        );
    }

    #[test]
    fn wrong_types_name_the_key() {
        let err = parse("roots = \"~\"").unwrap_err();
        assert!(err.contains("`roots` must be a list of paths"), "{err}");
        assert!(err.contains("not a string"), "{err}");
        let err = parse("excludes = [1]").unwrap_err();
        assert!(
            err.contains("`excludes`") && err.contains("integer"),
            "{err}"
        );
    }

    #[test]
    fn dormant_days_defaults_to_30_and_must_be_positive() {
        assert_eq!(parse("").unwrap().dormant_days, 30);
        assert_eq!(parse("dormant_days = 7").unwrap().dormant_days, 7);
        for bad in [
            "dormant_days = 0",
            "dormant_days = -3",
            "dormant_days = \"7\"",
        ] {
            let err = parse(bad).unwrap_err();
            assert!(
                err.contains("`dormant_days` must be a whole number"),
                "{err}"
            );
        }
    }

    #[test]
    fn tool_caches_take_a_path_and_an_owner() {
        let config =
            parse("tool_caches = [{ path = \"~/.gradle/caches\", owner = \"gradle\" }]").unwrap();
        assert_eq!(
            config.tool_caches,
            vec![ToolCache::new(
                PathBuf::from("/home/u/.gradle/caches"),
                &["gradle"]
            )]
        );
        for (bad, says) in [
            ("tool_caches = [\"~/x\"]", "must be a list like"),
            (
                "tool_caches = [{ path = \"~/x\" }]",
                "needs a `path` and an `owner`",
            ),
            (
                "tool_caches = [{ path = \"x\", owner = \"y\" }]",
                "absolute",
            ),
            (
                "tool_caches = [{ path = \"~/x\", owner = \"/bin/y\" }]",
                "process name",
            ),
            (
                "tool_caches = [{ path = \"~/x\", owner = \"y\", size = 1 }]",
                "not `size`",
            ),
        ] {
            let err = parse(bad).unwrap_err();
            assert!(err.contains(says), "{bad}: {err}");
        }
    }

    #[test]
    fn empty_roots_are_refused() {
        assert!(parse("roots = []").unwrap_err().contains("at least one"));
    }

    #[test]
    fn unknown_key_lists_the_known_ones() {
        let err = parse("dormant = 3").unwrap_err();
        assert!(
            err.contains("`dormant`")
                && err.contains("`roots`, `excludes`, `dormant_days`, `tool_caches`"),
            "{err}"
        );
    }

    #[test]
    fn default_path_respects_absolute_xdg_config_home() {
        let home = Path::new(HOME);
        let default = PathBuf::from("/home/u/.config/disk-cleanup/config.toml");
        assert_eq!(default_path(home, None), default);
        assert_eq!(default_path(home, Some(OsStr::new("rel"))), default);
        assert_eq!(default_path(home, Some(OsStr::new(""))), default);
        assert_eq!(
            default_path(home, Some(OsStr::new("/xdg"))),
            PathBuf::from("/xdg/disk-cleanup/config.toml")
        );
    }

    #[test]
    fn missing_file_is_default_unless_required() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("none.toml");
        assert_eq!(
            Config::load(&file, Path::new(HOME), IfMissing::UseDefaults).unwrap(),
            Config::default()
        );
        let err = Config::load(&file, Path::new(HOME), IfMissing::Fail).unwrap_err();
        assert!(err.to_string().contains("none.toml"));
    }
}
