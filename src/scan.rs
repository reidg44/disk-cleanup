//! The scan: a read-only walk of the scan root that finds build artifacts and
//! large files. Tool caches are found at known locations instead (see
//! `tool_cache`), and unopened downloads in `~/Downloads` (see `large_file`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::exclude::Excludes;
use crate::large_file;
use crate::pool;
use crate::progress::{self, Phase};
use crate::reclaimable;

/// One of the categories of clutter. The picker shows groups in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClutterKind {
    /// Output a build tool wrote inside a project folder.
    BuildArtifact,
    /// A download or build cache kept by a developer tool, shared across
    /// projects.
    ToolCache,
    /// Cache data a desktop app keeps in the system's per-user cache
    /// location. Never pre-ticked: clearing it can log the user out of the app.
    AppCache,
    /// A very big user file, or a sizeable download left unopened. It is
    /// irreplaceable, so it comes last and is never pre-ticked.
    LargeFile,
}

impl ClutterKind {
    /// Every clutter kind, in the order the picker and human output list
    /// them.
    pub const ALL: [Self; 4] = [
        Self::BuildArtifact,
        Self::ToolCache,
        Self::AppCache,
        Self::LargeFile,
    ];

    /// The glossary name, for human output.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::BuildArtifact => "build artifact",
            Self::ToolCache => "tool cache",
            Self::AppCache => "app cache",
            Self::LargeFile => "large file",
        }
    }

    /// Whether tools can recreate this clutter kind on demand. Only
    /// rebuildable clutter is ever pre-ticked.
    #[must_use]
    pub fn is_rebuildable(self) -> bool {
        match self {
            Self::BuildArtifact | Self::ToolCache | Self::AppCache => true,
            Self::LargeFile => false,
        }
    }

    /// Whether the picker's "a" (tick all) ticks this clutter kind. App
    /// caches and large files are ticked only by row number: clearing an app
    /// cache can log the user out, and a large file can't be rebuilt.
    #[must_use]
    pub fn ticked_by_all(self) -> bool {
        matches!(self, Self::BuildArtifact | Self::ToolCache)
    }

    /// Whether this clutter kind is a cache (tool cache or app cache), found
    /// at a known location rather than by walking the scan roots.
    #[must_use]
    pub fn is_cache(self) -> bool {
        matches!(self, Self::ToolCache | Self::AppCache)
    }

    /// The heading of this clutter kind's group in the picker.
    #[must_use]
    pub fn group_title(self) -> &'static str {
        match self {
            Self::BuildArtifact => "Build artifacts",
            Self::ToolCache => "Tool caches",
            Self::AppCache => "App caches, clearing one may log you out of its app",
            Self::LargeFile => "Large files, not rebuildable",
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
    /// Names of its owner (tool caches and app caches only). Empty when it has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub owners: Vec<String>,
    /// Whether its owner was running at scan time. An in-use candidate can't
    /// be ticked or trashed.
    pub in_use: bool,
    /// Why it is never pre-ticked although its clutter kind usually is
    /// (Xcode's `DerivedData`), or `None`. Like an app cache, it is ticked only
    /// by hand.
    #[serde(skip)]
    pub never_pre_ticked: Option<&'static str>,
}

impl Candidate {
    /// Whether the picker's "a" (tick all) ticks this candidate: its clutter
    /// kind's rule, unless it is never pre-ticked.
    #[must_use]
    pub fn ticked_by_all(&self) -> bool {
        self.clutter_kind.ticked_by_all() && self.never_pre_ticked.is_none()
    }
}

/// Everything one scan found.
#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    /// Candidates, largest reclaimable size first.
    pub candidates: Vec<Candidate>,
    /// Folders the scan couldn't read and skipped.
    pub unreadable: usize,
    /// Denied folders: skipped folders the OS refused to let the scan read
    /// (macOS privacy protection, `EPERM`), as opposed to ones whose own
    /// permissions shut the user out (`EACCES`). They count in
    /// [`ScanReport::unreadable`] too.
    pub denied: Vec<PathBuf>,
    /// App caches left out for being smaller than `app_cache_min`.
    pub hidden_app_caches: HiddenAppCaches,
}

/// App caches the scan left out for being small (see
/// `app_cache::hide_small`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HiddenAppCaches {
    /// How many were hidden.
    pub count: usize,
    /// Their reclaimable sizes added up.
    pub reclaimable_size: u64,
    /// The minimum they fell below.
    pub min: u64,
}

impl HiddenAppCaches {
    /// Adds `other`'s hidden app caches to these.
    pub fn add(&mut self, other: Self) {
        if other.count > 0 {
            self.count += other.count;
            self.reclaimable_size += other.reclaimable_size;
            self.min = other.min;
        }
    }
}

impl ScanReport {
    /// Records `dir` as skipped because reading it failed with `error`.
    pub(crate) fn skip(&mut self, dir: &Path, error: &io::Error) {
        self.unreadable += 1;
        if is_os_refusal(error) {
            self.denied.push(dir.to_path_buf());
        }
    }

    /// Adds what measuring a candidate couldn't read.
    pub(crate) fn add_skipped(&mut self, measured: reclaimable::Measurement) {
        self.unreadable += measured.unreadable;
        self.denied.extend(measured.denied);
    }

    /// Adds `part`'s candidates, unreadable count, and denied folders (from
    /// another thread or scan root), then sorts candidates largest first and
    /// denied folders by path, so the result doesn't depend on the order
    /// parts arrive in.
    pub(crate) fn absorb(&mut self, part: Self) {
        self.candidates.extend(part.candidates);
        self.unreadable += part.unreadable;
        self.denied.extend(part.denied);
        sort_largest_first(&mut self.candidates);
        self.denied.sort();
    }

    /// Drops build artifacts and large files inside any of `folders` (tool
    /// caches and app caches), so no space is counted twice and nothing
    /// inside an in-use cache is picked.
    pub fn drop_inside_caches(&mut self, folders: &[PathBuf]) {
        self.candidates.retain(|c| {
            c.clutter_kind.is_cache() || !folders.iter().any(|f| c.path.starts_with(f))
        });
    }

    /// Adds `other`'s candidates and unreadable count, keeping largest first.
    /// A candidate whose path is already listed (a file that is both large
    /// and an unopened download) is listed once.
    pub fn merge(&mut self, other: Self) {
        for candidate in other.candidates {
            if !self.candidates.iter().any(|c| c.path == candidate.path) {
                self.candidates.push(candidate);
            }
        }
        self.unreadable += other.unreadable;
        self.denied.extend(other.denied);
        self.hidden_app_caches.add(other.hidden_app_caches);
        self.denied.sort();
        self.denied.dedup();
        sort_largest_first(&mut self.candidates);
    }

    /// Sum of every candidate's reclaimable size.
    #[must_use]
    pub fn total_reclaimable_size(&self) -> u64 {
        total_reclaimable_size(&self.candidates)
    }
}

/// `EPERM`, which macOS returns when privacy protection (Full Disk Access,
/// the Desktop and Documents prompts) refuses a read. A folder whose own
/// permissions shut the user out fails with `EACCES` instead.
const EPERM: i32 = 1;

/// Whether `error` is the OS refusing access (`EPERM`) rather than the
/// folder's own permissions or anything else.
pub(crate) fn is_os_refusal(error: &io::Error) -> bool {
    error.raw_os_error() == Some(EPERM)
}

/// Sum of the reclaimable sizes of `candidates`.
pub(crate) fn total_reclaimable_size(candidates: &[Candidate]) -> u64 {
    candidates.iter().map(|c| c.reclaimable_size).sum()
}

/// Build-artifact folder names and the markers that make them count. Any one
/// marker beside the folder is enough. A marker starting with `*` matches any
/// file whose name ends with the rest (`*.tf`).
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
    (".dart_tool", &["pubspec.yaml"]),
    (".svelte-kit", &["package.json"]),
    (".nuxt", &["package.json"]),
    (".turbo", &["package.json"]),
    (".parcel-cache", &["package.json"]),
    (".terraform", &["*.tf"]),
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
        .any(|marker| marker_beside(parent, marker))
}

/// Whether `marker` sits in `parent` as a file: that exact name, or for a
/// `*` marker any file whose name ends with the rest.
fn marker_beside(parent: &Path, marker: &str) -> bool {
    let Some(suffix) = marker.strip_prefix('*') else {
        return parent.join(marker).is_file();
    };
    fs::read_dir(parent).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.len() > suffix.len() && name.ends_with(suffix) && e.path().is_file()
        })
    })
}

/// Scans every root in `scan_roots` and merges the results, largest first.
/// With `large_file_min`, files of at least that reclaimable size are large
/// files.
///
/// A root that sits inside another root is skipped, so no candidate is listed
/// twice. Roots should be canonical paths.
#[must_use]
pub fn scan_all(
    scan_roots: &[PathBuf],
    excludes: &Excludes,
    large_file_min: Option<u64>,
) -> ScanReport {
    let mut report = ScanReport::default();
    for (i, root) in scan_roots.iter().enumerate() {
        let inside_another = scan_roots
            .iter()
            .enumerate()
            .any(|(j, other)| root.starts_with(other) && (root != other || j < i));
        if inside_another {
            continue;
        }
        report.absorb(walk(root, excludes, large_file_min));
    }
    report
}

/// Walks `scan_root` and returns every build artifact under it, largest first.
///
/// Never follows symlinks, never enters an exclude (a scan root inside one finds
/// nothing), and never descends into a build artifact, so nested ones aren't
/// listed twice. Changes nothing on disk.
#[must_use]
pub fn scan(scan_root: &Path, excludes: &Excludes) -> ScanReport {
    walk(scan_root, excludes, None)
}

/// [`scan`], plus files of at least `large_file_min` reclaimable size as
/// large files. A file inside a build artifact is never a large file.
fn walk(scan_root: &Path, excludes: &Excludes, large_file_min: Option<u64>) -> ScanReport {
    progress::phase(&Phase::Scanning(scan_root.to_path_buf()));
    let mut artifacts = Vec::new();
    let mut report = walk_tree(scan_root, excludes, |found, report| match found {
        Found::BuildArtifact(path) => report.candidates.push(Candidate {
            clutter_kind: ClutterKind::BuildArtifact,
            path,
            reclaimable_size: 0,
            owners: Vec::new(),
            in_use: false,
            never_pre_ticked: None,
        }),
        Found::File(entry) => {
            if let Some(min) = large_file_min
                && let Some(candidate) = large_file::large_file(entry, min)
            {
                report.candidates.push(candidate);
            }
        }
    });
    // Measure every build artifact at once, after the walk, so a big one
    // gets every thread rather than the one that found it.
    for candidate in &report.candidates {
        if candidate.clutter_kind == ClutterKind::BuildArtifact {
            artifacts.push(candidate.path.clone());
        }
    }
    let mut sizes = artifacts.iter().zip(reclaimable::measure_all(&artifacts));
    let mut skipped = ScanReport::default();
    for candidate in &mut report.candidates {
        if candidate.clutter_kind == ClutterKind::BuildArtifact
            && let Some((_, measured)) = sizes.next()
        {
            candidate.reclaimable_size = measured.reclaimable_size;
            skipped.add_skipped(measured);
        }
    }
    report.absorb(skipped);
    report
}

/// What [`walk_tree`] hands its visitor.
pub(crate) enum Found<'a> {
    /// A build artifact folder. The walk doesn't enter it.
    BuildArtifact(PathBuf),
    /// A regular file (never a symlink) outside every exclude.
    File(&'a fs::DirEntry),
}

/// Walks `root` and hands each build artifact and regular file to `visit`,
/// which fills the report. Returns the report, largest first, with the
/// denied folders sorted.
///
/// Reads folders on the scan's threads (see `pool`), each filling its own
/// report, merged at the end, so `visit` runs on several threads at once.
/// Never follows symlinks, never enters an exclude or a build artifact, and
/// changes nothing on disk. A missing `root` finds nothing; any other folder
/// that can't be read counts as unreadable.
pub(crate) fn walk_tree(
    root: &Path,
    excludes: &Excludes,
    visit: impl Fn(Found<'_>, &mut ScanReport) + Sync,
) -> ScanReport {
    let mut report = ScanReport::default();
    if excludes.covers(root) {
        return report;
    }
    let parts = pool::run(
        pool::threads(),
        vec![root.to_path_buf()],
        ScanReport::default,
        |dir: PathBuf, report, more| {
            progress::folder(&dir);
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) if dir == root && e.kind() == io::ErrorKind::NotFound => return,
                Err(e) => {
                    report.skip(&dir, &e);
                    return;
                }
            };
            for entry in entries.flatten() {
                // DirEntry::file_type does not follow symlinks.
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if !file_type.is_file() && !file_type.is_dir() {
                    continue;
                }
                let path = entry.path();
                if excludes.contains(&path) {
                    continue;
                }
                if file_type.is_file() {
                    visit(Found::File(&entry), report);
                } else if is_build_artifact(&path) {
                    visit(Found::BuildArtifact(path), report);
                } else {
                    more.push(path);
                }
            }
        },
    );
    for part in parts {
        report.absorb(part);
    }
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
