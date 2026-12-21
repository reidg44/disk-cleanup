//! App caches: one per folder in the system's cache location, owners from the
//! folder name, never listed twice with tool caches, in use while the owner
//! runs, and never pre-ticked. Every test works inside a temp dir; none uses
//! the real Trash or a real cache.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use disk_cleanup::{
    CacheLocation, ClutterKind, Excludes, Os, OwnerCheck, Picker, ScanReport, app_cache_root,
    app_caches_in, find_app_caches, find_tool_caches, hide_small_app_caches, known_tool_caches,
    plan, render_dry_run,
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

/// A canonical temp home whose macOS cache location holds two app caches
/// (Spotify's, 400 kB, and `Google`, 200 kB), Homebrew's tool cache (100 kB), a stray
/// file, and a symlink to a folder.
fn mac_home() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let caches = home.join("Library/Caches");
    write_file(&caches.join("com.spotify.client/data"), 400_000);
    write_file(&caches.join("Google/Chrome/x"), 200_000);
    write_file(&caches.join("Homebrew/downloads/y"), 100_000);
    write_file(&caches.join(".DS_Store"), 10);
    write_file(&home.join("elsewhere/z"), 10);
    std::os::unix::fs::symlink(home.join("elsewhere"), caches.join("linked")).unwrap();
    (dir, home)
}

fn mac_locations(home: &Path) -> Vec<CacheLocation> {
    let (found, skipped) = app_caches_in(&app_cache_root(home, Os::MacOs, &|_| None), Os::MacOs);
    assert_eq!(skipped.unreadable, 0);
    found
}

fn find(home: &Path, running: Vec<&'static str>) -> ScanReport {
    find_app_caches(&mac_locations(home), &[], &[], &Running(running))
}

fn paths(report: &ScanReport) -> Vec<PathBuf> {
    report.candidates.iter().map(|c| c.path.clone()).collect()
}

#[test]
fn each_app_folder_is_one_app_cache_owned_by_its_name() {
    let (_dir, home) = mac_home();
    let caches = home.join("Library/Caches");
    let report = find(&home, vec![]);
    assert_eq!(
        paths(&report),
        vec![
            caches.join("com.spotify.client"),
            caches.join("Google"),
            caches.join("Homebrew"),
        ]
    );
    let spotify = &report.candidates[0];
    assert_eq!(spotify.clutter_kind, ClutterKind::AppCache);
    assert!(spotify.reclaimable_size >= 400_000);
    assert_eq!(spotify.owners, vec!["com.spotify.client", "client"]);
    assert!(!spotify.in_use);
    assert_eq!(report.candidates[1].owners, vec!["Google"]);
}

#[test]
fn linux_app_caches_live_in_xdg_cache_home() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    write_file(&home.join("xc/spotify/data"), 10);
    let xdg = home.join("xc");
    let env = |k: &str| (k == "XDG_CACHE_HOME").then(|| xdg.clone().into_os_string());
    let (found, _skipped) = app_caches_in(&app_cache_root(&home, Os::Linux, &env), Os::Linux);
    assert_eq!(
        found,
        vec![CacheLocation::new(home.join("xc/spotify"), &["spotify"])]
    );
}

/// A canonical temp home whose Linux cache location holds Firefox's
/// (`mozilla`) and Chrome's (`google-chrome`) app caches.
fn linux_home() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    write_file(&home.join(".cache/mozilla/firefox/x"), 10);
    write_file(&home.join(".cache/google-chrome/Default/y"), 10);
    (dir, home)
}

fn linux_locations(home: &Path) -> Vec<CacheLocation> {
    app_caches_in(&app_cache_root(home, Os::Linux, &|_| None), Os::Linux).0
}

fn in_use(report: &ScanReport) -> Vec<(String, bool)> {
    report
        .candidates
        .iter()
        .map(|c| {
            let name = c.path.file_name().unwrap().to_string_lossy().into_owned();
            (name, c.in_use)
        })
        .collect()
}

#[test]
fn a_linux_app_cache_is_in_use_while_its_mapped_process_runs() {
    let (_dir, home) = linux_home();
    let report = find_app_caches(&linux_locations(&home), &[], &[], &Running(vec!["firefox"]));
    assert_eq!(
        in_use(&report),
        vec![
            ("google-chrome".to_owned(), false),
            ("mozilla".to_owned(), true),
        ]
    );
    let report = find_app_caches(&linux_locations(&home), &[], &[], &Running(vec!["chrome"]));
    assert_eq!(
        in_use(&report),
        vec![
            ("google-chrome".to_owned(), true),
            ("mozilla".to_owned(), false),
        ]
    );
}

#[test]
fn a_config_app_cache_keeps_the_owner_the_config_names() {
    let (_dir, home) = linux_home();
    let mozilla = home.join(".cache/mozilla");
    // The config's app caches come first, as in `scan`.
    let mut locations = vec![CacheLocation::new(mozilla.clone(), &["made-up-owner"])];
    locations.extend(linux_locations(&home));
    let report = find_app_caches(&locations, &[], &[], &Running(vec!["firefox"]));
    let found = report
        .candidates
        .iter()
        .find(|c| c.path == mozilla)
        .unwrap();
    assert_eq!(found.owners, vec!["made-up-owner"]);
    assert!(!found.in_use);
}

#[test]
fn folders_reported_as_tool_caches_are_not_listed_again() {
    let (_dir, home) = mac_home();
    let tools = find_tool_caches(
        &known_tool_caches(&home, Os::MacOs, &|_| None),
        &[],
        &Running(vec![]),
    );
    let homebrew = home.join("Library/Caches/Homebrew");
    assert_eq!(paths(&tools), vec![homebrew.clone()]);
    let apps = find_app_caches(&mac_locations(&home), &[], &paths(&tools), &Running(vec![]));
    assert!(!paths(&apps).contains(&homebrew), "{:?}", paths(&apps));
    assert_eq!(apps.candidates.len(), 2);
}

#[test]
fn an_app_cache_whose_owner_runs_is_in_use() {
    let (_dir, home) = mac_home();
    // A running app shows by its bundle id (lsappinfo).
    let report = find(&home, vec!["com.spotify.client"]);
    let in_use: Vec<(String, bool)> = report
        .candidates
        .iter()
        .map(|c| {
            let name = c.path.file_name().unwrap().to_string_lossy().into_owned();
            (name, c.in_use)
        })
        .collect();
    assert_eq!(
        in_use,
        vec![
            ("com.spotify.client".to_owned(), true),
            ("Google".to_owned(), false),
            ("Homebrew".to_owned(), false),
        ]
    );
}

#[test]
fn app_caches_are_never_pre_ticked() {
    let (_dir, home) = mac_home();
    let plan = plan(
        find(&home, vec!["Google"]),
        &Excludes::builtin(&home),
        SystemTime::now(),
    );
    assert!(plan.to_trash.is_empty(), "{:?}", plan.to_trash);
    assert_eq!(plan.left_out.len(), 3);
    let text = render_dry_run(&plan, 30, &home);
    assert!(
        text.contains(
            "Left out 3 app caches: clearing one can log you out of its app, so only the picker trashes them."
        ),
        "{text}"
    );
    assert!(!text.contains("tool cache"), "{text}");

    // Neither pre-ticked nor ticked by "a": only by row number.
    let mut picker = Picker::new(plan);
    assert!(picker.rows().iter().all(|r| !r.ticked));
    picker.set_all(true);
    assert!(picker.rows().iter().all(|r| !r.ticked));
    picker.toggle(1).unwrap();
    assert_eq!(picker.ticked().len(), 1);
}

#[test]
fn unreadable_app_cache_folders_are_skipped_and_counted() {
    let (_dir, home) = mac_home();
    let google = home.join("Library/Caches/Google");
    let report = {
        let _locked = Locked::new(&google);
        find(&home, vec![])
    };
    assert!(!paths(&report).contains(&google), "{:?}", paths(&report));
    assert_eq!(report.candidates.len(), 2);
    assert_eq!(report.unreadable, 1);
}

/// Makes a folder unreadable until dropped, so the temp dir can still be
/// removed if the test fails.
struct Locked<'a>(&'a Path);

impl<'a> Locked<'a> {
    fn new(path: &'a Path) -> Self {
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        Self(path)
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(0o755));
    }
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

/// A home with one app cache in the system's cache location, owned by a
/// made-up app, and one config-added app cache owned by this test binary, so
/// it is in use. Real running apps can't change the outcome.
fn home_with_app_caches() -> (TempDir, PathBuf, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let found = app_cache_root(&home, Os::current(), &|_| None).join("com.example.NoSuchAppDc");
    write_file(&found.join("blob"), 3_000);
    write_file(&home.join("Slack/Cache/blob"), 2_000);
    common::write_config(
        &home,
        &format!(
            "app_cache_min = 1\napp_caches = [{{ path = \"~/Slack/Cache\", owner = \"{}\" }}]\n",
            this_process()
        ),
    );
    (dir, home, found)
}

#[test]
fn scan_lists_app_caches_and_marks_in_use() {
    let (_dir, home, found) = home_with_app_caches();
    let out = run(&home, &["scan"], &[]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    // `scan` shows paths under the home folder as `~/…`.
    let line = |p: &Path| {
        let shown = format!("~/{}", p.strip_prefix(&home).unwrap().display());
        text.lines()
            .find(|l| l.contains(&shown))
            .unwrap_or_else(|| panic!("{} missing: {text}", p.display()))
            .to_owned()
    };
    assert!(line(&found).starts_with("app cache"), "{text}");
    assert!(!line(&found).ends_with("(in use)"), "{text}");
    let slack = home.join("Slack/Cache");
    assert!(line(&slack).starts_with("app cache"), "{text}");
    assert!(line(&slack).ends_with("  (in use)"), "{text}");
}

/// Kills the process it holds when dropped, so a failed test leaves none.
struct Holder(std::process::Child);

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn scan_marks_an_app_cache_in_use_while_a_process_has_a_file_open_in_it() {
    // Like macOS's GeoServices cache: its folder name matches no process,
    // but system processes keep files in it open.
    let (_dir, home, found) = home_with_app_caches();
    let file = fs::File::open(found.join("blob")).unwrap();
    let holder = Holder(
        std::process::Command::new("sleep")
            .arg("30")
            .stdin(file)
            .spawn()
            .unwrap(),
    );
    let out = run(&home, &["scan"], &[]);
    drop(holder);
    let text = String::from_utf8(out.stdout).unwrap();
    let shown = format!("~/{}", found.strip_prefix(&home).unwrap().display());
    let line = text
        .lines()
        .find(|l| l.contains(&shown))
        .unwrap_or_else(|| panic!("{} missing: {text}", found.display()));
    assert!(line.ends_with("  (in use)"), "{text}");
}

#[test]
fn scan_json_names_app_caches() {
    let (_dir, home, found) = home_with_app_caches();
    let out = run(&home, &["scan", "--json"], &[]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let entry = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["path"] == found.display().to_string())
        .unwrap_or_else(|| panic!("{} missing: {json}", found.display()))
        .clone();
    assert_eq!(entry["clutter_kind"], "app_cache");
    assert_eq!(
        entry["owners"],
        serde_json::json!(["com.example.NoSuchAppDc", "NoSuchAppDc"])
    );
}

#[test]
fn clean_never_plans_to_trash_app_caches() {
    let (_dir, home, found) = home_with_app_caches();
    let out = run(&home, &["clean"], &[]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("Dry run: would trash 0 candidates,"),
        "{text}"
    );
    let shown = format!("~/{}", found.strip_prefix(&home).unwrap().display());
    assert!(!text.contains(&shown), "{text}");
    assert!(
        text.contains("Left out 2 app caches: clearing one can log you out"),
        "{text}"
    );
    assert!(found.exists());
}

#[test]
fn build_artifacts_inside_an_app_cache_are_not_listed_twice() {
    let (_dir, home, _found) = home_with_app_caches();
    write_file(&home.join("Slack/Cache/crate/Cargo.toml"), 10);
    write_file(&home.join("Slack/Cache/crate/target/x"), 1_000);
    let out = run(&home, &["scan"], &[]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("crate/target"), "{text}");
    assert!(!text.contains("build artifact"), "{text}");
}

#[test]
fn small_app_caches_are_hidden_unless_the_config_adds_them() {
    let (_dir, home) = mac_home();
    let caches = home.join("Library/Caches");
    // Google (200 kB) is in use; it is hidden all the same.
    let mut report = find(&home, vec!["Google"]);
    hide_small_app_caches(&mut report, 300_000, &[caches.join("Homebrew")]);
    assert_eq!(
        paths(&report),
        vec![caches.join("com.spotify.client"), caches.join("Homebrew")]
    );
    let hidden = report.hidden_app_caches;
    assert_eq!((hidden.count, hidden.min), (1, 300_000));
    assert!(hidden.reclaimable_size >= 200_000);
}

/// A home with a 50 kB and a 5 kB app cache in the system's cache location,
/// and a 2 kB one the config adds, with `app_cache_min` at 20 kB.
fn home_with_small_app_caches() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let root = app_cache_root(&home, Os::current(), &|_| None);
    write_file(&root.join("com.example.BigDc/blob"), 50_000);
    write_file(&root.join("com.example.SmallDc/blob"), 5_000);
    write_file(&home.join("Tiny/Cache/blob"), 2_000);
    common::write_config(
        &home,
        "app_cache_min = \"20 kB\"\napp_caches = [{ path = \"~/Tiny/Cache\", owner = \"no-such-owner-dc\" }]\n",
    );
    (dir, home)
}

#[test]
fn scan_hides_small_app_caches_with_one_line() {
    let (_dir, home) = home_with_small_app_caches();
    let out = run(&home, &["scan"], &[]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("com.example.BigDc"), "{text}");
    assert!(!text.contains("com.example.SmallDc"), "{text}");
    assert!(text.contains("Tiny/Cache"), "{text}");
    assert!(
        text.lines()
            .any(|l| l.starts_with("Hid 1 app cache under 20.0 kB (") && l.ends_with(" in all).")),
        "{text}"
    );

    let out = run(&home, &["scan", "--json"], &[]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let text = json.to_string();
    assert!(text.contains("com.example.BigDc"), "{text}");
    assert!(!text.contains("com.example.SmallDc"), "{text}");
}

#[test]
fn clean_dry_run_hides_small_app_caches() {
    let (_dir, home) = home_with_small_app_caches();
    let out = run(&home, &["clean"], &[]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Left out 2 app caches"), "{text}");
    assert!(text.contains("Hid 1 app cache under 20.0 kB"), "{text}");
}
