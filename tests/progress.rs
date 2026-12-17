//! Progress while scanning: the scan reports its phases and every folder it
//! reads to the sink set with `with_progress`, and the CLI prints no progress
//! when stderr isn't a terminal. Every test works inside a temp dir.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use disk_cleanup::{
    CacheLocation, ClutterKind, Excludes, OwnerCheck, Phase, Progress, find_app_caches,
    find_tool_caches, find_unopened_downloads, scan_all, with_progress,
};
use tempfile::TempDir;

mod common;
use common::{run, write_config, write_file};

/// What the scan reported, in order.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Phase(Phase),
    Folder(PathBuf),
}

/// Records every report, shared so the test can read it after.
struct Recorder(Rc<RefCell<Vec<Seen>>>);

impl Progress for Recorder {
    fn phase(&mut self, phase: &Phase) {
        self.0.borrow_mut().push(Seen::Phase(phase.clone()));
    }
    fn folder(&mut self, dir: &Path) {
        self.0.borrow_mut().push(Seen::Folder(dir.to_path_buf()));
    }
}

/// No owner is ever running.
struct NoOwnerRunning;

impl OwnerCheck for NoOwnerRunning {
    fn any_running(&self, _: &[String]) -> bool {
        false
    }
}

#[test]
fn a_scan_reports_every_phase_in_order_and_every_folder_it_reads() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let root = home.join("root");
    write_file(&root.join("p/Cargo.toml"), 10);
    write_file(&root.join("p/target/x"), 10);
    write_file(&root.join("p/target/deep/y"), 10);
    write_file(&root.join("docs/f"), 10);
    let downloads = home.join("Downloads");
    write_file(&downloads.join("d"), 10);
    write_file(&home.join("tc/sub/z"), 10);
    write_file(&home.join("ac/w"), 10);
    let excludes = Excludes::builtin(&home);

    let seen = Rc::new(RefCell::new(Vec::new()));
    with_progress(Box::new(Recorder(Rc::clone(&seen))), || {
        let _ = scan_all(std::slice::from_ref(&root), &excludes, Some(1_000_000));
        let _ = find_unopened_downloads(&downloads, &excludes, 1_000_000, SystemTime::now());
        let tool = [CacheLocation::new(home.join("tc"), &["made-up-tool"])];
        let _ = find_tool_caches(&tool, &[], &NoOwnerRunning);
        let app = [CacheLocation::new(home.join("ac"), &["made-up-app"])];
        let _ = find_app_caches(&app, &[], &[], &NoOwnerRunning);
    });
    let seen = seen.borrow();

    let phases: Vec<&Phase> = seen
        .iter()
        .filter_map(|s| match s {
            Seen::Phase(p) => Some(p),
            Seen::Folder(_) => None,
        })
        .collect();
    assert_eq!(
        phases,
        vec![
            &Phase::Scanning(root.clone()),
            &Phase::Downloads(downloads.clone()),
            &Phase::Measuring(ClutterKind::ToolCache),
            &Phase::Measuring(ClutterKind::AppCache),
        ]
    );
    let mut folders: Vec<&Path> = seen
        .iter()
        .filter_map(|s| match s {
            Seen::Folder(f) => Some(f.as_path()),
            Seen::Phase(_) => None,
        })
        .collect();
    folders.sort();
    let mut walked = vec![
        root.clone(),
        root.join("p"),
        root.join("p/target"),
        root.join("p/target/deep"),
        root.join("docs"),
        downloads.clone(),
        home.join("tc"),
        home.join("tc/sub"),
        home.join("ac"),
    ];
    walked.sort();
    assert_eq!(
        folders,
        walked.iter().map(PathBuf::as_path).collect::<Vec<_>>()
    );
    // Each folder is reported under its own phase.
    let first_tc = seen
        .iter()
        .position(|s| *s == Seen::Folder(home.join("tc")))
        .unwrap();
    let tool_phase = seen
        .iter()
        .position(|s| *s == Seen::Phase(Phase::Measuring(ClutterKind::ToolCache)))
        .unwrap();
    assert!(tool_phase < first_tc);
}

#[test]
fn piped_runs_print_no_progress() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    write_file(&home.join("code/p/Cargo.toml"), 10);
    write_file(&home.join("code/p/target/x"), 10_000);
    write_config(&home, "roots = [\"~/code\"]\n");
    for args in [
        &["scan"][..],
        &["scan", "--json"][..],
        &["clean", "--no-picker"][..],
    ] {
        let out = run(&home, args, &[]);
        assert!(out.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        for mark in ["Scanning", "Measuring", "folders ·", "\r", "\x1b["] {
            assert!(!stderr.contains(mark), "{args:?} stderr: {stderr:?}");
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("build artifact") || stdout.contains("target"),
            "{args:?} stdout: {stdout}"
        );
    }
}
