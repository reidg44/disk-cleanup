//! Docker prune in `clean` (ADR 0004), against the fake `docker` in
//! `tests/fakes`: no test reads or prunes the real Docker. The picker's
//! Docker rows are covered by the `Picker` and `Screen` unit tests; these
//! cover the runs with no terminal.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::run;

/// Build cache: two steps, the second built on the first.
const CACHE: &str = r#"
{"ID":"deps","Parent":"","Description":"mount / from exec /bin/sh -c npm ci","InUse":"false","Shared":"false","Size":"300MB","LastUsedSince":"2 days ago"},
{"ID":"copy","Parent":"deps","Description":"[3/3] COPY . /app","InUse":"false","Shared":"false","Size":"100MB","LastUsedSince":"2 days ago"}"#;
/// A dangling image.
const DANGLING: &str = r#"{"ID":"sha256:0123","Repository":"<none>","Tag":"<none>","Containers":"0","UniqueSize":"1.2GB","CreatedSince":"3 weeks ago"},"#;

/// `docker system df -v` output with this build cache and these images,
/// plus things a prune never touches: a tagged image, a container, and a
/// volume.
fn df(cache: &str, images: &str) -> String {
    format!(
        r#"{{"BuildCache":[{cache}],"Images":[{images}
{{"ID":"sha256:beef","Repository":"python","Tag":"3.13","Containers":"0","UniqueSize":"204MB","CreatedSince":"9 days ago"}}],
"Containers":[{{"ID":"mc","Size":"4.1kB"}}],"Volumes":[{{"Name":"db","Size":"9GB"}}]}}"#
    )
}

/// A temp folder holding the fake Docker's `df` output and its call log.
struct FakeDocker {
    dir: tempfile::TempDir,
}

impl FakeDocker {
    /// Docker with [`CACHE`] and [`DANGLING`], which its deletes remove.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("df.json"), df(CACHE, DANGLING)).unwrap();
        fs::write(dir.path().join("df.json.builder"), df("", DANGLING)).unwrap();
        fs::write(dir.path().join("df.json.image"), df("", "")).unwrap();
        Self { dir }
    }

    fn df(&self) -> PathBuf {
        self.dir.path().join("df.json")
    }

    fn log(&self) -> PathBuf {
        self.dir.path().join("docker.log")
    }

    /// Runs `clean` with this Docker, and with `env` set too.
    fn clean(&self, home: &Path, args: &[&str], env: &[(&str, &Path)]) -> Output {
        let (df, log) = (self.df(), self.log());
        let mut all_env: Vec<(&str, &Path)> =
            vec![("FAKE_DOCKER_DF", &df), ("FAKE_DOCKER_LOG", &log)];
        all_env.extend(env);
        let mut all = vec!["clean"];
        all.extend(args);
        run(home, &all, &all_env)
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

const DF_CALL: &str = "system df -v --format {{json .}}";
const PS_CALL: &str = "ps --filter name=^/?buildx_buildkit_ --format {{.Names}}";
const CACHE_CALL: &str = "builder prune --all --force --filter id~=^(deps|copy)$";
const IMAGES_CALL: &str = "image rm sha256:0123";

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn history(home: &Path) -> String {
    fs::read_to_string(home.join(".local/state/disk-cleanup/history.jsonl")).unwrap_or_default()
}

#[test]
fn a_dry_run_lists_what_a_prune_would_delete_and_deletes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let out = docker.clean(home.path(), &[], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    for part in [
        "1.2 GB  untagged image 0123 (dangling image, created 3 weeks ago)",
        "300.0 MB  RUN npm ci (build cache, last used 2 days ago)",
        "100.0 MB  [3/3] COPY . /app",
        "would delete 3 Docker items, 1.6 GB",
    ] {
        assert!(stdout.contains(part), "{part}: {stdout}");
    }
    assert!(!stdout.contains("python"), "{stdout}");
    assert_eq!(docker.calls(), [DF_CALL, PS_CALL]);
    assert_eq!(history(home.path()), "");
}

#[test]
fn trash_without_yes_never_prunes() {
    // The home is empty, so --trash has no candidate to send to the Trash.
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let out = docker.clean(home.path(), &["--trash"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(docker.calls(), [DF_CALL, PS_CALL]);
    assert!(
        text(&out.stdout).contains("would delete"),
        "{}",
        text(&out.stdout)
    );
}

#[test]
fn yes_deletes_every_listed_item_by_id_and_records_what_it_freed() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let out = docker.clean(home.path(), &["--yes"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    // Listed for the run, again right before deleting, and after.
    assert_eq!(
        docker.calls(),
        [
            DF_CALL,
            PS_CALL,
            DF_CALL,
            PS_CALL,
            CACHE_CALL,
            IMAGES_CALL,
            DF_CALL,
            PS_CALL
        ]
    );
    let stdout = text(&out.stdout);
    assert!(stdout.contains("Docker freed 1.6 GB."), "{stdout}");
    assert!(!stdout.contains("kept"), "{stdout}");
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
fn items_docker_keeps_are_reported_and_not_counted_as_freed() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    // Docker deletes nothing of the build cache, and the image.
    fs::write(
        docker.dir.path().join("df.json.builder"),
        df(CACHE, DANGLING),
    )
    .unwrap();
    fs::write(docker.dir.path().join("df.json.image"), df(CACHE, "")).unwrap();
    let out = docker.clean(home.path(), &["--yes"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(stdout.contains("Docker freed 1.2 GB."), "{stdout}");
    assert!(stdout.contains("Docker kept 2 Docker items"), "{stdout}");
}

#[test]
fn with_nothing_to_prune_yes_deletes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    fs::write(docker.df(), df("", "")).unwrap();
    let out = docker.clean(home.path(), &["--yes"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(docker.calls(), [DF_CALL, PS_CALL]);
    assert!(
        text(&out.stdout).contains("no build cache or dangling images"),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(history(home.path()), "");
}

#[test]
fn with_docker_down_there_is_a_note_and_nothing_else() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let log = docker.log();
    let out = run(
        home.path(),
        &["clean", "--yes"],
        &[("FAKE_DOCKER_LOG", &log)],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stderr = text(&out.stderr);
    assert_eq!(
        stderr.matches("Docker isn't running").count(),
        1,
        "{stderr}"
    );
    assert_eq!(docker.calls(), [DF_CALL]);
    assert!(
        !text(&out.stdout).contains("Docker"),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(history(home.path()), "");
}

#[test]
fn a_failed_build_cache_delete_stops_there_and_records_nothing() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let fails = ("FAKE_DOCKER_PRUNE_FAILS", Path::new("builder"));
    let out = docker.clean(home.path(), &["--yes"], &[fails]);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("couldn't prune Docker"), "{stderr}");
    assert!(
        stderr.contains("builder delete failed on purpose"),
        "{stderr}"
    );
    assert_eq!(
        docker.calls(),
        [
            DF_CALL, PS_CALL, DF_CALL, PS_CALL, CACHE_CALL, DF_CALL, PS_CALL
        ]
    );
    assert_eq!(history(home.path()), "");
}

#[test]
fn a_failed_image_delete_still_records_the_build_cache_it_freed() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    let fails = ("FAKE_DOCKER_PRUNE_FAILS", Path::new("image"));
    let out = docker.clean(home.path(), &["--yes"], &[fails]);
    assert!(!out.status.success());
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(stdout.contains("Docker freed 400.0 MB."), "{stdout}");
    assert!(
        stderr.contains("image delete failed on purpose"),
        "{stderr}"
    );
    let history = history(home.path());
    let line: serde_json::Value = serde_json::from_str(history.trim()).unwrap();
    assert_eq!(line["freed"], 400_000_000_u64);
}

/// One entry in a separate builder.
const DU: &str = r#"[{"id":"layer","inUse":false,"size":628710000,"lastUsedAt":"2026-10-11T12:57:51Z","parents":null,"description":"pulled from python:3.13","shared":false}]"#;

#[test]
fn yes_leaves_a_separate_builders_cache_alone_and_the_dry_run_says_so() {
    let home = tempfile::tempdir().unwrap();
    let docker = FakeDocker::new();
    fs::write(docker.dir.path().join("df.json.du"), DU).unwrap();
    let out = docker.clean(home.path(), &[], &[]);
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("Left out 1 Docker item, 628.7 MB, in the separate builder ci0"),
        "{stdout}"
    );
    let out = docker.clean(home.path(), &["--yes"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("Docker freed 1.6 GB."));
    assert!(
        !docker.calls().iter().any(|c| c.contains("buildctl prune")),
        "{:?}",
        docker.calls()
    );
}
