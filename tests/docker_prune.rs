//! Docker prune in `clean` (ADR 0004), against the fake `docker` in
//! `tests/fakes`: no test reads or prunes the real Docker. The picker's
//! Docker prune row is covered by the `Picker` and `Screen` unit tests; these
//! cover the runs with no terminal.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::run;

/// `docker system df` output: 1.2 GB of images, 300 MB of build cache,
/// and 2 GB of containers and 9 GB of volumes, which a prune never touches.
const DF: &str = r#"{"Active":"1","Reclaimable":"1.2GB (40%)","Size":"3GB","TotalCount":"5","Type":"Images"}
{"Active":"2","Reclaimable":"2GB (50%)","Size":"4GB","TotalCount":"2","Type":"Containers"}
{"Active":"2","Reclaimable":"9GB (89%)","Size":"10GB","TotalCount":"32","Type":"Local Volumes"}
{"Active":"0","Reclaimable":"300MB","Size":"300MB","TotalCount":"4","Type":"Build Cache"}
"#;

/// A temp folder holding the fake Docker's `df` output and its call log.
struct FakeDocker {
    dir: tempfile::TempDir,
}

impl FakeDocker {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("df.jsonl"), DF).unwrap();
        Self { dir }
    }

    fn df(&self) -> PathBuf {
        self.dir.path().join("df.jsonl")
    }

    fn log(&self) -> PathBuf {
        self.dir.path().join("docker.log")
    }

    /// Every call the fake got, one per line.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.log())
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

const DF_CALL: &str = "system df --format {{json .}}";
const CACHE_CALL: &str = "builder prune --all --force";
const IMAGES_CALL: &str = "image prune --force";

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn history(home: &Path) -> String {
    fs::read_to_string(home.join(".local/state/disk-cleanup/history.jsonl")).unwrap_or_default()
}

fn clean(home: &Path, args: &[&str], env: &[(&str, &Path)]) -> Output {
    let mut all = vec!["clean"];
    all.extend(args);
    run(home, &all, env)
}

#[test]
fn a_dry_run_says_what_a_prune_would_free_and_prunes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let (df, log) = (docker.df(), docker.log());
    let out = clean(
        home.path(),
        &[],
        &[("FAKE_DOCKER_DF", &df), ("FAKE_DOCKER_LOG", &log)],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("Docker prune would free up to 1.5 GB"),
        "{stdout}"
    );
    assert!(stdout.contains("never containers or volumes"), "{stdout}");
    assert_eq!(docker.calls(), vec![DF_CALL]);
    assert_eq!(history(home.path()), "");
}

#[test]
fn trash_without_yes_never_prunes() {
    // The home is empty, so --trash has no candidate to send to the Trash.
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let (df, log) = (docker.df(), docker.log());
    let out = clean(
        home.path(),
        &["--trash"],
        &[("FAKE_DOCKER_DF", &df), ("FAKE_DOCKER_LOG", &log)],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(docker.calls(), vec![DF_CALL]);
    assert!(
        text(&out.stdout).contains("would free"),
        "{}",
        text(&out.stdout)
    );
}

#[test]
fn yes_prunes_build_cache_then_dangling_images_and_records_it_once() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let (df, log) = (docker.df(), docker.log());
    let out = clean(
        home.path(),
        &["--yes"],
        &[
            ("FAKE_DOCKER_DF", &df),
            ("FAKE_DOCKER_LOG", &log),
            ("FAKE_DOCKER_FREED", Path::new("1.4GB")),
            ("FAKE_DOCKER_IMAGES_FREED", Path::new("200MB")),
        ],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(docker.calls(), vec![DF_CALL, CACHE_CALL, IMAGES_CALL]);
    let stdout = text(&out.stdout);
    assert!(stdout.contains("Docker freed 1.6 GB."), "{stdout}");
    let history = history(home.path());
    let line: serde_json::Value = serde_json::from_str(history.trim()).unwrap();
    assert_eq!(line["docker_prune"], true);
    assert_eq!(line["freed"], 1_600_000_000_u64);

    // `restore` doesn't offer the prune.
    let out = run(home.path(), &["restore", "--all", "--dry-run"], &[]);
    let restore = text(&out.stdout);
    assert!(!restore.contains("docker"), "{restore}");
}

#[test]
fn with_docker_down_there_is_a_note_and_nothing_else() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let log = docker.log();
    let out = clean(home.path(), &["--yes"], &[("FAKE_DOCKER_LOG", &log)]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stderr = text(&out.stderr);
    assert_eq!(
        stderr.matches("Docker isn't running").count(),
        1,
        "{stderr}"
    );
    assert_eq!(docker.calls(), vec![DF_CALL]);
    assert!(
        !text(&out.stdout).contains("Docker"),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(history(home.path()), "");
}

#[test]
fn a_failed_build_cache_prune_stops_there_and_records_nothing() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let (df, log) = (docker.df(), docker.log());
    let out = clean(
        home.path(),
        &["--yes"],
        &[
            ("FAKE_DOCKER_DF", &df),
            ("FAKE_DOCKER_LOG", &log),
            ("FAKE_DOCKER_PRUNE_FAILS", Path::new("builder")),
        ],
    );
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("couldn't prune Docker"), "{stderr}");
    assert!(
        stderr.contains("builder prune failed on purpose"),
        "{stderr}"
    );
    assert_eq!(docker.calls(), vec![DF_CALL, CACHE_CALL]);
    assert_eq!(history(home.path()), "");
}

#[test]
fn a_failed_image_prune_still_records_the_build_cache_it_freed() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let (df, log) = (docker.df(), docker.log());
    let out = clean(
        home.path(),
        &["--yes"],
        &[
            ("FAKE_DOCKER_DF", &df),
            ("FAKE_DOCKER_LOG", &log),
            ("FAKE_DOCKER_FREED", Path::new("1.4GB")),
            ("FAKE_DOCKER_PRUNE_FAILS", Path::new("image")),
        ],
    );
    assert!(!out.status.success());
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(stdout.contains("Docker freed 1.4 GB."), "{stdout}");
    assert!(stderr.contains("image prune failed on purpose"), "{stderr}");
    assert_eq!(docker.calls(), vec![DF_CALL, CACHE_CALL, IMAGES_CALL]);
    let history = history(home.path());
    let line: serde_json::Value = serde_json::from_str(history.trim()).unwrap();
    assert_eq!(line["freed"], 1_400_000_000_u64);
}
