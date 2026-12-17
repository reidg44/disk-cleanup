//! Scan records: every `scan` and `clean` appends one line to `scans.jsonl`,
//! and `scan` says how each clutter kind changed since the last scan of the
//! same scan roots. Every test works inside a temp home; none uses the real
//! Trash (the `clean --trash` test has nothing pre-ticked to trash).

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

mod common;
use common::{run, write_file};

fn temp_home() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    (dir, home)
}

/// A recently changed Rust project with a `target/` build artifact, so
/// `clean --trash` leaves it alone.
fn project(home: &Path) {
    write_file(&home.join("proj/Cargo.toml"), 10);
    write_file(&home.join("proj/target/a"), 10_000);
}

fn scans_file(home: &Path) -> PathBuf {
    home.join(".local/state/disk-cleanup/scans.jsonl")
}

fn lines(home: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(scans_file(home))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn stdout(home: &Path, args: &[&str]) -> String {
    let out = run(home, args, &[]);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn home_str(home: &Path) -> String {
    home.display().to_string()
}

#[test]
fn second_scan_shows_what_grew() {
    let (_dir, home) = temp_home();
    project(&home);
    let root = home_str(&home);
    let first = stdout(&home, &["scan", "--root", &root]);
    assert!(!first.contains("Since last scan"), "{first}");
    let recorded = lines(&home);
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0]["scan_roots"][0], root.as_str());
    assert!(recorded[0]["reclaimable_size"]["build_artifact"].as_u64() > Some(0));

    write_file(&home.join("proj/target/b"), 2_000_000);
    let second = stdout(&home, &["scan", "--root", &root]);
    let line = second
        .lines()
        .find(|l| l.starts_with("Since last scan ("))
        .unwrap_or_else(|| panic!("{second}"));
    assert!(line.contains("build artifacts +2.0 MB"), "{line}");
    assert!(line.contains("tool caches 0 B"), "{line}");
    assert!(
        !second.contains(" grew "),
        "2 MB is under the growth minimum: {second}"
    );
    assert_eq!(lines(&home).len(), 2);
    assert!(lines(&home)[1]["candidates"][0]["path"].is_string());
}

/// 110 MB: over the 100 MB growth minimum. Reclaimable size counts disk
/// blocks, so the file is written out, not sparse.
const GROWN: usize = 110_000_000;

#[test]
fn second_scan_names_the_growers_and_marks_new_ones() {
    let (_dir, home) = temp_home();
    project(&home);
    let root = home_str(&home);
    stdout(&home, &["scan", "--root", &root]);
    write_file(&home.join("proj/target/big"), GROWN);
    write_file(&home.join("web/package.json"), 10);
    write_file(&home.join("web/node_modules/big"), GROWN);
    let second = stdout(&home, &["scan", "--root", &root]);
    let since = second
        .lines()
        .position(|l| l.starts_with("Since last scan ("))
        .unwrap_or_else(|| panic!("{second}"));
    let growers: Vec<&str> = second
        .lines()
        .skip(since + 1)
        .take_while(|l| l.starts_with("  "))
        .collect();
    assert_eq!(growers.len(), 2, "{second}");
    assert!(
        growers
            .iter()
            .any(|l| l.starts_with("  target in ~/proj grew 110.0 MB") && !l.ends_with("(new)")),
        "{second}"
    );
    assert!(
        growers
            .iter()
            .any(|l| l.starts_with("  node_modules in ~/web grew 11") && l.ends_with("(new)")),
        "{second}"
    );
}

#[test]
fn json_carries_the_growers() {
    let (_dir, home) = temp_home();
    project(&home);
    let root = home_str(&home);
    stdout(&home, &["scan", "--json", "--root", &root]);
    write_file(&home.join("proj/target/big"), GROWN);
    let second: serde_json::Value =
        serde_json::from_str(&stdout(&home, &["scan", "--json", "--root", &root])).unwrap();
    let grew = &second["since_last_scan"]["grew"];
    assert_eq!(grew.as_array().map(Vec::len), Some(1), "{grew}");
    assert_eq!(
        grew[0]["path"],
        home.join("proj/target").display().to_string().as_str()
    );
    assert_eq!(grew[0]["kind"], "build_artifact");
    assert!(grew[0]["before"].as_u64() > Some(0), "{grew}");
    assert!(grew[0]["after"].as_u64() >= Some(GROWN as u64), "{grew}");
}

#[test]
fn an_older_line_without_candidates_gives_no_growers() {
    let (_dir, home) = temp_home();
    project(&home);
    let root = home_str(&home);
    stdout(&home, &["scan", "--root", &root]);
    // Strip the candidate list, as a line written before #37 looks.
    let mut line = lines(&home).remove(0);
    line.as_object_mut().unwrap().remove("candidates");
    fs::write(scans_file(&home), format!("{line}\n")).unwrap();
    write_file(&home.join("proj/target/big"), GROWN);
    let second = stdout(&home, &["scan", "--root", &root]);
    assert!(second.contains("Since last scan ("), "{second}");
    assert!(second.contains("build artifacts +110"), "{second}");
    assert!(!second.contains(" grew "), "{second}");
}

#[test]
fn other_scan_roots_are_not_compared() {
    let (_dir, home) = temp_home();
    project(&home);
    fs::create_dir_all(home.join("other")).unwrap();
    stdout(&home, &["scan", "--root", &home_str(&home)]);
    let other = home.join("other");
    let text = stdout(&home, &["scan", "--root", &other.display().to_string()]);
    assert!(!text.contains("Since last scan"), "{text}");
    assert_eq!(lines(&home).len(), 2);
}

#[test]
fn json_carries_since_last_scan() {
    let (_dir, home) = temp_home();
    project(&home);
    let root = home_str(&home);
    let first: serde_json::Value =
        serde_json::from_str(&stdout(&home, &["scan", "--json", "--root", &root])).unwrap();
    assert_eq!(first["since_last_scan"], serde_json::Value::Null);
    write_file(&home.join("proj/target/b"), 2_000_000);
    let second: serde_json::Value =
        serde_json::from_str(&stdout(&home, &["scan", "--json", "--root", &root])).unwrap();
    let since = &second["since_last_scan"];
    assert_eq!(since["time"], lines(&home)[0]["time"]);
    assert!(
        since["change"]["build_artifact"].as_i64() >= Some(2_000_000),
        "{since}"
    );
    assert_eq!(since["change"]["large_file"], 0);
}

#[test]
fn clean_records_but_shows_no_comparison() {
    let (_dir, home) = temp_home();
    project(&home);
    let root = home_str(&home);
    stdout(&home, &["scan", "--root", &root]);
    let dry = stdout(&home, &["clean", "--no-picker", "--root", &root]);
    assert!(!dry.contains("Since last scan"), "{dry}");
    // Guard: `--trash` below must find nothing to trash, so it never
    // reaches the real Trash.
    assert!(dry.contains("Dry run: would trash 0 candidates"), "{dry}");
    let trash = stdout(&home, &["clean", "--trash", "--root", &root]);
    assert!(!trash.contains("Since last scan"), "{trash}");
    assert!(trash.contains("Nothing was trashed"), "{trash}");
    // The `--trash` line holds the sizes found by its scan.
    let recorded = lines(&home);
    assert_eq!(recorded.len(), 3);
    assert_eq!(
        recorded[2]["reclaimable_size"],
        recorded[0]["reclaimable_size"]
    );
    assert!(home.join("proj/target/a").exists());
}

#[test]
fn a_malformed_line_is_skipped() {
    let (_dir, home) = temp_home();
    project(&home);
    let root = home_str(&home);
    stdout(&home, &["scan", "--root", &root]);
    let mut text = fs::read_to_string(scans_file(&home)).unwrap();
    text.push_str("{not json\n");
    fs::write(scans_file(&home), text).unwrap();
    let again = stdout(&home, &["scan", "--root", &root]);
    assert!(again.contains("Since last scan ("), "{again}");
    assert_eq!(lines(&home).len(), 2, "the bad line is dropped on write");
}

#[test]
fn an_unwritable_state_folder_warns_and_exits_zero() {
    let (_dir, home) = temp_home();
    project(&home);
    // A file where the state folder should be: nothing can be created in it.
    let state = home.join("state-is-a-file");
    fs::write(&state, "").unwrap();
    let out = run(
        &home,
        &["scan", "--root", &home_str(&home)],
        &[("XDG_STATE_HOME", &state)],
    );
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("couldn't record this scan in"), "{err}");
    assert_eq!(err.matches("couldn't record").count(), 1, "{err}");
}
