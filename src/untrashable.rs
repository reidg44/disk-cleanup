//! Untrashable space: disk space the scan shows on macOS but that the tool
//! never trashes, because another program manages it (Docker Desktop's disk
//! image, APFS local snapshots). It is never a candidate: nothing here
//! reaches the picker, the plan, or the Trash, and reading it changes
//! nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

/// Docker Desktop's disk image, relative to the home folder: `Docker.raw`
/// on current versions, `Docker.qcow2` on old ones.
pub const DOCKER_DISK_IMAGES: [&str; 2] = [
    "Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw",
    "Library/Containers/com.docker.docker/Data/vms/0/data/Docker.qcow2",
];

/// One kind of untrashable space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Untrashable {
    /// Docker Desktop's disk image. Docker frees space inside it.
    DockerDiskImage {
        /// Where the image is.
        path: PathBuf,
        /// The disk blocks it takes (the image is sparse, so this is far
        /// below its apparent size). Not a reclaimable size: Docker frees
        /// space inside it, and the tool never trashes it.
        disk_size: u64,
    },
    /// APFS local snapshots of the startup disk. macOS frees them.
    LocalSnapshots {
        /// How many `tmutil listlocalsnapshots /` lists.
        count: usize,
    },
}

/// The untrashable space under `home`, plus the local snapshots in
/// `snapshot_listing` (the output of [`list_local_snapshots`]). Whatever
/// isn't there is left out.
#[must_use]
pub fn find(home: &Path, snapshot_listing: Option<&str>) -> Vec<Untrashable> {
    let mut found: Vec<Untrashable> = docker_disk_image(home).into_iter().collect();
    let count = snapshot_listing.map_or(0, count_local_snapshots);
    if count > 0 {
        found.push(Untrashable::LocalSnapshots { count });
    }
    found
}

/// Docker Desktop's disk image under `home`, measured by its disk blocks,
/// or `None` when there is none (or it can't be read).
fn docker_disk_image(home: &Path) -> Option<Untrashable> {
    DOCKER_DISK_IMAGES.iter().find_map(|relative| {
        let path = home.join(relative);
        let meta = fs::symlink_metadata(&path).ok()?;
        meta.is_file().then(|| Untrashable::DockerDiskImage {
            disk_size: crate::reclaimable::of_file(&meta),
            path,
        })
    })
}

/// How many snapshots a `tmutil listlocalsnapshots /` listing names: every
/// non-blank line after the "Snapshots for disk /:" header.
#[must_use]
pub fn count_local_snapshots(listing: &str) -> usize {
    listing
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("Snapshots for disk"))
        .count()
}

/// Runs `tmutil listlocalsnapshots /`, which only reads, and returns what it
/// prints, or `None` when it can't run or fails. `tmutil` is found on
/// `PATH`, so tests can put a fake one first.
#[must_use]
pub fn list_local_snapshots() -> Option<String> {
    let out = Command::new("tmutil")
        .args(["listlocalsnapshots", "/"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "Snapshots for disk /:\n\
        com.apple.TimeMachine.2026-12-16-101500.local\n\
        com.apple.TimeMachine.2026-12-17-091200.local\n\
        com.apple.os.update-ABCDEF\n";

    #[test]
    fn counts_every_snapshot_line_but_the_header() {
        assert_eq!(count_local_snapshots(LISTING), 3);
        assert_eq!(count_local_snapshots("Snapshots for disk /:\n"), 0);
        assert_eq!(count_local_snapshots(""), 0);
    }

    #[test]
    fn finds_docker_raw_by_its_disk_blocks() {
        let home = tempfile::tempdir().unwrap();
        let image = home.path().join(DOCKER_DISK_IMAGES[0]);
        fs::create_dir_all(image.parent().unwrap()).unwrap();
        fs::write(&image, vec![1u8; 20_000]).unwrap();
        let found = find(home.path(), None);
        let [Untrashable::DockerDiskImage { path, disk_size }] = found.as_slice() else {
            panic!("expected only the Docker image, got {found:?}");
        };
        assert_eq!(path, &image);
        assert!(*disk_size >= 20_000, "{disk_size}");
    }

    #[test]
    fn finds_an_old_qcow2_image_too() {
        let home = tempfile::tempdir().unwrap();
        let image = home.path().join(DOCKER_DISK_IMAGES[1]);
        fs::create_dir_all(image.parent().unwrap()).unwrap();
        fs::write(&image, b"x").unwrap();
        assert!(matches!(
            find(home.path(), None).as_slice(),
            [Untrashable::DockerDiskImage { path, .. }] if path == &image
        ));
    }

    #[test]
    fn counts_snapshots_after_the_docker_image() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            find(home.path(), Some(LISTING)),
            vec![Untrashable::LocalSnapshots { count: 3 }]
        );
    }

    #[test]
    fn what_is_not_there_is_left_out() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(find(home.path(), None), []);
        assert_eq!(find(home.path(), Some("Snapshots for disk /:\n")), []);
    }

    #[test]
    fn a_folder_named_like_the_image_is_not_one() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join(DOCKER_DISK_IMAGES[0])).unwrap();
        assert_eq!(find(home.path(), None), []);
    }

    #[test]
    fn json_tags_each_by_kind() {
        let json = serde_json::to_value(Untrashable::LocalSnapshots { count: 2 }).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "local_snapshots", "count": 2})
        );
        let json = serde_json::to_value(Untrashable::DockerDiskImage {
            path: PathBuf::from("/d/Docker.raw"),
            disk_size: 5,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "docker_disk_image", "path": "/d/Docker.raw", "disk_size": 5})
        );
    }
}
