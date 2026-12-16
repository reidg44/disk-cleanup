//! The scan: a read-only walk of the scan root that finds build artifacts.
//! Tool caches are found at known locations instead: see `tool_cache`.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::exclude::Excludes;
use crate::reclaimable;

/// One of the categories of clutter. The picker shows groups in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClutterKind {
    /// Output a build tool wrote inside a project folder.
    BuildArtifact,
    /// A download or build cache kept by a developer tool, shared across
    /// projects.
    ToolCache,
}

impl ClutterKind {
    /// The glossary name, for human output.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::BuildArtifact => "build artifact",
            Self::ToolCache => "tool cache",
        }
    }

    /// The heading of this clutter kind's group in the picker.
    #[must_use]
    pub fn group_title(self) -> &'static str {
        match self {
            Self::BuildArtifact => "Build artifacts",
            Self::ToolCache => "Tool caches",
        }
    }
}

/// One piece of clutter the scan found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    /// Which clutter kind it is.
    pub clutter_kind: ClutterKind,
    /// Where it is.
    pub path: PathBuf,
    /// Bytes the user gets back after trashing it and emptying the Trash.
    pub reclaimable_size: u64,
    /// Process names of its owner (tool caches only). Empty when it has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub owners: Vec<String>,
    /// Whether its owner was running at scan time. An in-use candidate can't
    /// be ticked or trashed.
    pub in_use: bool,
}

/// Everything one scan found.
#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    /// Candidates, largest reclaimable size first.
    pub candidates: Vec<Candidate>,
    /// Folders the scan couldn't read and skipped.
    pub unreadable: usize,
}

impl ScanReport {
    /// Drops build artifacts inside any of `folders` (tool caches), so no
    /// space is counted twice and nothing inside an in-use cache is picked.
    pub fn drop_build_artifacts_inside(&mut self, folders: &[PathBuf]) {
        self.candidates.retain(|c| {
            c.clutter_kind != ClutterKind::BuildArtifact
                || !folders.iter().any(|f| c.path.starts_with(f))
        });
    }

    /// Adds `other`'s candidates and unreadable count, keeping largest first.
    pub fn merge(&mut self, other: Self) {
        self.candidates.extend(other.candidates);
        self.unreadable += other.unreadable;
        sort_largest_first(&mut self.candidates);
    }

    /// Sum of every candidate's reclaimable size.
    #[must_use]
    pub fn total_reclaimable_size(&self) -> u64 {
        total_reclaimable_size(&self.candidates)
    }
}

/// Sum of the reclaimable sizes of `candidates`.
pub(crate) fn total_reclaimable_size(candidates: &[Candidate]) -> u64 {
    candidates.iter().map(|c| c.reclaimable_size).sum()
}

/// Build-artifact folder names and the markers that make them count. Any one
/// marker beside the folder is enough.
const BUILD_ARTIFACTS: &[(&str, &[&str])] = &[
    ("target", &["Cargo.toml"]),
    ("node_modules", &["package.json"]),
    ("bower_components", &["bower.json"]),
    (".next", &["package.json"]),
    (".venv", &["pyproject.toml", "requirements.txt", "setup.py"]),
    (".tox", &["tox.ini", "pyproject.toml", "setup.py"]),
    (".build", &["Package.swift"]),
    (
        ".gradle",
        &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ],
    ),
    (".zig-cache", &["build.zig"]),
];

/// Whether `dir` is a build artifact: its marker sits beside it.
pub(crate) fn is_build_artifact(dir: &Path) -> bool {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return false;
    };
    BUILD_ARTIFACTS
        .iter()
        .filter(|(folder, _)| name == *folder)
        .flat_map(|(_, markers)| markers.iter())
        .any(|marker| parent.join(marker).is_file())
}

/// Scans every root in `scan_roots` and merges the results, largest first.
///
/// A root that sits inside another root is skipped, so no candidate is listed
/// twice. Roots should be canonical paths.
#[must_use]
pub fn scan_all(scan_roots: &[PathBuf], excludes: &Excludes) -> ScanReport {
    let mut report = ScanReport::default();
    for (i, root) in scan_roots.iter().enumerate() {
        let inside_another = scan_roots
            .iter()
            .enumerate()
            .any(|(j, other)| root.starts_with(other) && (root != other || j < i));
        if inside_another {
            continue;
        }
        let found = scan(root, excludes);
        report.candidates.extend(found.candidates);
        report.unreadable += found.unreadable;
    }
    sort_largest_first(&mut report.candidates);
    report
}

/// Walks `scan_root` and returns every build artifact under it, largest first.
///
/// Never follows symlinks, never enters an exclude (a scan root inside one finds
/// nothing), and never descends into a build artifact, so nested ones aren't
/// listed twice. Changes nothing on disk.
#[must_use]
pub fn scan(scan_root: &Path, excludes: &Excludes) -> ScanReport {
    let mut report = ScanReport::default();
    if excludes.covers(scan_root) {
        return report;
    }
    let mut stack = vec![scan_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            report.unreadable += 1;
            continue;
        };
        for entry in entries.flatten() {
            // DirEntry::file_type does not follow symlinks.
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let path = entry.path();
            if excludes.contains(&path) {
                continue;
            }
            if is_build_artifact(&path) {
                let measured = reclaimable::measure(&path);
                report.unreadable += measured.unreadable;
                report.candidates.push(Candidate {
                    clutter_kind: ClutterKind::BuildArtifact,
                    path,
                    reclaimable_size: measured.reclaimable_size,
                    owners: Vec::new(),
                    in_use: false,
                });
            } else {
                stack.push(path);
            }
        }
    }
    sort_largest_first(&mut report.candidates);
    report
}

/// Sorts by reclaimable size, largest first, then by path.
pub(crate) fn sort_largest_first(candidates: &mut [Candidate]) {
    candidates.sort_by(|a, b| {
        b.reclaimable_size
            .cmp(&a.reclaimable_size)
            .then_with(|| a.path.cmp(&b.path))
    });
}
