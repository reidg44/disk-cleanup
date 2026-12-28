//! Helpers shared by the integration tests.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

/// Creates `path` (and its parents) as a file holding `len` bytes.
#[allow(dead_code)] // Not every test binary writes files.
pub fn write_file(path: &Path, len: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; len]).unwrap();
}

/// Runs the binary with `HOME` at `home`, plus `args` and `env`. Clears the
/// `XDG_*_HOME` and tool-cache variables (`CARGO_HOME`, …) first so no real
/// config, Trash, history, or tool cache is used.
#[allow(dead_code)] // Not every test binary runs the CLI.
pub fn run(home: &Path, args: &[&str], env: &[(&str, &Path)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_disk-cleanup"));
    cmd.args(args);
    run_command(cmd, home, env)
}

/// [`run`] under macOS's `sandbox-exec`, refusing every read inside
/// `denied` with `EPERM`, as macOS privacy protection does.
#[allow(dead_code)] // Only the permission tests need it.
pub fn run_denying(home: &Path, denied: &[&Path], args: &[&str]) -> Output {
    let mut rules = String::new();
    for path in denied {
        rules.push_str(" (subpath \"");
        rules.push_str(&path.display().to_string());
        rules.push_str("\")");
    }
    let profile = format!("(version 1)(allow default)(deny file-read*{rules})");
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.args(["-p", &profile, env!("CARGO_BIN_EXE_disk-cleanup")])
        .args(args);
    run_command(cmd, home, &[])
}

/// Runs `cmd` with `HOME` at `home` and `env`, after clearing the variables
/// that would reach real config, Trash, history, or tool caches. `tests/fakes`
/// goes first on `PATH`, so its fake `tmutil` and `docker` answer instead of
/// the real ones (the fake Docker's daemon is down unless `FAKE_DOCKER_DF`
/// is set).
fn run_command(mut cmd: Command, home: &Path, env: &[(&str, &Path)]) -> Output {
    let fakes = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fakes");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(fakes).chain(std::env::split_paths(&path))).unwrap();
    cmd.env("HOME", home)
        .env("PATH", path)
        .env_remove("FAKE_TMUTIL_SNAPSHOTS")
        .env_remove("FAKE_TMUTIL_LOG")
        .env_remove("FAKE_DOCKER_DF")
        .env_remove("FAKE_DOCKER_LOG")
        .env_remove("FAKE_DOCKER_FREED")
        .env_remove("FAKE_DOCKER_IMAGES_FREED")
        .env_remove("FAKE_DOCKER_PRUNE_FAILS")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_STATE_HOME");
    for var in disk_cleanup::TOOL_CACHE_VARS {
        cmd.env_remove(var);
    }
    for (key, value) in env {
        cmd.env(key, value);
    }
    cmd.output().unwrap()
}

/// Sets the modified time of every file under `dir` to `days` days ago.
#[allow(dead_code)] // Not every test binary ages files.
pub fn age_files(dir: &Path, days: u64) {
    let time = SystemTime::now() - Duration::from_hours(24 * days);
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            age_files(&path, days);
        } else {
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(time)
                .unwrap();
        }
    }
}

/// The time `days` days ago.
#[allow(dead_code)] // Not every test binary needs it.
pub fn days_ago(days: u64) -> SystemTime {
    SystemTime::now() - Duration::from_hours(24 * days)
}

/// Sets both the last access and the last change of the file at `path` to
/// `days` days ago.
#[allow(dead_code)] // Not every test binary ages files.
pub fn age_file(path: &Path, days: u64) {
    let time = days_ago(days);
    let times = fs::FileTimes::new().set_accessed(time).set_modified(time);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(times)
        .unwrap();
}

/// Writes `text` as the default config file under `home`.
#[allow(dead_code)] // Not every test binary writes a config.
pub fn write_config(home: &Path, text: &str) {
    let file = home.join(".config/disk-cleanup/config.toml");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}
