//! The config file: `~/.config/disk-cleanup/config.toml` (or under
//! `$XDG_CONFIG_HOME`), on both macOS and Linux.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::app_cache::DEFAULT_APP_CACHE_MIN;
use crate::large_file::{
    DEFAULT_LARGE_FILE_MIN, DEFAULT_STALE_DOWNLOAD_DAYS, DEFAULT_STALE_DOWNLOAD_MIN,
};
use crate::tool_cache::CacheLocation;

/// Every key the config file accepts. Later slices add theirs here.
const KNOWN_KEYS: &[&str] = &[
    "roots",
    "excludes",
    "dormant_days",
    "tool_caches",
    "app_caches",
    "large_file_min",
    "app_cache_min",
    "stale_download_min",
    "stale_download_days",
];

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
    pub tool_caches: Vec<CacheLocation>,
    /// App caches added on top of the ones in the system's cache location
    /// (the `app_caches` key).
    pub app_caches: Vec<CacheLocation>,
    /// Reclaimable size in bytes from which a file under a scan root is a
    /// large file.
    pub large_file_min: u64,
    /// Reclaimable size in bytes below which an app cache is hidden (unless
    /// the config's `app_caches` adds it).
    pub app_cache_min: u64,
    /// Reclaimable size in bytes from which an unopened file in `~/Downloads`
    /// is a large file.
    pub stale_download_min: u64,
    /// Days a file in `~/Downloads` must go unopened and unchanged.
    pub stale_download_days: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            scan_roots: None,
            excludes: Vec::new(),
            dormant_days: DEFAULT_DORMANT_DAYS,
            tool_caches: Vec::new(),
            app_caches: Vec::new(),
            large_file_min: DEFAULT_LARGE_FILE_MIN,
            app_cache_min: DEFAULT_APP_CACHE_MIN,
            stale_download_min: DEFAULT_STALE_DOWNLOAD_MIN,
            stale_download_days: DEFAULT_STALE_DOWNLOAD_DAYS,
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
    Write(io::Error),
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = self.file.display();
        match &self.problem {
            Problem::Read(e) => write!(f, "can't read config file {file}: {e}"),
            Problem::Write(e) => write!(f, "can't write config file {file}: {e}"),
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

/// Adds `path` to `excludes` in the config file at `file`, so every later
/// scan skips it. Keeps the file's other keys and its comments. Creates the
/// key, or the file and its folder, when missing. A path under `home` is
/// written as `~/...`. A path already listed changes nothing.
///
/// # Errors
///
/// When the file can't be read or written, or isn't a valid config (then it
/// is left as it was).
pub fn add_exclude(file: &Path, home: &Path, path: &Path) -> Result<(), ConfigError> {
    let error = |problem| ConfigError {
        file: file.to_path_buf(),
        problem,
    };
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(error(Problem::Read(e))),
    };
    // The file must be a valid config before and after the change.
    Config::parse(&text, home).map_err(|why| error(Problem::Invalid(why)))?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        error(Problem::Invalid(e.to_string().trim().to_owned()))
    })?;
    let entry = match path.strip_prefix(home) {
        Ok(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    };
    let item = doc
        .entry("excludes")
        .or_insert_with(|| toml_edit::value(toml_edit::Array::new()));
    let Some(list) = item.as_array_mut() else {
        return Err(error(Problem::Invalid(
            "`excludes` must be a list of paths".to_owned(),
        )));
    };
    let listed = list
        .iter()
        .filter_map(toml_edit::Value::as_str)
        .any(|raw| expand_path(raw, home).as_deref() == Some(path));
    if listed {
        return Ok(());
    }
    list.push(entry);
    let new_text = doc.to_string();
    Config::parse(&new_text, home).map_err(|why| error(Problem::Invalid(why)))?;
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| error(Problem::Write(e)))?;
    }
    fs::write(file, new_text).map_err(|e| error(Problem::Write(e)))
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
        let caches = |key: &str, example: &str| {
            table
                .get(key)
                .map(|v| cache_list(key, example, v, home))
                .transpose()
                .map(Option::unwrap_or_default)
        };
        let tool_caches = caches(
            "tool_caches",
            "{ path = \"~/.gradle/caches\", owner = \"gradle\" }",
        )?;
        let app_caches = caches(
            "app_caches",
            "{ path = \"~/Library/Application Support/Slack/Cache\", owner = \"Slack\" }",
        )?;
        let size = |key: &str, default| table.get(key).map_or(Ok(default), |v| byte_size(key, v));
        let large_file_min = size("large_file_min", DEFAULT_LARGE_FILE_MIN)?;
        let app_cache_min = size("app_cache_min", DEFAULT_APP_CACHE_MIN)?;
        let stale_download_min = size("stale_download_min", DEFAULT_STALE_DOWNLOAD_MIN)?;
        let stale_download_days = table
            .get("stale_download_days")
            .map(|v| positive_integer("stale_download_days", v))
            .transpose()?
            .unwrap_or(DEFAULT_STALE_DOWNLOAD_DAYS);
        Ok(Self {
            scan_roots,
            excludes,
            dormant_days,
            tool_caches,
            app_caches,
            large_file_min,
            app_cache_min,
            stale_download_min,
            stale_download_days,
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

/// Reads a size of at least 1 byte: a whole number of bytes, or a string of
/// a whole number and a decimal unit (`"500 MB"`, `"1GB"`).
fn byte_size(key: &str, value: &Value) -> Result<u64, String> {
    let bad = || {
        format!(
            "`{key}` must be a size of at least 1 byte, like {key} = \"500 MB\" or {key} = 500000000"
        )
    };
    let bytes = match value {
        Value::Integer(n) => u64::try_from(*n).map_err(|_| bad())?,
        Value::String(text) => parse_size(text).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if bytes == 0 { Err(bad()) } else { Ok(bytes) }
}

/// Parses `"<whole number> [unit]"`; units are B, kB, MB, GB, TB (decimal,
/// any case).
fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let number: u64 = digits.parse().ok()?;
    let scale: u64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "kb" => 1_000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "tb" => 1_000_000_000_000,
        _ => return None,
    };
    number.checked_mul(scale)
}

/// Reads `tool_caches` or `app_caches` (`key`): a list of
/// `{ path = "...", owner = "..." }` tables. `example` is one entry, for the
/// error message.
fn cache_list(
    key: &str,
    example: &str,
    value: &Value,
    home: &Path,
) -> Result<Vec<CacheLocation>, String> {
    let expected = format!("`{key}` must be a list like {key} = [{example}]");
    let Value::Array(items) = value else {
        return Err(format!("{expected}, not a {}", value.type_str()));
    };
    items
        .iter()
        .map(|item| {
            let Value::Table(entry) = item else {
                return Err(format!("{expected}, but it holds a {}", item.type_str()));
            };
            if let Some(field) = entry.keys().find(|k| *k != "path" && *k != "owner") {
                return Err(format!(
                    "`{key}` entries take `path` and `owner`, not `{field}`"
                ));
            }
            let (Some(Value::String(raw)), Some(Value::String(owner))) =
                (entry.get("path"), entry.get("owner"))
            else {
                return Err(format!(
                    "{expected}: each entry needs a `path` and an `owner` (the process or app name)"
                ));
            };
            if owner.trim().is_empty() || owner.contains('/') {
                return Err(format!(
                    "`{key}` owner \"{owner}\" must be a process or app name, like \"gradle\" or \"Slack\""
                ));
            }
            let path = expand_path(raw, home).ok_or_else(|| {
                format!("`{key}` holds \"{raw}\"; paths must be absolute or start with ~/")
            })?;
            Ok(CacheLocation::new(path, &[owner.trim()]))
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

    // Adding an exclude from the picker (#31).

    /// A temp home and its config file path (not created).
    fn temp_config() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::TempDir::new().unwrap();
        let home = dir.path().to_path_buf();
        let file = home.join(".config/disk-cleanup/config.toml");
        (dir, home, file)
    }

    #[test]
    fn add_exclude_creates_the_file_with_just_that_exclude() {
        let (_dir, home, file) = temp_config();
        add_exclude(&file, &home, &home.join("p/target")).unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "excludes = [\"~/p/target\"]\n"
        );
        let config = Config::load(&file, &home, IfMissing::Fail).unwrap();
        assert_eq!(config.excludes, vec![home.join("p/target")]);
    }

    #[test]
    fn add_exclude_keeps_comments_and_other_keys() {
        let (_dir, home, file) = temp_config();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let before =
            "# my settings\ndormant_days = 10 # ten\nexcludes = [\n  \"~/a\", # keep a\n]\n";
        fs::write(&file, before).unwrap();
        add_exclude(&file, &home, Path::new("/data/b")).unwrap();
        let after = fs::read_to_string(&file).unwrap();
        for kept in ["# my settings", "dormant_days = 10 # ten", "# keep a"] {
            assert!(after.contains(kept), "{kept}: {after}");
        }
        let config = Config::load(&file, &home, IfMissing::Fail).unwrap();
        assert_eq!(
            config.excludes,
            vec![home.join("a"), PathBuf::from("/data/b")]
        );
        assert_eq!(config.dormant_days, 10);
    }

    #[test]
    fn add_exclude_adds_the_key_and_skips_a_path_already_listed() {
        let (_dir, home, file) = temp_config();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "dormant_days = 5\n").unwrap();
        add_exclude(&file, &home, &home.join("x")).unwrap();
        add_exclude(&file, &home, &home.join("x")).unwrap();
        let config = Config::load(&file, &home, IfMissing::Fail).unwrap();
        assert_eq!(config.excludes, vec![home.join("x")]);
        assert_eq!(config.dormant_days, 5);
    }

    #[test]
    fn add_exclude_changes_nothing_when_it_cant() {
        let (_dir, home, file) = temp_config();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        for bad in ["excludes = \"~/x\"\n", "not toml = = 1\n", "mystery = 1\n"] {
            fs::write(&file, bad).unwrap();
            assert!(add_exclude(&file, &home, &home.join("y")).is_err(), "{bad}");
            assert_eq!(fs::read_to_string(&file).unwrap(), bad);
        }
        // A file that can't be written.
        fs::write(&file, "").unwrap();
        let read_only = |mode| {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
        };
        read_only(0o444);
        let err = add_exclude(&file, &home, &home.join("y")).unwrap_err();
        read_only(0o644);
        assert!(err.to_string().contains("can't write config file"), "{err}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "");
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
            vec![CacheLocation::new(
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
                "process or app name",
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
    fn app_caches_take_a_path_and_an_owner() {
        let config = parse(
            "app_caches = [{ path = \"~/Library/Application Support/Slack/Cache\", owner = \"Slack\" }]",
        )
        .unwrap();
        assert_eq!(
            config.app_caches,
            vec![CacheLocation::new(
                PathBuf::from("/home/u/Library/Application Support/Slack/Cache"),
                &["Slack"]
            )]
        );
        assert_eq!(config.tool_caches, Vec::new());
        for (bad, says) in [
            ("app_caches = \"~/x\"", "`app_caches` must be a list like"),
            (
                "app_caches = [{ path = \"~/x\", owner = \"/A.app\" }]",
                "`app_caches` owner",
            ),
            (
                "app_caches = [{ path = \"~/x\", owner = \"y\", size = 1 }]",
                "`app_caches` entries take",
            ),
        ] {
            let err = parse(bad).unwrap_err();
            assert!(err.contains(says), "{bad}: {err}");
        }
    }

    #[test]
    fn large_file_keys_default_and_take_sizes() {
        let config = parse("").unwrap();
        assert_eq!(config.large_file_min, 1_000_000_000);
        assert_eq!(config.app_cache_min, 10_000_000);
        assert_eq!(
            parse("app_cache_min = \"1 MB\"").unwrap().app_cache_min,
            1_000_000
        );
        assert!(
            parse("app_cache_min = 0")
                .unwrap_err()
                .contains("`app_cache_min` must be a size")
        );
        assert_eq!(config.stale_download_min, 100_000_000);
        assert_eq!(config.stale_download_days, 90);
        let config =
            parse("large_file_min = \"2 GB\"\nstale_download_min = 5000\nstale_download_days = 7")
                .unwrap();
        assert_eq!(config.large_file_min, 2_000_000_000);
        assert_eq!(config.stale_download_min, 5_000);
        assert_eq!(config.stale_download_days, 7);
        for (text, bytes) in [
            ("500mb", 500_000_000),
            ("1 kB", 1_000),
            ("42", 42),
            ("3 TB", 3_000_000_000_000),
        ] {
            assert_eq!(parse_size(text), Some(bytes), "{text}");
        }
    }

    #[test]
    fn bad_sizes_name_the_key() {
        for bad in [
            "large_file_min = 0",
            "large_file_min = -1",
            "large_file_min = \"1.5 GB\"",
            "large_file_min = \"1 GiB\"",
            "large_file_min = \"GB\"",
            "large_file_min = true",
            "large_file_min = \"99999999999 TB\"",
        ] {
            let err = parse(bad).unwrap_err();
            assert!(
                err.contains("`large_file_min` must be a size"),
                "{bad}: {err}"
            );
        }
        let err = parse("stale_download_days = 0").unwrap_err();
        assert!(
            err.contains("`stale_download_days` must be a whole number"),
            "{err}"
        );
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
                && err.contains("`roots`, `excludes`, `dormant_days`, `tool_caches`, `app_caches`, `large_file_min`, `app_cache_min`, `stale_download_min`, `stale_download_days`"),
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
