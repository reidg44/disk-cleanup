//! Untrashable space in `scan`: Docker Desktop's disk image (faked in a temp
//! home) and APFS local snapshots (the fake `tmutil` in `tests/fakes`).
//! macOS only.
#![cfg(target_os = "macos")]

mod common;

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use common::run;
use disk_cleanup::DOCKER_DISK_IMAGES;

/// A fake Docker disk image of `len` bytes under `home`.
fn docker_image(home: &Path, len: usize) -> PathBuf {
    let image = home.join(DOCKER_DISK_IMAGES[0]);
    common::write_file(&image, len);
    // The binary resolves HOME's symlinks (`/var` is `/private/var`).
    image.canonicalize().unwrap()
}

/// A snapshot listing file with `count` snapshot lines, for the fake `tmutil`.
fn snapshots(dir: &Path, count: usize) -> PathBuf {
    let file = dir.join("snapshots.txt");
    let mut lines = String::new();
    for i in 0..count {
        writeln!(lines, "com.apple.TimeMachine.2026-12-1{i}-101500.local").unwrap();
    }
    fs::write(&file, lines).unwrap();
    file
}

/// The run's stdout, after checking it succeeded.
fn stdout(out: &std::process::Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone()).unwrap()
}

#[test]
fn scan_shows_the_section_only_when_some_is_found() {
    let home = tempfile::tempdir().unwrap();
    let text = stdout(&run(home.path(), &["scan"], &[]));
    assert!(!text.contains("can't trash"), "{text}");

    let image = docker_image(home.path(), 50_000);
    let text = stdout(&run(home.path(), &["scan"], &[]));
    assert!(text.contains("Space disk-cleanup can't trash:"), "{text}");
    assert!(text.contains("Docker disk image"), "{text}");
    assert!(text.contains(&image.display().to_string()), "{text}");
    assert!(
        text.contains("Docker prune in `disk-cleanup clean`"),
        "{text}"
    );
    assert!(!text.contains("snapshot"), "{text}");
}

#[test]
fn scan_counts_local_snapshots_from_tmutil() {
    let home = tempfile::tempdir().unwrap();
    let listing = snapshots(home.path(), 3);
    let text = stdout(&run(
        home.path(),
        &["scan"],
        &[("FAKE_TMUTIL_SNAPSHOTS", &listing)],
    ));
    assert!(text.contains("3 APFS local snapshots."), "{text}");
    assert!(!text.contains("Docker"), "{text}");
}

#[test]
fn section_comes_after_the_total_and_before_free_space() {
    let home = tempfile::tempdir().unwrap();
    docker_image(home.path(), 1_000);
    let text = stdout(&run(home.path(), &["scan"], &[]));
    let total = text.find("Total:").unwrap();
    let section = text.find("can't trash").unwrap();
    assert!(total < section, "{text}");
    if let Some(free) = text.find("Free space") {
        assert!(section < free, "{text}");
    }
}

#[test]
fn json_lists_them_apart_from_the_candidates() {
    let home = tempfile::tempdir().unwrap();
    let image = docker_image(home.path(), 20_000);
    let listing = snapshots(home.path(), 2);
    let out = run(
        home.path(),
        &["scan", "--json"],
        &[("FAKE_TMUTIL_SNAPSHOTS", &listing)],
    );
    let json: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(json["candidates"], serde_json::json!([]));
    let untrashable = json["untrashable"].as_array().unwrap();
    assert_eq!(untrashable.len(), 2, "{json}");
    assert_eq!(untrashable[0]["kind"], "docker_disk_image");
    assert_eq!(untrashable[0]["path"], image.display().to_string());
    assert!(untrashable[0]["disk_size"].as_u64().unwrap() >= 20_000);
    assert_eq!(
        untrashable[1],
        serde_json::json!({"kind": "local_snapshots", "count": 2})
    );
}

#[test]
fn json_has_an_empty_list_when_there_is_none() {
    let home = tempfile::tempdir().unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&run(home.path(), &["scan", "--json"], &[]))).unwrap();
    assert_eq!(json["untrashable"], serde_json::json!([]));
}

#[test]
fn scan_only_lists_snapshots_and_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let image = docker_image(home.path(), 4_000);
    let before = fs::read(&image).unwrap();
    let log = home.path().join("tmutil.log");
    stdout(&run(home.path(), &["scan"], &[("FAKE_TMUTIL_LOG", &log)]));
    stdout(&run(
        home.path(),
        &["scan", "--json"],
        &[("FAKE_TMUTIL_LOG", &log)],
    ));
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "listlocalsnapshots /\nlistlocalsnapshots /\n"
    );
    assert_eq!(fs::read(&image).unwrap(), before);
}

#[test]
fn clean_never_reads_or_lists_them() {
    let home = tempfile::tempdir().unwrap();
    let image = docker_image(home.path(), 4_000);
    let listing = snapshots(home.path(), 2);
    let log = home.path().join("tmutil.log");
    let text = stdout(&run(
        home.path(),
        &["clean", "--no-picker"],
        &[
            ("FAKE_TMUTIL_SNAPSHOTS", &listing),
            ("FAKE_TMUTIL_LOG", &log),
        ],
    ));
    assert!(!text.contains("Docker"), "{text}");
    assert!(!text.contains("snapshot"), "{text}");
    assert!(!log.exists(), "clean ran tmutil");
    assert!(image.exists());
}
