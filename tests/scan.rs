//! Scan tests for build artifacts. Every test works inside a temp dir.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use disk_cleanup::{ClutterKind, Excludes, scan};
use tempfile::TempDir;

mod common;
use common::write_file;

/// Returns the sorted candidate paths a scan of `home` finds.
fn found(home: &Path) -> Vec<PathBuf> {
    let report = scan(home, &Excludes::builtin(home));
    let mut paths: Vec<PathBuf> = report.candidates.into_iter().map(|c| c.path).collect();
    paths.sort();
    paths
}

#[test]
fn folder_counts_only_when_its_marker_sits_beside_it() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("rust/Cargo.toml"), 10);
    write_file(&h.join("rust/target/debug/app"), 100);
    write_file(&h.join("js/package.json"), 10);
    write_file(&h.join("js/node_modules/x/index.js"), 100);
    write_file(&h.join("py/pyproject.toml"), 10);
    write_file(&h.join("py/.venv/bin/python"), 100);
    // No marker beside these: not build artifacts.
    write_file(&h.join("plain/target/keep.txt"), 100);
    write_file(&h.join("plain/node_modules/keep.txt"), 100);
    write_file(&h.join("plain/.venv/keep.txt"), 100);

    assert_eq!(
        found(h),
        vec![
            h.join("js/node_modules"),
            h.join("py/.venv"),
            h.join("rust/target"),
        ]
    );
}

#[test]
fn new_folders_count_only_beside_their_markers() {
    // (folder, marker) pairs from #28.
    let pairs = [
        (".dart_tool", "pubspec.yaml"),
        (".svelte-kit", "package.json"),
        (".nuxt", "package.json"),
        (".turbo", "package.json"),
        (".parcel-cache", "package.json"),
        (".terraform", "main.tf"),
    ];
    for (folder, marker) in pairs {
        let home = TempDir::new().unwrap();
        let h = home.path();
        write_file(&h.join("with").join(marker), 10);
        write_file(&h.join("with").join(folder).join("x"), 100);
        // A file inside it is never walked into: nested markers don't count.
        write_file(&h.join("with").join(folder).join("in/package.json"), 10);
        write_file(&h.join("with").join(folder).join("in/node_modules/y"), 10);
        write_file(&h.join("without").join(folder).join("x"), 100);
        assert_eq!(found(h), vec![h.join("with").join(folder)], "{folder}");
    }
}

#[test]
fn terraform_counts_beside_any_tf_file_and_nothing_else() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("infra/network.tf"), 10);
    write_file(&h.join("infra/.terraform/providers/p"), 100);
    // Look-alikes beside these don't count.
    write_file(&h.join("json/main.tf.json.bak"), 10);
    write_file(&h.join("json/terraform.tfvars"), 10);
    write_file(&h.join("json/.terraform/p"), 100);
    write_file(&h.join("dir/x.tf/inner"), 10);
    write_file(&h.join("dir/.terraform/p"), 100);
    assert_eq!(found(h), vec![h.join("infra/.terraform")]);
}

#[test]
fn every_candidate_is_a_build_artifact() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("p/Cargo.toml"), 10);
    write_file(&h.join("p/target/a"), 10);
    let report = scan(h, &Excludes::builtin(h));
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(
        report.candidates[0].clutter_kind,
        ClutterKind::BuildArtifact
    );
}

#[test]
fn nested_build_artifact_is_not_listed_twice() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("app/package.json"), 10);
    write_file(&h.join("app/node_modules/dep/package.json"), 10);
    write_file(&h.join("app/node_modules/dep/node_modules/inner/i.js"), 10);
    assert_eq!(found(h), vec![h.join("app/node_modules")]);
}

#[test]
fn builtin_excludes_are_never_entered() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    for dir in [
        "Library/Developer/proj",
        ".Trash/proj",
        ".local/share/Trash/files/proj",
        "Dropbox/proj",
        "Dropbox (Work)/proj",
        "Google Drive/proj",
        "OneDrive/proj",
        "OneDrive - Acme/proj",
        "iCloud Drive/proj",
    ] {
        write_file(&h.join(dir).join("Cargo.toml"), 10);
        write_file(&h.join(dir).join("target/a"), 10);
    }
    write_file(&h.join("real/Cargo.toml"), 10);
    write_file(&h.join("real/target/a"), 10);
    assert_eq!(found(h), vec![h.join("real/target")]);
}

#[test]
fn symlinks_are_never_followed() {
    let home = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let h = home.path();
    write_file(&outside.path().join("proj/Cargo.toml"), 10);
    write_file(&outside.path().join("proj/target/a"), 10);
    std::os::unix::fs::symlink(outside.path(), h.join("link")).unwrap();
    assert_eq!(found(h), Vec::<PathBuf>::new());
}

#[test]
fn symlink_inside_artifact_adds_no_size() {
    let home = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let h = home.path();
    write_file(&outside.path().join("big"), 1_000_000);
    write_file(&h.join("p/Cargo.toml"), 10);
    fs::create_dir_all(h.join("p/target")).unwrap();
    std::os::unix::fs::symlink(outside.path(), h.join("p/target/link")).unwrap();
    let report = scan(h, &Excludes::builtin(h));
    assert!(report.candidates[0].reclaimable_size < 1_000_000);
}

#[test]
fn reclaimable_size_counts_blocks_and_hardlinks_once() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("p/Cargo.toml"), 10);
    write_file(&h.join("p/target/one"), 1);
    write_file(&h.join("p/target/big"), 50_000);
    fs::hard_link(h.join("p/target/big"), h.join("p/target/big-link")).unwrap();

    let blocks = |p: &str| fs::symlink_metadata(h.join(p)).unwrap().blocks() * 512;
    let expected = blocks("p/target") + blocks("p/target/one") + blocks("p/target/big");

    let report = scan(h, &Excludes::builtin(h));
    let reclaimable_size = report.candidates[0].reclaimable_size;
    assert_eq!(reclaimable_size, expected);
    // A 1-byte file still takes a whole block, so blocks beat file length.
    assert!(reclaimable_size > 50_001);
}

#[test]
fn file_linked_from_outside_the_candidate_frees_nothing() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("store/big"), 200_000);
    write_file(&h.join("p/package.json"), 10);
    fs::create_dir_all(h.join("p/node_modules")).unwrap();
    fs::hard_link(h.join("store/big"), h.join("p/node_modules/big")).unwrap();

    let report = scan(h, &Excludes::builtin(h));
    assert!(report.candidates[0].reclaimable_size < 200_000);
}

#[test]
fn file_linked_across_two_candidates_is_not_counted_twice() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("a/Cargo.toml"), 10);
    write_file(&h.join("a/target/big"), 200_000);
    write_file(&h.join("b/Cargo.toml"), 10);
    fs::create_dir_all(h.join("b/target")).unwrap();
    fs::hard_link(h.join("a/target/big"), h.join("b/target/big")).unwrap();

    let report = scan(h, &Excludes::builtin(h));
    assert_eq!(report.candidates.len(), 2);
    assert!(report.total_reclaimable_size() < 400_000);
}

#[test]
fn scan_root_inside_an_exclude_finds_nothing() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("Library/p/Cargo.toml"), 10);
    write_file(&h.join("Library/p/target/a"), 10);
    let report = scan(&h.join("Library"), &Excludes::builtin(h));
    assert_eq!(report.candidates, Vec::new());
}

#[test]
fn unreadable_folders_are_skipped_and_counted() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let h = home.path();
    write_file(&h.join("locked/inner/x"), 10);
    write_file(&h.join("ok/Cargo.toml"), 10);
    write_file(&h.join("ok/target/a"), 10);
    fs::set_permissions(h.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();

    let report = scan(h, &Excludes::builtin(h));

    fs::set_permissions(h.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(report.unreadable, 1);
    assert_eq!(report.candidates.len(), 1);
}

/// Every folder's and single-link file's blocks under `dir`, counted by hand.
fn blocks_by_hand(dir: &Path) -> u64 {
    let mut total = fs::symlink_metadata(dir).unwrap().blocks() * 512;
    for entry in fs::read_dir(dir).unwrap() {
        let meta = entry.as_ref().unwrap().metadata().unwrap();
        if meta.is_dir() {
            total += blocks_by_hand(&entry.unwrap().path());
        } else if meta.nlink() == 1 {
            total += meta.blocks() * 512;
        }
    }
    total
}

#[test]
fn a_wide_scan_on_several_threads_finds_the_expected_report() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let h = &home.path().canonicalize().unwrap();
    // Enough folders that every thread gets some work.
    for i in 0..60 {
        write_file(&h.join(format!("proj{i}/Cargo.toml")), 10);
        for j in 0..5 {
            write_file(&h.join(format!("proj{i}/target/d{j}/obj")), 4_000 + i * 10);
        }
        write_file(&h.join(format!("proj{i}/src/main.rs")), 100);
    }
    // In proj0's target: a file with both links inside (counted once), and
    // one linked from outside (counted nowhere).
    write_file(&h.join("proj0/target/d0/inner"), 300_000);
    fs::hard_link(
        h.join("proj0/target/d0/inner"),
        h.join("proj0/target/d4/inner-link"),
    )
    .unwrap();
    write_file(&h.join("store/outer"), 300_000);
    fs::hard_link(h.join("store/outer"), h.join("proj0/target/d1/outer")).unwrap();
    // A large file and two unreadable folders.
    write_file(&h.join("media/movie"), 2_000_000);
    for locked in ["locked-a/x", "deep/er/locked-b/x"] {
        write_file(&h.join(locked), 10);
    }
    for locked in ["locked-a", "deep/er/locked-b"] {
        fs::set_permissions(h.join(locked), fs::Permissions::from_mode(0o000)).unwrap();
    }

    let report = disk_cleanup::scan_all(
        std::slice::from_ref(h),
        &Excludes::builtin(h),
        Some(1_000_000),
    );
    for locked in ["locked-a", "deep/er/locked-b"] {
        fs::set_permissions(h.join(locked), fs::Permissions::from_mode(0o755)).unwrap();
    }

    let inner = fs::symlink_metadata(h.join("proj0/target/d0/inner"))
        .unwrap()
        .blocks()
        * 512;
    let mut expected: Vec<(ClutterKind, PathBuf, u64)> = (0..60)
        .map(|i| {
            let target = h.join(format!("proj{i}/target"));
            let extra = if i == 0 { inner } else { 0 };
            let size = blocks_by_hand(&target) + extra;
            (ClutterKind::BuildArtifact, target, size)
        })
        .collect();
    let movie = h.join("media/movie");
    let movie_size = fs::symlink_metadata(&movie).unwrap().blocks() * 512;
    expected.push((ClutterKind::LargeFile, movie, movie_size));
    expected.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));

    let got: Vec<(ClutterKind, PathBuf, u64)> = report
        .candidates
        .iter()
        .map(|c| (c.clutter_kind, c.path.clone(), c.reclaimable_size))
        .collect();
    assert_eq!(got, expected);
    assert_eq!(report.unreadable, 2);
    // chmod 000 is EACCES, not a denied folder.
    assert_eq!(report.denied, Vec::<PathBuf>::new());
}
