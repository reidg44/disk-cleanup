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
