//! macOS permission: the notice before the scan reads Desktop, Documents, or
//! Downloads, and the list of denied folders. `sandbox-exec` stands in for
//! macOS privacy protection: both refuse a read with `EPERM`. A folder made
//! unreadable with `chmod 000` fails with `EACCES` instead and is never
//! listed. Every test works inside a temp dir. The CLI never prompts here:
//! its stdin and stdout are not a terminal.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

mod common;
#[cfg(target_os = "macos")]
use common::run_denying;
use common::{run, write_file};

/// A canonical temp home holding one project with a build artifact.
fn temp_home() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let home = dir.path().canonicalize().unwrap();
    write_file(&home.join("code/app/Cargo.toml"), 10);
    write_file(&home.join("code/app/target/a"), 10);
    (dir, home)
}

/// Makes a folder unreadable (`chmod 000`) until dropped, so the temp dir
/// can still be removed if the test fails.
struct Locked(PathBuf);

impl Locked {
    fn new(path: &Path) -> Self {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        Self(path.to_path_buf())
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}

/// Folders `code/denied1` … `code/denied<n>`, created.
#[cfg(target_os = "macos")]
fn denied_folders(home: &Path, n: usize) -> Vec<PathBuf> {
    (1..=n)
        .map(|i| {
            let path = home.join(format!("code/denied{i}"));
            write_file(&path.join("f"), 10);
            path
        })
        .collect()
}

#[test]
#[cfg(target_os = "macos")]
fn the_notice_shows_before_a_protected_folder_is_read() {
    let (_dir, home) = temp_home();
    let root = home.join("code");
    let root = root.to_str().unwrap();

    // No Desktop, Documents, or Downloads: nothing to warn about.
    let out = run(&home, &["scan", "--root", root], &[]);
    assert!(!stderr(&out).contains("macOS may ask"), "{}", stderr(&out));

    fs::create_dir_all(home.join("Downloads")).unwrap();
    for _ in 0..2 {
        let out = run(&home, &["scan", "--root", root], &[]);
        assert!(out.status.success());
        assert!(
            stderr(&out).contains(disk_cleanup::PERMISSION_NOTICE),
            "{}",
            stderr(&out)
        );
    }
    // Not a terminal, so the notice may not have been read: no marker yet,
    // and it shows again until a terminal run shows it.
    let marker = home.join(".local/state/disk-cleanup/permission-notice-shown");
    assert!(!marker.exists());
    write_file(&marker, 0);
    let out = run(&home, &["scan", "--root", root], &[]);
    assert!(!stderr(&out).contains("macOS may ask"), "{}", stderr(&out));
}

#[test]
#[cfg(target_os = "macos")]
fn denied_folders_are_listed_without_prompting() {
    let (_dir, home) = temp_home();
    let denied = denied_folders(&home, 7);
    let denied: Vec<&Path> = denied.iter().map(PathBuf::as_path).collect();
    let out = run_denying(
        &home,
        &denied,
        &["scan", "--root", home.join("code").to_str().unwrap()],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains("macOS didn't let disk-cleanup read 7 folders:"),
        "{text}"
    );
    assert!(
        text.contains(&format!("  {}\n", denied[0].display())),
        "{text}"
    );
    assert!(text.contains("  and 2 more\n"), "{text}");
    // Not a terminal: no offer, nothing opened.
    assert!(!text.contains("Open that pane"), "{text}");
    assert!(!text.contains("rescan"), "{text}");
}

#[test]
#[cfg(target_os = "macos")]
fn json_lists_denied_folders_as_skipped() {
    let (_dir, home) = temp_home();
    let denied = denied_folders(&home, 1);
    let out = run_denying(
        &home,
        &[&denied[0]],
        &[
            "scan",
            "--json",
            "--root",
            home.join("code").to_str().unwrap(),
        ],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        json["skipped"],
        serde_json::json!([denied[0].display().to_string()])
    );
    assert_eq!(json["candidates"].as_array().unwrap().len(), 1);
    assert!(!stdout(&out).contains("macOS didn't let"));
}

#[test]
fn folders_shut_by_their_own_permissions_are_not_listed() {
    let (_dir, home) = temp_home();
    let _lock = Locked::new(&home.join("code/locked"));
    let root = home.join("code");
    let root = root.to_str().unwrap();
    let out = run(&home, &["scan", "--root", root], &[]);
    assert!(
        !stdout(&out).contains("macOS didn't let"),
        "{}",
        stdout(&out)
    );
    assert!(
        stderr(&out).contains("Couldn't read 1 folder"),
        "{}",
        stderr(&out)
    );
    let out = run(&home, &["scan", "--json", "--root", root], &[]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["skipped"], serde_json::json!([]));
}

#[test]
#[cfg(not(target_os = "macos"))]
fn linux_prints_no_notice() {
    let (_dir, home) = temp_home();
    fs::create_dir_all(home.join("Downloads")).unwrap();
    let out = run(
        &home,
        &["scan", "--root", home.join("code").to_str().unwrap()],
        &[],
    );
    assert!(!stderr(&out).contains("macOS may ask"));
    let out = run(
        &home,
        &["clean", "--root", home.join("code").to_str().unwrap()],
        &[],
    );
    assert!(!stdout(&out).contains("macOS didn't let"));
    assert!(
        !home
            .join(".local/state/disk-cleanup/permission-notice-shown")
            .exists()
    );
}

#[test]
#[cfg(target_os = "macos")]
fn clean_lists_denied_folders_without_prompting() {
    let (_dir, home) = temp_home();
    let denied = denied_folders(&home, 2);
    let denied: Vec<&Path> = denied.iter().map(PathBuf::as_path).collect();
    let root = home.join("code");
    for args in [
        vec!["clean", "--root", root.to_str().unwrap()],
        vec!["clean", "--no-picker", "--root", root.to_str().unwrap()],
    ] {
        let out = run_denying(&home, &denied, &args);
        assert!(out.status.success(), "{}", stderr(&out));
        let text = stdout(&out);
        assert!(
            text.contains("macOS didn't let disk-cleanup read 2 folders:"),
            "{text}"
        );
        assert!(
            text.contains(&format!("  {}\n", denied[1].display())),
            "{text}"
        );
        assert!(text.contains("Dry run: would trash"), "{text}");
        assert!(!text.contains("Open that pane"), "{text}");
        assert!(!text.contains("rescan"), "{text}");
    }
}
