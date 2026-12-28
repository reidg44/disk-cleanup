//! Tests of `clean`: which candidates it picks, trashing through a fake Trash,
//! history, and the CLI dry run. Every test works inside a temp dir; none uses
//! the real Trash.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use disk_cleanup::tui::{Outcome, Screen};
use disk_cleanup::{
    Candidate, ClutterKind, Excludes, History, Key, OwnerCheck, Picker, TrashError, Trasher, Which,
    plan, render_outcome, restore, scan, trash_candidates,
};
use tempfile::TempDir;

mod common;
use common::{age_files, run, write_file};

/// A Trash that moves paths into its own folder, and can be told to refuse
/// some of them.
struct FakeTrash {
    dir: PathBuf,
    other_disk: Vec<PathBuf>,
    broken: Vec<PathBuf>,
    asked: RefCell<Vec<PathBuf>>,
}

impl FakeTrash {
    fn new(dir: PathBuf) -> Self {
        fs::create_dir_all(&dir).unwrap();
        Self {
            dir,
            other_disk: Vec::new(),
            broken: Vec::new(),
            asked: RefCell::new(Vec::new()),
        }
    }
}

impl Trasher for FakeTrash {
    fn trash(&self, path: &Path) -> Result<Option<PathBuf>, TrashError> {
        self.asked.borrow_mut().push(path.to_path_buf());
        if self.other_disk.iter().any(|p| p == path) {
            return Err(TrashError::OtherDisk);
        }
        if self.broken.iter().any(|p| p == path) {
            return Err(TrashError::Failed("permission denied".into()));
        }
        let n = fs::read_dir(&self.dir).unwrap().count();
        let landed = self.dir.join(n.to_string());
        fs::rename(path, &landed).map_err(|e| TrashError::Failed(e.to_string()))?;
        Ok(Some(landed))
    }
}

/// No owner is ever running.
struct NoOwnerRunning;

impl OwnerCheck for NoOwnerRunning {
    fn any_running(&self, _: &[String]) -> bool {
        false
    }
}

/// A canonical temp home holding a dormant project (`old`, 40 days) and an
/// active one (`new`, 2 days), each with a build artifact.
fn sample_home() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    write_file(&home.join("old/Cargo.toml"), 10);
    write_file(&home.join("old/target/a"), 5_000);
    age_files(&home.join("old"), 40);
    write_file(&home.join("new/package.json"), 10);
    write_file(&home.join("new/node_modules/b"), 7_000);
    age_files(&home.join("new"), 2);
    (dir, home)
}

fn excludes(home: &Path) -> Excludes {
    Excludes::builtin(home)
}

fn thirty_days_ago() -> SystemTime {
    SystemTime::now() - Duration::from_hours(24 * 30)
}

/// A stop flag no Ctrl-C ever raises.
fn never() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn only_build_artifacts_of_dormant_projects_are_picked() {
    let (_dir, home) = sample_home();
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    let picked: Vec<&Path> = plan.to_trash.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(picked, vec![home.join("old/target")]);
    let left: Vec<&Path> = plan.left_out.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(left, vec![home.join("new/node_modules")]);
}

#[test]
fn new_build_artifacts_are_pre_ticked_only_in_dormant_projects() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    write_file(&home.join("infra/main.tf"), 10);
    write_file(&home.join("infra/.terraform/p"), 5_000);
    age_files(&home.join("infra"), 40);
    write_file(&home.join("site/package.json"), 10);
    write_file(&home.join("site/.nuxt/x"), 7_000);
    age_files(&home.join("site"), 2);
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    let picked: Vec<&Path> = plan.to_trash.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(picked, vec![home.join("infra/.terraform")]);
    let left: Vec<&Path> = plan.left_out.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(left, vec![home.join("site/.nuxt")]);
}

#[test]
fn trashing_moves_candidates_and_records_history() {
    let (_dir, home) = sample_home();
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    let trash = FakeTrash::new(home.join("fake-trash"));
    let history = History::new(home.join("state/history.jsonl"));

    let outcome = trash_candidates(plan.to_trash, &trash, &history, &NoOwnerRunning, &never());

    assert_eq!(outcome.trashed.len(), 1);
    assert!(!home.join("old/target").exists());
    assert!(trash.dir.join("0/a").exists(), "moved, not deleted");
    assert!(home.join("new/node_modules/b").exists());
    let text = fs::read_to_string(history.file()).unwrap();
    let line: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(line["path"], home.join("old/target").display().to_string());
    assert_eq!(line["clutter_kind"], "build_artifact");
    assert!(line["reclaimable_size"].as_u64().unwrap() >= 5_000);
    assert!(line["time"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        line["trashed_to"],
        trash.dir.join("0").display().to_string()
    );
}

#[test]
fn a_candidate_gone_since_the_scan_is_already_gone_not_an_error() {
    let (_dir, home) = sample_home();
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    let mut picked = plan.to_trash;
    picked.extend(plan.left_out);
    // Something else (a worktree cleanup, say) removes one after the scan.
    fs::remove_dir_all(home.join("new/node_modules")).unwrap();
    let trash = FakeTrash::new(home.join("fake-trash"));
    let history = History::new(home.join("state/history.jsonl"));

    let outcome = trash_candidates(picked, &trash, &history, &NoOwnerRunning, &never());

    let gone: Vec<&Path> = outcome.gone.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(gone, [home.join("new/node_modules")]);
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert!(!outcome.had_errors(), "a gone candidate isn't an error");
    assert!(
        !trash
            .asked
            .borrow()
            .contains(&home.join("new/node_modules")),
        "the Trash isn't asked for it"
    );
    assert_eq!(outcome.trashed.len(), 1, "the rest still go");
    let history_lines = fs::read_to_string(history.file()).unwrap();
    assert!(
        !history_lines.contains("new/node_modules"),
        "{history_lines}"
    );
    let text = render_outcome(&outcome);
    assert!(
        text.contains(&format!(
            "Already gone: {}",
            home.join("new/node_modules").display()
        )),
        "{text}"
    );
    assert!(text.contains("Trashed 1 candidate,"), "{text}");
}

/// The folder trashed items sit in under `home`, as `restore` looks for it.
fn trash_items(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join(".Trash")
    } else {
        home.join(".local/share/Trash/files")
    }
}

/// Writes `lines` as the history under `home`.
fn write_history(home: &Path, lines: &[String]) {
    let file = home.join(".local/state/disk-cleanup/history.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, lines.join("\n") + "\n").unwrap();
}

fn history_line(path: &Path, time: &str, trashed_to: &Path) -> String {
    serde_json::json!({
        "path": path, "clutter_kind": "build_artifact", "reclaimable_size": 4096,
        "time": time, "trashed_to": trashed_to,
    })
    .to_string()
}

#[test]
fn restore_puts_back_the_last_run_and_never_overwrites() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let trash = trash_items(&home);
    write_file(&trash.join("target/a"), 10);
    write_file(&trash.join("target 18-15-08-123/b"), 10);
    write_file(&trash.join("node_modules/c"), 10);
    write_file(&home.join("busy/node_modules/mine"), 10);
    write_history(
        &home,
        &[
            history_line(&home.join("old/target"), "t1", &trash.join("target")),
            history_line(
                &home.join("p/target"),
                "t2",
                &trash.join("target 18-15-08-123"),
            ),
            history_line(
                &home.join("busy/node_modules"),
                "t2",
                &trash.join("node_modules"),
            ),
        ],
    );

    let dry = run(&home, &["restore", "--dry-run"], &[]);
    assert!(dry.status.success());
    let text = String::from_utf8_lossy(&dry.stdout);
    assert!(text.contains("Would restore 1 candidate"), "{text}");
    assert!(!home.join("p/target").exists(), "a dry run moves nothing");

    let out = run(&home, &["restore"], &[]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(home.join("p/target/b").is_file(), "{text}");
    assert!(!home.join("old/target").exists(), "not from the last run");
    assert!(text.contains("something is at"), "{text}");
    assert!(home.join("busy/node_modules/mine").is_file());
    assert!(trash.join("node_modules/c").is_file(), "left in the Trash");

    let all = run(&home, &["restore", "--all"], &[]);
    assert!(all.status.success());
    assert!(home.join("old/target/a").is_file());
}

#[test]
fn restore_of_a_named_path() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let trash = trash_items(&home);
    write_file(&trash.join("target/a"), 10);
    write_file(&trash.join("target.2/b"), 10);
    write_history(
        &home,
        &[
            history_line(&home.join("a/target"), "t1", &trash.join("target")),
            history_line(&home.join("b/target"), "t1", &trash.join("target.2")),
        ],
    );
    let out = run(
        &home,
        &["restore", &home.join("a/target").display().to_string()],
        &[],
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(home.join("a/target/a").is_file());
    assert!(!home.join("b/target").exists());
}

#[test]
fn a_failure_or_other_disk_skips_that_candidate_only() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    for name in ["a", "b", "c"] {
        write_file(&home.join(name).join("Cargo.toml"), 10);
        write_file(&home.join(name).join("target/x"), 10);
    }
    age_files(&home, 40);
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    assert_eq!(plan.to_trash.len(), 3);
    let mut trash = FakeTrash::new(dir.path().join("fake-trash"));
    trash.other_disk.push(home.join("a/target"));
    trash.broken.push(home.join("b/target"));
    let history = History::new(home.join("state/history.jsonl"));

    let outcome = trash_candidates(plan.to_trash, &trash, &history, &NoOwnerRunning, &never());

    assert_eq!(trash.asked.borrow().len(), 3, "every candidate was tried");
    assert_eq!(outcome.trashed.len(), 1);
    assert!(!home.join("c/target").exists());
    assert!(home.join("a/target").exists() && home.join("b/target").exists());
    assert!(outcome.had_errors());
    let text = render_outcome(&outcome);
    assert!(
        text.contains(&format!(
            "Can't trash (other disk): {}",
            home.join("a/target").display()
        )),
        "{text}"
    );
    assert!(text.contains("permission denied"), "{text}");
    assert_eq!(
        fs::read_to_string(history.file()).unwrap().lines().count(),
        1
    );
}

/// A [`FakeTrash`] that raises the stop flag, as Ctrl-C would, while it
/// trashes its first candidate.
struct CtrlCDuringFirst<'a> {
    inner: FakeTrash,
    stop: &'a AtomicBool,
}

impl Trasher for CtrlCDuringFirst<'_> {
    fn trash(&self, path: &Path) -> Result<Option<PathBuf>, TrashError> {
        // Twice: a second Ctrl-C while stopping changes nothing.
        self.stop.store(true, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
        self.inner.trash(path)
    }
}

#[test]
fn ctrl_c_finishes_the_current_candidate_then_stops() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    for name in ["a", "b", "c"] {
        write_file(&home.join(name).join("Cargo.toml"), 10);
        write_file(&home.join(name).join("target/x"), 10);
    }
    age_files(&home, 40);
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    assert_eq!(plan.to_trash.len(), 3);
    let first = plan.to_trash[0].path.clone();
    let stop = AtomicBool::new(false);
    let trash = CtrlCDuringFirst {
        inner: FakeTrash::new(dir.path().join("fake-trash")),
        stop: &stop,
    };
    let history = History::new(home.join("state/history.jsonl"));

    let outcome = trash_candidates(plan.to_trash, &trash, &history, &NoOwnerRunning, &stop);

    assert_eq!(*trash.inner.asked.borrow(), vec![first.clone()]);
    let trashed: Vec<&Path> = outcome.trashed.iter().map(|c| c.path.as_path()).collect();
    assert_eq!(trashed, vec![first.as_path()]);
    assert_eq!(outcome.not_reached.len(), 2);
    assert!(outcome.stopped);
    for c in &outcome.not_reached {
        assert!(
            c.path.join("x").is_file(),
            "untouched: {}",
            c.path.display()
        );
    }
    assert!(!first.exists(), "the first candidate moved whole");
    assert!(trash.inner.dir.join("0/x").is_file());

    // History holds the trashed candidate only, and restore puts it back.
    let entries = history.entries().unwrap();
    let paths: Vec<&Path> = entries.iter().map(|e| e.path.as_path()).collect();
    assert_eq!(paths, vec![first.as_path()]);
    let restored = restore(&entries, &Which::LastRun, &trash.inner.dir, false);
    assert_eq!(restored.restored.len(), 1);
    assert!(first.join("x").is_file());

    let text = render_outcome(&outcome);
    for c in &outcome.not_reached {
        assert!(
            text.contains(&format!(
                "Not trashed (stopped by Ctrl-C): {}",
                c.path.display()
            )),
            "{text}"
        );
    }
    assert!(
        text.contains("Stopped by Ctrl-C: 2 candidates not reached."),
        "{text}"
    );
    assert!(text.contains("Trashed 1 candidate"), "{text}");
}

/// No owner is running, but some process has a file open under `0`.
struct FileOpenUnder(PathBuf);

impl OwnerCheck for FileOpenUnder {
    fn any_running(&self, _: &[String]) -> bool {
        false
    }

    fn files_open_under(&self, path: &Path) -> bool {
        self.0.starts_with(path)
    }
}

#[test]
fn a_cache_with_a_file_open_in_it_is_not_trashed() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let cache = home.join("Library/Caches/GeoServices");
    write_file(&cache.join("db.sqlite"), 1_000);
    let candidate = Candidate {
        clutter_kind: ClutterKind::AppCache,
        path: cache.clone(),
        reclaimable_size: 1_000,
        owners: vec!["GeoServices".into()],
        in_use: false,
        never_pre_ticked: None,
    };
    let trash = FakeTrash::new(home.join("fake-trash"));
    let history = History::new(home.join("state/history.jsonl"));
    let outcome = trash_candidates(
        vec![candidate],
        &trash,
        &history,
        &FileOpenUnder(cache.join("db.sqlite")),
        &never(),
    );
    assert_eq!(outcome.in_use.len(), 1);
    assert_eq!(outcome.trashed.len(), 0);
    assert_eq!(trash.asked.borrow().len(), 0);
    assert!(cache.join("db.sqlite").exists());
}

#[test]
fn summary_ends_with_empty_the_trash() {
    let (_dir, home) = sample_home();
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    let trash = FakeTrash::new(home.join("fake-trash"));
    let history = History::new(home.join("state/history.jsonl"));
    let text = render_outcome(&trash_candidates(
        plan.to_trash,
        &trash,
        &history,
        &NoOwnerRunning,
        &never(),
    ));
    let last = text.lines().last().unwrap();
    // "Trashed 1 candidate, <size> reclaimable. Empty the Trash to free <size>."
    let size = last
        .strip_prefix("Trashed 1 candidate, ")
        .and_then(|rest| rest.split(" reclaimable.").next())
        .unwrap_or_else(|| panic!("{text}"));
    assert!(size.ends_with(" kB"), "{text}");
    assert!(
        last.ends_with(&format!("Empty the Trash to free {size}.")),
        "{text}"
    );
}

#[test]
fn picker_yes_trashes_the_ticked_candidates_like_trash_does() {
    let (_dir, home) = sample_home();
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    // Under the group header, row 1 is the active project's node_modules
    // (7 kB, unticked), row 2 the dormant project's target (5 kB, ticked).
    // Tick row 1 too, open the confirm dialog, and answer y.
    let mut screen = Screen::new(Picker::new(plan));
    for key in [Key::Down, Key::Space, Key::Enter] {
        assert_eq!(screen.handle(key, false), Outcome::Continue);
    }
    let Outcome::Chosen(picked) = screen.handle(Key::Char('y'), false) else {
        panic!("y confirms");
    };
    let trash = FakeTrash::new(home.join("fake-trash"));
    let history = History::new(home.join("state/history.jsonl"));

    assert_eq!(picked.docker_prune, None);
    let text = render_outcome(&trash_candidates(
        picked.candidates,
        &trash,
        &history,
        &NoOwnerRunning,
        &never(),
    ));

    assert!(!home.join("old/target").exists());
    assert!(!home.join("new/node_modules").exists());
    assert_eq!(
        fs::read_to_string(history.file()).unwrap().lines().count(),
        2
    );
    assert!(text.contains("Trashed 2 candidates"), "{text}");
    assert!(text.contains("Empty the Trash to free"), "{text}");
}

#[test]
fn picker_no_trashes_nothing() {
    let (_dir, home) = sample_home();
    let plan = plan(
        scan(&home, &excludes(&home)),
        &excludes(&home),
        thirty_days_ago(),
    );
    let mut screen = Screen::new(Picker::new(plan));
    // n goes back to the picker with the ticks kept; q then quits.
    for key in [Key::Enter, Key::Char('n')] {
        assert_eq!(screen.handle(key, false), Outcome::Continue);
    }
    assert!(!screen.is_confirming());
    assert_eq!(screen.picker().ticked_count(), 1);
    assert_eq!(screen.handle(Key::Char('q'), false), Outcome::Quit);
    assert!(home.join("old/target/a").exists());
}

#[test]
fn clean_without_trash_is_a_dry_run() {
    let (_dir, home) = sample_home();
    let out = run(&home, &["clean"], &[]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    // Paths under the home folder show as `~/…`.
    assert!(text.contains("  ~/old/target\n"), "{text}");
    assert!(!text.contains("node_modules"), "{text}");
    assert!(text.contains("Dry run: would trash 1 candidate"), "{text}");
    assert!(text.contains("Nothing was changed"), "{text}");
    assert!(
        text.contains("Left out 1 build artifact in projects changed in the last 30 days"),
        "{text}"
    );
    assert!(home.join("old/target/a").exists());
    assert!(
        !home
            .join(".local/state/disk-cleanup/history.jsonl")
            .exists(),
        "no history on a dry run"
    );
}

#[test]
fn dormant_days_in_the_config_changes_the_cutoff() {
    let (_dir, home) = sample_home();
    write_file(&home.join(".config/disk-cleanup/config.toml"), 0);
    fs::write(
        home.join(".config/disk-cleanup/config.toml"),
        "dormant_days = 1\n",
    )
    .unwrap();
    let out = run(&home, &["clean"], &[]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Dry run: would trash 2 candidates"), "{text}");
}

#[test]
fn there_is_no_permanent_delete_flag() {
    let (_dir, home) = sample_home();
    let help = String::from_utf8(run(&home, &["clean", "--help"], &[]).stdout).unwrap();
    for flag in ["--delete", "--force", "--permanent", "--rm"] {
        assert!(!help.contains(flag), "{help}");
    }
    assert!(!run(&home, &["clean", "--delete"], &[]).status.success());
}

/// ADR 0002: the tool never deletes permanently. Guard the source so no
/// `remove_*` call sneaks in. The one exception removes the tool's own
/// `.trashinfo` file after a failed move, marked `// trashinfo cleanup`.
#[test]
fn no_source_file_deletes_permanently() {
    for_each_source_line(|path, n, line| {
        let banned = ["remove_file", "remove_dir", "unlink"]
            .iter()
            .any(|b| line.contains(b));
        assert!(
            !banned || line.ends_with("// trashinfo cleanup"),
            "{}:{n}: only moving to the Trash is allowed (ADR 0002)",
            path.display(),
        );
    });
}

/// ADR 0003: every macOS run trashes with `NSFileManager`. Asking Finder
/// plays the Trash sound once per candidate and needs Automation access.
#[test]
fn no_source_file_asks_finder_to_trash() {
    for_each_source_line(|path, n, line| {
        let banned = ["osascript", "tell application \\\"Finder\\\""]
            .iter()
            .any(|b| line.contains(b));
        assert!(
            !banned,
            "{}:{n}: trash with NSFileManager, not Finder (ADR 0003)",
            path.display(),
        );
    });
}

/// Calls `check` with each line of every file under `src/`, numbered from 1.
fn for_each_source_line(mut check: impl FnMut(&Path, usize, &str)) {
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            for (n, line) in text.lines().enumerate() {
                check(&path, n + 1, line);
            }
        }
    }
}
