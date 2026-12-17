//! Helpers shared by the integration tests.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

/// Creates `path` (and its parents) as a file holding `len` bytes.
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
    cmd.args(args)
        .env("HOME", home)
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
