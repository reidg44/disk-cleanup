//! Helpers shared by the integration tests.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

/// Creates `path` (and its parents) as a file holding `len` bytes.
pub fn write_file(path: &Path, len: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; len]).unwrap();
}

/// Runs the binary with `HOME` at `home`, plus `args` and `env`. Clears
/// `XDG_CONFIG_HOME` first so no real config file is read.
#[allow(dead_code)] // Not every test binary runs the CLI.
pub fn run(home: &Path, args: &[&str], env: &[(&str, &Path)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_disk-cleanup"));
    cmd.args(args)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME");
    for (key, value) in env {
        cmd.env(key, value);
    }
    cmd.output().unwrap()
}
