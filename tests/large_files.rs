//! Large files: found under the scan roots and in `~/Downloads`, shown in
//! their own picker section, never pre-ticked, and never trashed by a
//! non-interactive `clean --trash`. Every test works inside a temp dir; none
//! uses the real Trash.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use std::cell::RefCell;

use disk_cleanup::{
    Candidate, ClutterKind, Entry, Excludes, Group, History, OwnerCheck, Picker, ScanReport,
    TrashError, TrashPlan, Trasher, find_unopened_downloads, plan, render_dry_run, scan_all,
    trash_candidates,
};
use tempfile::TempDir;

mod common;
use common::{age_file, age_files, days_ago, run, write_config, write_file};

fn temp_home() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    (dir, home)
}

fn large_files(report: &ScanReport) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = report
        .candidates
        .iter()
        .filter(|c| c.clutter_kind == ClutterKind::LargeFile)
        .map(|c| c.path.clone())
        .collect();
    paths.sort();
    paths
}

#[test]
fn large_files_under_the_scan_root_are_candidates() {
    let (_dir, home) = temp_home();
    write_file(&home.join("videos/big.mov"), 300_000);
    write_file(&home.join("videos/small.mov"), 50_000);
    let report = scan_all(
        std::slice::from_ref(&home),
        &Excludes::builtin(&home),
        Some(200_000),
    );
    assert_eq!(large_files(&report), vec![home.join("videos/big.mov")]);
    let big = &report.candidates[0];
    assert!(big.reclaimable_size >= 300_000, "{big:?}");
}

#[test]
fn no_threshold_finds_no_large_files() {
    let (_dir, home) = temp_home();
    write_file(&home.join("big.mov"), 300_000);
    let report = scan_all(std::slice::from_ref(&home), &Excludes::builtin(&home), None);
    assert!(report.candidates.is_empty(), "{:?}", report.candidates);
}

#[test]
fn large_files_inside_excludes_build_artifacts_or_symlinks_are_not_candidates() {
    let (_dir, home) = temp_home();
    write_file(&home.join("Library/big.bin"), 300_000);
    write_file(&home.join("Dropbox/big.bin"), 300_000);
    write_file(&home.join("p/Cargo.toml"), 10);
    write_file(&home.join("p/target/big.rlib"), 300_000);
    write_file(&home.join("real/big.iso"), 300_000);
    std::os::unix::fs::symlink(home.join("real/big.iso"), home.join("link.iso")).unwrap();
    let report = scan_all(
        std::slice::from_ref(&home),
        &Excludes::builtin(&home),
        Some(200_000),
    );
    assert_eq!(large_files(&report), vec![home.join("real/big.iso")]);
}

#[test]
fn a_hardlinked_file_with_a_link_elsewhere_frees_nothing_and_is_skipped() {
    let (_dir, home) = temp_home();
    write_file(&home.join("store/big.bin"), 300_000);
    fs::create_dir_all(home.join("scan")).unwrap();
    fs::hard_link(home.join("store/big.bin"), home.join("scan/big.bin")).unwrap();
    let report = scan_all(
        &[home.join("scan")],
        &Excludes::builtin(&home),
        Some(200_000),
    );
    assert!(large_files(&report).is_empty(), "{:?}", report.candidates);
}

#[test]
fn unopened_downloads_are_candidates() {
    let (_dir, home) = temp_home();
    let downloads = home.join("Downloads");
    write_file(&downloads.join("old.dmg"), 150_000);
    age_file(&downloads.join("old.dmg"), 120);
    write_file(&downloads.join("nested/old.zip"), 150_000);
    age_file(&downloads.join("nested/old.zip"), 120);
    write_file(&downloads.join("recent.dmg"), 150_000);
    write_file(&downloads.join("tiny.pdf"), 10_000);
    age_file(&downloads.join("tiny.pdf"), 120);

    let report =
        find_unopened_downloads(&downloads, &Excludes::builtin(&home), 100_000, days_ago(90));

    assert_eq!(
        large_files(&report),
        vec![downloads.join("nested/old.zip"), downloads.join("old.dmg")]
    );
}

#[test]
fn a_download_opened_or_changed_recently_is_not_unopened() {
    let (_dir, home) = temp_home();
    let downloads = home.join("Downloads");
    let opened = downloads.join("opened.dmg");
    write_file(&opened, 150_000);
    let old = days_ago(120);
    fs::File::options()
        .write(true)
        .open(&opened)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(old))
        .unwrap();
    let changed = downloads.join("changed.dmg");
    write_file(&changed, 150_000);
    fs::File::options()
        .write(true)
        .open(&changed)
        .unwrap()
        .set_times(fs::FileTimes::new().set_accessed(old))
        .unwrap();

    let report =
        find_unopened_downloads(&downloads, &Excludes::builtin(&home), 100_000, days_ago(90));

    assert!(large_files(&report).is_empty(), "{:?}", report.candidates);
}

#[test]
fn missing_downloads_folder_finds_nothing() {
    let (_dir, home) = temp_home();
    let report = find_unopened_downloads(
        &home.join("Downloads"),
        &Excludes::builtin(&home),
        100_000,
        days_ago(90),
    );
    assert_eq!(report.candidates, Vec::new());
    assert_eq!(report.unreadable, 0);
}

#[test]
fn a_file_matching_both_rules_is_listed_once() {
    let (_dir, home) = temp_home();
    let both = home.join("Downloads/huge.iso");
    write_file(&both, 300_000);
    age_file(&both, 120);
    let mut report = scan_all(
        std::slice::from_ref(&home),
        &Excludes::builtin(&home),
        Some(200_000),
    );
    report.merge(find_unopened_downloads(
        &home.join("Downloads"),
        &Excludes::builtin(&home),
        100_000,
        days_ago(90),
    ));
    assert_eq!(large_files(&report), vec![both]);
}

#[test]
fn large_files_are_never_pre_tickable() {
    let (_dir, home) = temp_home();
    write_file(&home.join("big.mov"), 300_000);
    write_file(&home.join("old/Cargo.toml"), 10);
    write_file(&home.join("old/target/a"), 5_000);
    age_files(&home.join("old"), 40);
    let excludes = Excludes::builtin(&home);
    let report = scan_all(std::slice::from_ref(&home), &excludes, Some(200_000));

    let plan = plan(report, &excludes, days_ago(30));

    let to_trash: Vec<&Path> = plan.to_trash.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(to_trash, vec![home.join("old/target")]);
    assert_eq!(plan.left_out.len(), 1);
    assert_eq!(plan.left_out[0].clutter_kind, ClutterKind::LargeFile);
    let text = render_dry_run(&plan, 30, &home);
    assert!(
        text.contains("Left out 1 large file: it can't be rebuilt"),
        "{text}"
    );
}

fn candidate(kind: ClutterKind, path: &str, size: u64) -> Candidate {
    Candidate {
        clutter_kind: kind,
        path: PathBuf::from(path),
        reclaimable_size: size,
        owners: Vec::new(),
        in_use: false,
        never_pre_ticked: None,
    }
}

#[test]
fn the_picker_shows_large_files_last_in_a_not_rebuildable_section() {
    let mut picker = Picker::new(TrashPlan {
        // Even if a plan wrongly offered one, the picker wouldn't pre-tick it.
        to_trash: vec![
            candidate(ClutterKind::BuildArtifact, "/old/target", 5_000),
            candidate(ClutterKind::LargeFile, "/movie.mov", 9_000_000),
        ],
        left_out: vec![candidate(ClutterKind::LargeFile, "/iso.iso", 2_000_000)],
    });
    assert_eq!(
        picker.visible(),
        vec![
            Entry::Header(Group::Kind(ClutterKind::BuildArtifact)),
            Entry::Row(0),
            Entry::Header(Group::Kind(ClutterKind::LargeFile)),
            Entry::Row(1),
            Entry::Row(2),
        ]
    );
    let rows: Vec<(&str, bool)> = picker
        .rows()
        .iter()
        .map(|r| (r.candidate.path.to_str().unwrap(), r.ticked))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("/old/target", true),
            ("/movie.mov", false),
            ("/iso.iso", false)
        ]
    );
    // "a" ticks every rebuildable row; a large file is ticked by its number.
    picker.set_all(true);
    assert_eq!(picker.ticked_count(), 1);
    picker.toggle(3).unwrap();
    let ticked: Vec<PathBuf> = picker.ticked().into_iter().map(|c| c.path).collect();
    assert_eq!(
        ticked,
        vec![PathBuf::from("/old/target"), PathBuf::from("/iso.iso")]
    );
}

#[test]
fn scan_lists_large_files_and_unopened_downloads_from_the_config_thresholds() {
    let (_dir, home) = temp_home();
    write_config(
        &home,
        "large_file_min = 200000\nstale_download_min = \"100 kB\"\nstale_download_days = 10\n",
    );
    write_file(&home.join("videos/big.mov"), 300_000);
    write_file(&home.join("Downloads/old.dmg"), 150_000);
    age_file(&home.join("Downloads/old.dmg"), 20);
    write_file(&home.join("Downloads/new.dmg"), 150_000);

    let out = run(&home, &["scan", "--json"], &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut found: Vec<(String, String)> = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["clutter_kind"].as_str().unwrap().to_owned(),
                c["path"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    found.sort();
    assert_eq!(
        found,
        vec![
            (
                "large_file".to_owned(),
                home.join("Downloads/old.dmg").display().to_string()
            ),
            (
                "large_file".to_owned(),
                home.join("videos/big.mov").display().to_string()
            ),
        ]
    );
}

#[test]
fn default_thresholds_skip_ordinary_files() {
    let (_dir, home) = temp_home();
    write_file(&home.join("videos/clip.mov"), 300_000);
    write_file(&home.join("Downloads/old.dmg"), 150_000);
    age_file(&home.join("Downloads/old.dmg"), 120);
    let out = run(&home, &["scan", "--json"], &[]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["candidates"], serde_json::json!([]));
    assert_eq!(json["skipped"], serde_json::json!([]));
}

#[test]
fn clean_dry_run_says_large_files_are_left_for_the_picker() {
    let (_dir, home) = temp_home();
    write_config(&home, "large_file_min = 200000\n");
    write_file(&home.join("a.mov"), 300_000);
    write_file(&home.join("b.mov"), 300_000);
    let out = run(&home, &["clean"], &[]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Dry run: would trash 0 candidates"), "{text}");
    assert!(
        text.contains("Left out 2 large files: they can't be rebuilt"),
        "{text}"
    );
}

#[test]
fn a_large_file_inside_a_tool_cache_is_not_listed_twice() {
    let (_dir, home) = temp_home();
    write_config(
        &home,
        "large_file_min = 200000\ntool_caches = [{ path = \"~/.made-up-cache\", owner = \"made-up-owner-xq\" }]\n",
    );
    write_file(&home.join(".made-up-cache/blob.bin"), 300_000);
    let out = run(&home, &["scan", "--json"], &[]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let kinds: Vec<&str> = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["clutter_kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["tool_cache"], "{json}");
}

#[test]
fn an_excluded_file_is_not_a_candidate() {
    let (_dir, home) = temp_home();
    write_file(&home.join("keep/vm.img"), 300_000);
    write_file(&home.join("other.img"), 300_000);
    let mut excludes = Excludes::builtin(&home);
    excludes.add(home.join("keep/vm.img"));
    let report = scan_all(std::slice::from_ref(&home), &excludes, Some(200_000));
    assert_eq!(large_files(&report), vec![home.join("other.img")]);
}

/// A Trash that records what it was asked to trash and moves nothing.
#[derive(Default)]
struct RecordingTrash(RefCell<Vec<PathBuf>>);

impl Trasher for RecordingTrash {
    fn trash(&self, path: &Path) -> Result<Option<PathBuf>, TrashError> {
        self.0.borrow_mut().push(path.to_path_buf());
        Ok(None)
    }
}

struct NoOwnerRunning;

impl OwnerCheck for NoOwnerRunning {
    fn any_running(&self, _: &[String]) -> bool {
        false
    }
}

/// `clean --trash` trashes the plan's `to_trash` (see `run_clean` in
/// `main.rs`); a large file never reaches the Trash that way.
#[test]
fn trash_without_the_picker_never_trashes_a_large_file() {
    let (_dir, home) = temp_home();
    write_file(&home.join("big.mov"), 300_000);
    write_file(&home.join("Downloads/old.dmg"), 150_000);
    age_file(&home.join("Downloads/old.dmg"), 120);
    write_file(&home.join("old/Cargo.toml"), 10);
    write_file(&home.join("old/target/a"), 5_000);
    age_files(&home.join("old"), 40);
    let excludes = Excludes::builtin(&home);
    let mut report = scan_all(std::slice::from_ref(&home), &excludes, Some(200_000));
    report.merge(find_unopened_downloads(
        &home.join("Downloads"),
        &excludes,
        100_000,
        days_ago(90),
    ));
    assert_eq!(large_files(&report).len(), 2);
    let trash = RecordingTrash::default();
    let history = History::new(home.join("state/history.jsonl"));

    let outcome = trash_candidates(
        plan(report, &excludes, days_ago(30)).to_trash,
        &trash,
        &history,
        &NoOwnerRunning,
        &AtomicBool::new(false),
    );

    assert_eq!(*trash.0.borrow(), vec![home.join("old/target")]);
    assert_eq!(outcome.trashed.len(), 1);
}
