//! End-to-end tests of `disk-cleanup scan`. Every test works inside a temp dir.

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

mod common;
use common::write_file;

/// Builds a temp home holding a small and a large build artifact.
fn sample_home() -> TempDir {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("small/Cargo.toml"), 10);
    write_file(&h.join("small/target/a"), 10);
    write_file(&h.join("large/package.json"), 10);
    write_file(&h.join("large/node_modules/b"), 200_000);
    home
}

/// Runs the binary with `HOME` pointed at `home`.
fn run(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_disk-cleanup"))
        .args(args)
        .env("HOME", home)
        .output()
        .unwrap()
}

#[test]
fn human_output_lists_largest_first_then_total() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    let out = run(&root, &["scan"]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].contains("build artifact"), "{text}");
    assert!(lines[0].ends_with(&root.join("large/node_modules").display().to_string()));
    assert!(lines[1].ends_with(&root.join("small/target").display().to_string()));
    assert!(lines[2].starts_with("Total"), "{text}");
    assert!(lines[2].contains("2 candidates"), "{text}");
}

#[test]
fn root_flag_changes_the_scan_root() {
    let home = TempDir::new().unwrap();
    let other = sample_home();
    let root = other.path().canonicalize().unwrap();
    let out = run(home.path(), &["scan", "--root", root.to_str().unwrap()]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("2 candidates"), "{text}");
}

#[test]
fn json_prints_candidates_with_kind_path_and_bytes() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    let out = run(&root, &["scan", "--json"]);
    assert!(out.status.success());
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let list = value.as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["clutter_kind"], "build_artifact");
    assert_eq!(
        list[0]["path"],
        root.join("large/node_modules").display().to_string()
    );
    assert!(list[0]["reclaimable_size"].as_u64().unwrap() >= 200_000);
}

#[test]
fn scan_changes_nothing_on_disk() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    let before = fs::read_dir(root.join("large/node_modules"))
        .unwrap()
        .count();
    run(&root, &["scan"]);
    assert_eq!(
        fs::read_dir(root.join("large/node_modules"))
            .unwrap()
            .count(),
        before
    );
    assert!(root.join("small/target/a").exists());
}

#[test]
fn unreadable_folders_get_a_one_line_note() {
    use std::os::unix::fs::PermissionsExt;
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    write_file(&root.join("locked/x"), 1);
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    let out = run(&root, &["scan"]);
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(out.status.success());
    let note = String::from_utf8(out.stderr).unwrap();
    assert!(note.contains("Couldn't read 1 folder"), "{note}");
}

#[test]
fn missing_root_fails_cleanly() {
    let home = TempDir::new().unwrap();
    let missing = home.path().join("not-here");
    let out = run(home.path(), &["scan", "--root", missing.to_str().unwrap()]);
    assert!(!out.status.success());
    assert_ne!(String::from_utf8(out.stderr).unwrap(), "");
}

#[test]
fn scan_root_inside_an_exclude_is_refused() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    write_file(&root.join("Library/p/Cargo.toml"), 10);
    write_file(&root.join("Library/p/target/a"), 10);
    let library = root.join("Library");
    let out = run(&root, &["scan", "--root", library.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr).unwrap().contains("exclude"));
}

#[test]
fn xdg_data_home_trash_is_excluded() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    write_file(&root.join("xdg/Trash/files/p/Cargo.toml"), 10);
    write_file(&root.join("xdg/Trash/files/p/target/a"), 10);
    let out = Command::new(env!("CARGO_BIN_EXE_disk-cleanup"))
        .args(["scan"])
        .env("HOME", &root)
        .env("XDG_DATA_HOME", root.join("xdg"))
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("2 candidates"), "{text}");
}
