//! End-to-end tests of `disk-cleanup scan`. Every test works inside a temp dir.

use std::fs;

use tempfile::TempDir;

mod common;
use common::{run, write_file};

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

#[test]
fn human_output_lists_largest_first_then_total() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    let out = run(&root, &["scan"], &[]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].contains("build artifact"), "{text}");
    // Paths under the home folder show as `~/…`.
    assert!(lines[0].ends_with("  ~/large/node_modules"), "{text}");
    assert!(lines[1].ends_with("  ~/small/target"), "{text}");
    assert!(lines[2].starts_with("Total"), "{text}");
    assert!(lines[2].contains("2 candidates"), "{text}");
}

#[test]
fn root_flag_changes_the_scan_root() {
    let home = TempDir::new().unwrap();
    let other = sample_home();
    let root = other.path().canonicalize().unwrap();
    let out = run(
        home.path(),
        &["scan", "--root", root.to_str().unwrap()],
        &[],
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("2 candidates"), "{text}");
}

#[test]
fn json_prints_candidates_with_kind_path_and_bytes() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    let out = run(&root, &["scan", "--json"], &[]);
    assert!(out.status.success());
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let list = value["candidates"].as_array().unwrap();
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
    run(&root, &["scan"], &[]);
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
    let out = run(&root, &["scan"], &[]);
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(out.status.success());
    let note = String::from_utf8(out.stderr).unwrap();
    assert!(note.contains("Couldn't read 1 folder"), "{note}");
}

#[test]
fn missing_root_fails_cleanly() {
    let home = TempDir::new().unwrap();
    let missing = home.path().join("not-here");
    let out = run(
        home.path(),
        &["scan", "--root", missing.to_str().unwrap()],
        &[],
    );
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
    let out = run(&root, &["scan", "--root", library.to_str().unwrap()], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr).unwrap().contains("exclude"));
}

#[test]
fn xdg_data_home_trash_is_excluded() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    write_file(&root.join("xdg/Trash/files/p/Cargo.toml"), 10);
    write_file(&root.join("xdg/Trash/files/p/target/a"), 10);
    let out = run(&root, &["scan"], &[("XDG_DATA_HOME", &root.join("xdg"))]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("2 candidates"), "{text}");
}

// Free space (#29). The value is the real disk's, so only its shape is checked.

/// Whether `text` has a "Free space on your home disk: <size>." line.
fn has_free_space_line(text: &str) -> bool {
    text.lines().any(|l| {
        l.strip_prefix("Free space on your home disk: ")
            .is_some_and(|rest| rest.ends_with("B."))
    })
}

#[test]
fn scan_and_the_clean_dry_run_show_the_home_disk_free_space() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    for args in [&["scan"][..], &["clean", "--no-picker"][..]] {
        let out = run(&root, args, &[]);
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(has_free_space_line(&text), "{args:?}: {text}");
    }
}

#[test]
fn scan_json_has_free_space_in_bytes() {
    let home = sample_home();
    let root = home.path().canonicalize().unwrap();
    let out = run(&root, &["scan", "--json"], &[]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(json["free_space"].as_u64().is_some_and(|n| n > 0), "{json}");
    assert!(json["candidates"].is_array() && json["skipped"].is_array());
}
