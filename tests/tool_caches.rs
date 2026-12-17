//! Tool caches: finding them at known locations, in-use owners, pre-ticking,
//! and never trashing one in use. Every test works inside a temp dir; none
//! uses the real Trash or a real tool cache.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use disk_cleanup::{
    CacheLocation, ClutterKind, Excludes, History, Os, OwnerCheck, ScanReport, TrashError, Trasher,
    find_tool_caches, known_tool_caches, plan, render_dry_run, render_outcome, trash_candidates,
};
use tempfile::TempDir;

mod common;
use common::{run, write_file};

/// Owners named in the list are running; no others.
struct Running(Vec<&'static str>);

impl OwnerCheck for Running {
    fn any_running(&self, names: &[String]) -> bool {
        names.iter().any(|n| self.0.contains(&n.as_str()))
    }
}

/// A Trash that records what it was asked to trash and moves nothing.
#[derive(Default)]
struct RecordingTrash {
    asked: RefCell<Vec<PathBuf>>,
}

impl Trasher for RecordingTrash {
    fn trash(&self, path: &Path) -> Result<Option<PathBuf>, TrashError> {
        self.asked.borrow_mut().push(path.to_path_buf());
        Ok(None)
    }
}

/// A canonical temp home holding the Cargo registry (5 kB) and the npm cache
/// (3 kB) at their default Linux locations. Nothing else exists.
fn home_with_caches() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    write_file(&home.join(".cargo/registry/cache/a.crate"), 5_000);
    write_file(&home.join(".npm/_cacache/content/b"), 3_000);
    (dir, home)
}

fn known(home: &Path) -> Vec<CacheLocation> {
    known_tool_caches(home, Os::Linux, &|_| None)
}

fn find(home: &Path, running: Vec<&'static str>) -> ScanReport {
    find_tool_caches(&known(home), &[], &Running(running))
}

fn kinds_paths_in_use(report: &ScanReport) -> Vec<(ClutterKind, PathBuf, bool)> {
    report
        .candidates
        .iter()
        .map(|c| (c.clutter_kind, c.path.clone(), c.in_use))
        .collect()
}

#[test]
fn existing_known_locations_are_found_and_missing_ones_skipped() {
    let (_dir, home) = home_with_caches();
    let report = find(&home, vec![]);
    assert_eq!(
        kinds_paths_in_use(&report),
        vec![
            (ClutterKind::ToolCache, home.join(".cargo/registry"), false),
            (ClutterKind::ToolCache, home.join(".npm/_cacache"), false),
        ]
    );
    assert!(report.candidates[0].reclaimable_size >= 5_000);
    assert_eq!(report.candidates[0].owners, vec!["cargo"]);
    assert_eq!(report.unreadable, 0);
}

#[test]
fn a_cache_whose_owner_runs_is_in_use() {
    let (_dir, home) = home_with_caches();
    let report = find(&home, vec!["cargo"]);
    assert_eq!(
        kinds_paths_in_use(&report),
        vec![
            (ClutterKind::ToolCache, home.join(".cargo/registry"), true),
            (ClutterKind::ToolCache, home.join(".npm/_cacache"), false),
        ]
    );
}

#[test]
fn symlinks_excludes_and_overlaps_are_skipped() {
    let (_dir, home) = home_with_caches();
    write_file(&home.join("real-git/x"), 10);
    std::os::unix::fs::symlink(home.join("real-git"), home.join(".cargo/git")).unwrap();
    let mut caches = known(&home);
    caches.push(CacheLocation::new(
        home.join(".cargo/registry/cache"),
        &["x"],
    ));
    caches.push(CacheLocation::new(home.join("extra"), &["x"]));
    write_file(&home.join("extra/y"), 10);
    let report = find_tool_caches(&caches, &[home.join(".npm")], &Running(vec![]));
    let paths: Vec<PathBuf> = report.candidates.into_iter().map(|c| c.path).collect();
    assert_eq!(
        paths,
        vec![home.join(".cargo/registry"), home.join("extra")]
    );
}

#[test]
fn free_tool_caches_are_pre_ticked_and_in_use_ones_left_out() {
    let (_dir, home) = home_with_caches();
    let plan = plan(
        find(&home, vec!["npm"]),
        &Excludes::builtin(&home),
        SystemTime::now(),
    );
    let ticked: Vec<&Path> = plan.to_trash.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(ticked, vec![home.join(".cargo/registry")]);
    let left: Vec<&Path> = plan.left_out.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(left, vec![home.join(".npm/_cacache")]);
    let text = render_dry_run(&plan, 30);
    assert!(
        text.contains("Left out 1 tool cache in use: its owner is running."),
        "{text}"
    );
    assert!(!text.contains("build artifact"), "{text}");
}

#[test]
fn in_use_candidates_are_never_trashed() {
    let (_dir, home) = home_with_caches();
    // npm was running at scan time; cargo starts before the trash step.
    let mut candidates = find(&home, vec!["npm"]).candidates;
    assert!(candidates.iter().any(|c| c.in_use));
    let trash = RecordingTrash::default();
    let history = History::new(home.join("state/history.jsonl"));

    let outcome = trash_candidates(
        std::mem::take(&mut candidates),
        &trash,
        &history,
        &Running(vec!["cargo"]),
        &AtomicBool::new(false),
    );

    assert!(trash.asked.borrow().is_empty(), "nothing reached the Trash");
    assert_eq!(outcome.in_use.len(), 2);
    assert!(!history.file().exists());
    let text = render_outcome(&outcome);
    assert!(
        text.contains(&format!(
            "Can't trash (in use, its owner is running): {}",
            home.join(".cargo/registry").display()
        )),
        "{text}"
    );
    assert!(text.contains("Nothing was trashed."), "{text}");
}

#[test]
fn free_tool_caches_are_trashed_and_recorded() {
    let (_dir, home) = home_with_caches();
    let candidates = find(&home, vec![]).candidates;
    let trash = RecordingTrash::default();
    let history = History::new(home.join("state/history.jsonl"));
    let outcome = trash_candidates(
        candidates,
        &trash,
        &history,
        &Running(vec![]),
        &AtomicBool::new(false),
    );
    assert_eq!(outcome.trashed.len(), 2);
    let text = fs::read_to_string(history.file()).unwrap();
    assert!(text.contains("\"clutter_kind\":\"tool_cache\""), "{text}");
}

/// The name this test binary runs under: a process that is surely running
/// while the CLI is.
fn this_process() -> String {
    std::env::current_exe()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// A home with only config-added tool caches, so real running tools (the
/// `cargo` running these tests, say) can't change the outcome:
/// `~/gradle-caches` is owned by this test binary, so it is in use, and
/// `~/free-cache` by a process that never runs.
fn home_with_in_use_config_cache() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    write_file(&home.join("gradle-caches/z"), 2_000);
    write_file(&home.join("free-cache/z"), 3_000);
    write_file(&home.join(".config/disk-cleanup/config.toml"), 0);
    fs::write(
        home.join(".config/disk-cleanup/config.toml"),
        format!(
            "tool_caches = [\n  {{ path = \"~/gradle-caches\", owner = \"{}\" }},\n  \
             {{ path = \"~/free-cache\", owner = \"no-such-owner-dc\" }},\n]\n",
            this_process()
        ),
    )
    .unwrap();
    (dir, home)
}

#[test]
fn scan_lists_tool_caches_and_marks_in_use() {
    let (_dir, home) = home_with_in_use_config_cache();
    let out = run(&home, &["scan"], &[]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let free = home.join("free-cache").display().to_string();
    let gradle = home.join("gradle-caches").display().to_string();
    let line = |p: &str| {
        text.lines()
            .find(|l| l.contains(p))
            .unwrap_or_else(|| panic!("{p} missing: {text}"))
            .to_owned()
    };
    assert!(line(&free).starts_with("tool cache"), "{text}");
    assert!(!line(&free).ends_with("(in use)"), "{text}");
    assert!(line(&gradle).ends_with("  (in use)"), "{text}");
}

#[test]
fn scan_json_has_in_use_and_owners() {
    let (_dir, home) = home_with_in_use_config_cache();
    let out = run(&home, &["scan", "--json"], &[]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let entry = |p: &Path| {
        json["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["path"] == p.display().to_string())
            .unwrap_or_else(|| panic!("{} missing: {json}", p.display()))
            .clone()
    };
    let gradle = entry(&home.join("gradle-caches"));
    assert_eq!(gradle["clutter_kind"], "tool_cache");
    assert_eq!(gradle["in_use"], true);
    assert_eq!(gradle["owners"], serde_json::json!([this_process()]));
    assert_eq!(entry(&home.join("free-cache"))["in_use"], false);
}

#[test]
fn clean_dry_run_leaves_out_in_use_tool_caches() {
    let (_dir, home) = home_with_in_use_config_cache();
    let out = run(&home, &["clean"], &[]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Dry run: would trash 1 candidate,"), "{text}");
    assert!(text.contains("free-cache"), "{text}");
    assert!(!text.contains("gradle-caches"), "{text}");
    assert!(
        text.contains("Left out 1 tool cache in use: its owner is running."),
        "{text}"
    );
}

#[test]
fn tool_cache_env_vars_move_caches_in_the_cli() {
    let (_dir, home) = home_with_caches();
    let cargo_home = home.join("elsewhere");
    write_file(&cargo_home.join("git/db/x"), 1_000);
    let out = run(&home, &["scan"], &[("CARGO_HOME", cargo_home.as_path())]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains(&cargo_home.join("git").display().to_string()),
        "{text}"
    );
    assert!(!text.contains(".cargo/registry"), "{text}");
}

#[test]
fn build_artifacts_inside_a_tool_cache_are_not_listed_twice() {
    let (_dir, home) = home_with_in_use_config_cache();
    write_file(&home.join("free-cache/crate/Cargo.toml"), 10);
    write_file(&home.join("free-cache/crate/target/x"), 1_000);
    let out = run(&home, &["scan"], &[]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("free-cache"), "{text}");
    assert!(!text.contains("crate/target"), "{text}");
    assert!(!text.contains("build artifact"), "{text}");
}

#[test]
fn npmrc_cache_moves_the_npm_cache_in_the_cli() {
    let (_dir, home) = home_with_caches();
    write_file(&home.join("moved-npm/_cacache/content/c"), 2_000);
    fs::write(home.join(".npmrc"), "cache=~/moved-npm\n").unwrap();
    let out = run(&home, &["scan"], &[]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains(&home.join("moved-npm/_cacache").display().to_string()),
        "{text}"
    );
    assert!(!text.contains(".npm/_cacache"), "{text}");
}
