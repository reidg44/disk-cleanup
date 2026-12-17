//! End-to-end tests of `config.toml`: scan roots and excludes. Every test works
//! inside a temp dir.

use std::fs;
use std::path::Path;
use std::process::Output;

use tempfile::TempDir;

mod common;
use common::{run, write_file};

/// Makes a project with a build artifact at `dir` (a `Cargo.toml` and `target/`).
fn project(dir: &Path) {
    write_file(&dir.join("Cargo.toml"), 10);
    write_file(&dir.join("target/a"), 10);
}

/// A canonical temp home, so printed paths match.
fn temp_home() -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

/// Runs `scan --json` with `HOME` at `home`, plus `args`.
fn scan(home: &Path, args: &[&str]) -> Output {
    let mut all = vec!["scan", "--json"];
    all.extend_from_slice(args);
    run(home, &all, &[])
}

/// The candidate paths in `scan --json` output, sorted.
fn paths(out: &Output) -> Vec<String> {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut list: Vec<String> = value["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap().to_owned())
        .collect();
    list.sort();
    list
}

fn write_config(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn default_config(home: &Path) -> std::path::PathBuf {
    home.join(".config/disk-cleanup/config.toml")
}

/// A path as the CLI prints it.
fn display(path: &Path) -> String {
    path.display().to_string()
}

#[test]
fn no_config_file_scans_home_with_builtin_excludes() {
    let (_dir, home) = temp_home();
    project(&home.join("a"));
    project(&home.join("Library/b"));
    assert_eq!(
        paths(&scan(&home, &[])),
        vec![display(&home.join("a/target"))]
    );
}

#[test]
fn roots_set_several_scan_roots_with_tilde_expanded() {
    let (_dir, home) = temp_home();
    project(&home.join("code/a"));
    project(&home.join("work/b"));
    project(&home.join("other/c"));
    write_config(&default_config(&home), "roots = [\"~/code\", \"~/work\"]\n");
    assert_eq!(
        paths(&scan(&home, &[])),
        vec![
            display(&home.join("code/a/target")),
            display(&home.join("work/b/target"))
        ]
    );
}

#[test]
fn nested_roots_list_each_candidate_once() {
    let (_dir, home) = temp_home();
    project(&home.join("code/a"));
    write_config(&default_config(&home), "roots = [\"~\", \"~/code\"]\n");
    assert_eq!(
        paths(&scan(&home, &[])),
        vec![display(&home.join("code/a/target"))]
    );
}

#[test]
fn excludes_add_to_the_builtin_ones() {
    let (_dir, home) = temp_home();
    project(&home.join("keep/a"));
    project(&home.join("skip/b"));
    project(&home.join("Library/c"));
    write_config(&default_config(&home), "excludes = [\"~/skip\"]\n");
    assert_eq!(
        paths(&scan(&home, &[])),
        vec![display(&home.join("keep/a/target"))]
    );
}

#[test]
fn root_flag_overrides_config_roots() {
    let (_dir, home) = temp_home();
    project(&home.join("code/a"));
    project(&home.join("other/b"));
    write_config(&default_config(&home), "roots = [\"~/code\"]\n");
    let other = home.join("other");
    assert_eq!(
        paths(&scan(&home, &["--root", &display(&other)])),
        vec![display(&home.join("other/b/target"))]
    );
}

#[test]
fn config_flag_reads_a_different_file() {
    let (_dir, home) = temp_home();
    project(&home.join("code/a"));
    project(&home.join("other/b"));
    write_config(&default_config(&home), "roots = [\"~/other\"]\n");
    let custom = home.join("custom.toml");
    write_config(&custom, "roots = [\"~/code\"]\n");
    assert_eq!(
        paths(&scan(&home, &["--config", &display(&custom)])),
        vec![display(&home.join("code/a/target"))]
    );
}

#[test]
fn xdg_config_home_moves_the_default_file() {
    let (_dir, home) = temp_home();
    project(&home.join("code/a"));
    project(&home.join("other/b"));
    write_config(
        &home.join("xdg/disk-cleanup/config.toml"),
        "roots = [\"~/code\"]\n",
    );
    let out = run(
        &home,
        &["scan", "--json"],
        &[("XDG_CONFIG_HOME", &home.join("xdg"))],
    );
    assert_eq!(paths(&out), vec![display(&home.join("code/a/target"))]);
}

/// Runs a scan against a default config file holding `text`, asserts it
/// failed, and returns its stderr and the config file's path.
fn bad_config(text: &str) -> (String, String) {
    let (_dir, home) = temp_home();
    let file = default_config(&home);
    write_config(&file, text);
    let out = scan(&home, &[]);
    assert!(!out.status.success(), "accepted: {text}");
    assert_eq!(out.stdout, b"");
    (String::from_utf8(out.stderr).unwrap(), display(&file))
}

#[test]
fn wrong_type_names_file_key_and_expectation() {
    let (err, file) = bad_config("roots = \"~/code\"\n");
    assert!(err.contains(&file), "{err}");
    assert!(err.contains("`roots`"), "{err}");
    assert!(err.contains("list of paths"), "{err}");
}

#[test]
fn unknown_key_names_file_key_and_known_keys() {
    let (err, file) = bad_config("root = [\"~\"]\n");
    assert!(err.contains(&file), "{err}");
    assert!(err.contains("`root`"), "{err}");
    assert!(
        err.contains("`roots`") && err.contains("`excludes`"),
        "{err}"
    );
}

#[test]
fn relative_path_is_refused() {
    let (err, file) = bad_config("excludes = [\"code\"]\n");
    assert!(err.contains(&file), "{err}");
    assert!(err.contains("`excludes`"), "{err}");
    assert!(err.contains("absolute"), "{err}");
}

#[test]
fn toml_syntax_error_names_the_file() {
    let (err, file) = bad_config("roots = [\n");
    assert!(err.contains(&file), "{err}");
}

#[test]
fn missing_file_named_by_config_flag_fails() {
    let (_dir, home) = temp_home();
    let missing = home.join("nope.toml");
    let out = scan(&home, &["--config", &display(&missing)]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains(&display(&missing))
    );
}

#[test]
fn empty_excludes_keep_the_builtin_ones() {
    let (_dir, home) = temp_home();
    project(&home.join("a"));
    project(&home.join("Library/b"));
    write_config(&default_config(&home), "excludes = []\n");
    assert_eq!(
        paths(&scan(&home, &[])),
        vec![display(&home.join("a/target"))]
    );
}

#[test]
fn missing_config_root_names_file_and_key() {
    let (err, file) = bad_config("roots = [\"~/nope\"]\n");
    assert!(err.contains(&file), "{err}");
    assert!(err.contains("`roots`"), "{err}");
}

#[test]
fn config_root_inside_an_exclude_names_file_and_key() {
    let (_dir, home) = temp_home();
    fs::create_dir_all(home.join("Library")).unwrap();
    let file = default_config(&home);
    write_config(&file, "roots = [\"~/Library\"]\n");
    let out = scan(&home, &[]);
    assert!(!out.status.success());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains(&display(&file)) && err.contains("`roots`"),
        "{err}"
    );
    assert!(err.contains("exclude"), "{err}");
}

#[test]
fn a_path_excluded_from_the_picker_is_skipped_by_later_scans() {
    let (_dir, home) = temp_home();
    project(&home.join("keep"));
    project(&home.join("skip"));
    let file = home.join(".config/disk-cleanup/config.toml");
    disk_cleanup::add_exclude(&file, &home, &home.join("skip/target")).unwrap();
    let text = String::from_utf8(run(&home, &["scan"], &[]).stdout).unwrap();
    assert!(
        text.contains(&home.join("keep/target").display().to_string()),
        "{text}"
    );
    assert!(!text.contains("skip/target"), "{text}");
}
