//! Docker prune: the one thing the tool frees for good instead of trashing
//! (ADR 0004). Docker manages its own disk image, so the space comes back
//! only through Docker's own commands. It lists what `docker builder prune
//! -af && docker image prune -f` would delete, the build cache and dangling
//! images, and deletes the ones the user picks. Containers, networks, tagged
//! images, and volumes, which can hold data that is stored nowhere else, are
//! never listed or touched.
//!
//! A builder that runs in its own container (`docker buildx create`) keeps
//! its own build cache, which `docker builder prune` doesn't reach. Its
//! entries are listed too, but only the picker deletes them.
//!
//! These `docker` commands only read: `docker system df -v` lists the items,
//! `docker ps` finds the other builders, and `buildctl du` in each lists its
//! entries. These delete, after the user's explicit consent, and only the
//! picked items' IDs: `docker builder prune`, `buildctl prune` in another
//! builder, and `docker image rm`. `docker` is found on `PATH`, so tests put
//! a fake one first.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde::Deserialize;

/// Why there is no list of Docker items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoDockerList {
    /// `docker` isn't installed, or its daemon doesn't answer.
    NotRunning,
    /// Docker answered with something other than its usual list.
    Unreadable,
}

impl NoDockerList {
    /// The line for the user outside the picker.
    #[must_use]
    pub fn note(self) -> &'static str {
        match self {
            Self::NotRunning => {
                "Docker isn't running, so there's nothing to prune; start Docker Desktop to prune it."
            }
            Self::Unreadable => "Couldn't read Docker's list of build cache and images.",
        }
    }

    /// A few words for the picker's Docker header.
    #[must_use]
    pub fn short(self) -> &'static str {
        match self {
            Self::NotRunning => "Docker isn't running",
            Self::Unreadable => "couldn't read Docker's list",
        }
    }
}

/// The start of a build step's description that only says how it ran.
const EXEC_PREFIXES: [&str; 2] = ["mount / from exec /bin/sh -c ", "mount / from exec "];

/// How the container of every builder that `docker buildx` made is named.
const BUILDER_PREFIX: &str = "buildx_buildkit_";

/// One thing a Docker prune can delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerItem {
    /// Docker's ID for it.
    pub id: String,
    /// What it is.
    pub kind: DockerItemKind,
    /// What the picker calls it: the build step, or the image's short ID.
    pub name: String,
    /// Bytes that only this item holds; 0 for build cache an image shares.
    pub reclaimable_size: u64,
    /// When it was last used or made, as Docker says it ("2 days ago").
    pub age: String,
}

/// What a [`DockerItem`] is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockerItemKind {
    /// One step's build cache.
    BuildCache {
        /// The IDs of the steps it builds on. Docker keeps a step for as
        /// long as a step built on it is there.
        parents: Vec<String>,
        /// Whether an image holds the same data, so deleting the cache
        /// alone frees nothing.
        shared: bool,
        /// The container of the builder that holds it, or `None` for
        /// Docker's own builder.
        builder: Option<String>,
    },
    /// An image with no tag that no container uses.
    DanglingImage,
}

impl DockerItem {
    /// Whether `self` is build cache made on top of `other`.
    #[must_use]
    pub fn builds_on(&self, other: &Self) -> bool {
        matches!(&self.kind, DockerItemKind::BuildCache { parents, .. } if parents.contains(&other.id))
            && self.other_builder() == other.other_builder()
    }

    /// The container of the builder that holds it, when that isn't Docker's
    /// own builder.
    #[must_use]
    pub fn other_builder(&self) -> Option<&str> {
        match &self.kind {
            DockerItemKind::BuildCache { builder, .. } => builder.as_deref(),
            DockerItemKind::DanglingImage => None,
        }
    }

    /// Whether `self` and `other` are the same thing in Docker, listed at
    /// different times.
    fn is_same(&self, other: &Self) -> bool {
        self.id == other.id && self.other_builder() == other.other_builder()
    }

    /// What it is and how old, for the Details box: "build cache, last used
    /// 2 days ago".
    #[must_use]
    pub fn about(&self) -> String {
        let (what, when) = match self.kind {
            DockerItemKind::BuildCache { .. } => ("build cache", "last used"),
            DockerItemKind::DanglingImage => ("dangling image", "created"),
        };
        let what = self.other_builder().map_or_else(
            || what.to_owned(),
            |builder| format!("{what} in builder {}", builder_name(builder)),
        );
        if self.age.is_empty() {
            what
        } else {
            format!("{what}, {when} {}", self.age)
        }
    }
}

/// `docker system df -v --format '{{json .}}'`, the parts a prune can touch.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Df {
    images: Option<Vec<DfImage>>,
    build_cache: Option<Vec<DfCache>>,
}

/// An image in [`Df`].
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DfImage {
    #[serde(rename = "ID")]
    id: String,
    repository: String,
    tag: String,
    containers: String,
    unique_size: String,
    #[serde(default)]
    created_since: String,
}

/// A build cache entry in [`Df`].
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DfCache {
    #[serde(rename = "ID")]
    id: String,
    /// The IDs of the entries it builds on, separated by commas.
    #[serde(default)]
    parent: String,
    #[serde(default)]
    description: String,
    in_use: String,
    shared: String,
    size: String,
    #[serde(default)]
    last_used_since: String,
}

/// What a prune can delete, from `docker system df -v` output: build cache
/// that isn't in use, and images with no tag and no container. `None` when
/// the output isn't Docker's list.
#[must_use]
pub fn parse_items(df_output: &str) -> Option<Vec<DockerItem>> {
    let df: Df = serde_json::from_str(df_output).ok()?;
    let cache = df
        .build_cache
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.in_use != "true")
        .map(|c| {
            let shared = c.shared == "true";
            DockerItem {
                name: step_name(&c.description, &c.id),
                kind: DockerItemKind::BuildCache {
                    parents: c
                        .parent
                        .split(',')
                        .map(|p| p.trim().to_owned())
                        .filter(|p| !p.is_empty())
                        .collect(),
                    shared,
                    builder: None,
                },
                reclaimable_size: if shared {
                    0
                } else {
                    parse_size(&c.size).unwrap_or(0)
                },
                age: c.last_used_since,
                id: c.id,
            }
        });
    let images = df
        .images
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.repository == "<none>" && i.tag == "<none>" && i.containers == "0")
        .map(|i| DockerItem {
            name: format!("untagged image {}", short_id(&i.id)),
            kind: DockerItemKind::DanglingImage,
            reclaimable_size: parse_size(&i.unique_size).unwrap_or(0),
            age: i.created_since,
            id: i.id,
        });
    // IDs go into a filter pattern, so take only ones that are plain.
    Some(
        cache
            .chain(images)
            .filter(|item| is_plain_id(&item.id))
            .collect(),
    )
}

/// An entry in `buildctl du --format '{{json .}}'`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DuEntry {
    id: String,
    in_use: bool,
    size: u64,
    #[serde(default)]
    shared: bool,
    #[serde(default)]
    parents: Option<Vec<String>>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    last_used_at: Option<String>,
}

/// The unused build cache in the builder container `builder`, from its
/// `buildctl du` output, as of `now`. `None` when the output isn't its list.
#[must_use]
fn parse_builder_items(du_output: &str, builder: &str, now: SystemTime) -> Option<Vec<DockerItem>> {
    // An empty cache is `null`.
    let entries: Option<Vec<DuEntry>> = serde_json::from_str(du_output).ok()?;
    Some(
        entries
            .unwrap_or_default()
            .into_iter()
            .filter(|e| !e.in_use && is_plain_id(&e.id))
            .map(|e| DockerItem {
                name: step_name(&e.description, &e.id),
                kind: DockerItemKind::BuildCache {
                    parents: e.parents.unwrap_or_default(),
                    shared: e.shared,
                    builder: Some(builder.to_owned()),
                },
                reclaimable_size: if e.shared { 0 } else { e.size },
                age: e
                    .last_used_at
                    .and_then(|t| humantime::parse_rfc3339(&t).ok())
                    .map_or_default(|t| ago(now.duration_since(t).unwrap_or_default())),
                id: e.id,
            })
            .collect(),
    )
}

/// The builders' containers in `docker ps` output, one name per line.
fn builder_containers(ps_output: &str) -> Vec<String> {
    ps_output
        .lines()
        .map(str::trim)
        .filter(|name| {
            name.starts_with(BUILDER_PREFIX)
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        })
        .map(str::to_owned)
        .collect()
}

/// A builder's name, from its container's.
fn builder_name(container: &str) -> &str {
    container.strip_prefix(BUILDER_PREFIX).unwrap_or(container)
}

/// How long ago, in Docker's style: "3 days ago".
fn ago(elapsed: Duration) -> String {
    const HOUR: u64 = 60 * 60;
    const DAY: u64 = 24 * HOUR;
    let seconds = elapsed.as_secs();
    let (count, one, many) = match seconds {
        0..HOUR => return "less than an hour ago".to_owned(),
        HOUR..DAY => (seconds / HOUR, "hour", "hours"),
        _ if seconds < 14 * DAY => (seconds / DAY, "day", "days"),
        _ if seconds < 60 * DAY => (seconds / (7 * DAY), "week", "weeks"),
        _ => (seconds / (30 * DAY), "month", "months"),
    };
    format!("{count} {} ago", if count == 1 { one } else { many })
}

/// Whether `id` is only letters, digits, and the `:` of `sha256:`.
fn is_plain_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == ':')
}

/// The first 12 characters of an ID, without `sha256:`, as Docker shows it.
fn short_id(id: &str) -> String {
    id.trim_start_matches("sha256:").chars().take(12).collect()
}

/// A build step's name on one line: `RUN npm ci` for a command, otherwise
/// Docker's description, or its short ID when Docker gives none (the layers
/// of a base image).
fn step_name(description: &str, id: &str) -> String {
    let text = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return format!("base image layer {}", short_id(id));
    }
    EXEC_PREFIXES
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .map_or_else(|| text.clone(), |command| format!("RUN {command}"))
}

/// The items `clean --yes` deletes: all but the ones in other builders,
/// which only the picker deletes. That is what `docker builder prune -af &&
/// docker image prune -f` would.
#[must_use]
pub fn yes_items(items: &[DockerItem]) -> Vec<DockerItem> {
    items
        .iter()
        .filter(|item| item.other_builder().is_none())
        .cloned()
        .collect()
}

/// The dry run's lines: each item `clean --yes` would delete, largest first,
/// how to run it, and what it leaves out.
#[must_use]
pub fn render_would_prune(items: &[DockerItem]) -> String {
    let mut out = render_yes_items(&yes_items(items));
    let mut left_out: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    for item in items {
        if let Some(builder) = item.other_builder() {
            let sizes = left_out.entry(builder_name(builder)).or_default();
            sizes.push(item.reclaimable_size);
        }
    }
    for (builder, sizes) in left_out {
        let _ = writeln!(
            out,
            "Left out {}, {}, in the separate builder {builder}: only the picker deletes them.",
            count(sizes.len()),
            crate::report::human_size(sizes.iter().sum())
        );
    }
    out
}

/// The part of [`render_would_prune`] about the items `--yes` deletes.
fn render_yes_items(items: &[DockerItem]) -> String {
    if items.is_empty() {
        return "Docker has no build cache or dangling images to prune.\n".to_owned();
    }
    let mut items: Vec<&DockerItem> = items.iter().collect();
    items.sort_by(|a, b| {
        b.reclaimable_size
            .cmp(&a.reclaimable_size)
            .then(a.name.cmp(&b.name))
    });
    let mut out = String::new();
    for item in &items {
        let _ = writeln!(
            out,
            "{:>10}  {} ({})",
            crate::report::human_size(item.reclaimable_size),
            item.name,
            item.about()
        );
    }
    let _ = writeln!(
        out,
        "Docker prune would delete {}, {} reclaimable (never containers or volumes). \
         Pick some in the picker, or `disk-cleanup clean --yes` deletes them all. It can't be undone.",
        count(items.len()),
        crate::report::human_size(items.iter().map(|i| i.reclaimable_size).sum()),
    );
    out
}

/// "1 Docker item", "3 Docker items".
#[must_use]
pub fn count(items: usize) -> String {
    crate::report::plural(items, "Docker item", "Docker items")
}

/// The lines after a prune: what Docker freed, and how many items it kept.
#[must_use]
pub fn render_pruned(pruned: &Pruned) -> String {
    let mut out = format!(
        "Docker freed {}. Docker Desktop's disk image can take a while to shrink on disk.\n",
        crate::report::human_size(pruned.freed)
    );
    if pruned.kept > 0 {
        let _ = writeln!(
            out,
            "Docker kept {}: something still uses {}.",
            count(pruned.kept),
            if pruned.kept == 1 { "it" } else { "them" }
        );
    }
    out
}

/// A size as Docker prints it (`0B`, `4.096kB`, `1.485GB`), in bytes.
/// Docker counts in powers of 1000.
#[must_use]
pub fn parse_size(text: &str) -> Option<u64> {
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().ok()?;
    let scale: f64 = match unit.trim().to_ascii_lowercase().as_str() {
        "b" | "" => 1.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        "tb" => 1e12,
        _ => return None,
    };
    // A size Docker prints is never negative and far below u64::MAX.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a rounded, non-negative size well inside u64"
    )]
    let bytes = (number * scale).round() as u64;
    Some(bytes)
}

/// Asks Docker what a prune can delete, in its own builder and in the other
/// running ones. It only reads. A builder that doesn't answer is left out.
///
/// # Errors
///
/// When `docker` isn't on `PATH`, its daemon doesn't answer, or its answer
/// can't be read.
pub fn list_items() -> Result<Vec<DockerItem>, NoDockerList> {
    let df =
        read(&["system", "df", "-v", "--format", "{{json .}}"]).ok_or(NoDockerList::NotRunning)?;
    let mut items = parse_items(&df).ok_or(NoDockerList::Unreadable)?;
    let filter = format!("name=^/?{BUILDER_PREFIX}");
    let ps = read(&["ps", "--filter", &filter, "--format", "{{.Names}}"]).unwrap_or_default();
    for builder in builder_containers(&ps) {
        let du = read(&["exec", &builder, "buildctl", "du", "--format", "{{json .}}"]);
        items.extend(
            du.and_then(|du| parse_builder_items(&du, &builder, SystemTime::now()))
                .unwrap_or_default(),
        );
    }
    Ok(items)
}

/// What a `docker` command that only reads prints, or `None` when it fails.
fn read(args: &[&str]) -> Option<String> {
    let out = Command::new("docker").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What a prune did.
#[derive(Debug, Default)]
pub struct Pruned {
    /// The bytes it freed: what the items held before, less what is left.
    pub freed: u64,
    /// How many picked items are still there although no command failed.
    pub kept: usize,
    /// Why it stopped, when a command failed. `freed` still counts what the
    /// commands before it freed.
    pub failed: Option<String>,
}

/// Deletes `picked` for good: the build cache, then the images. Lists
/// Docker's items again first and leaves out any that are no longer there to
/// prune, such as an image that got a tag or a container since. The first
/// failure stops it.
#[must_use]
pub fn prune(picked: &[DockerItem]) -> Pruned {
    let failed = |why: &str| Pruned {
        failed: Some(why.to_owned()),
        ..Pruned::default()
    };
    let before = match list_items() {
        Ok(items) => items,
        Err(why) => return failed(why.note()),
    };
    let is_picked = |item: &&DockerItem| picked.iter().any(|p| p.is_same(item));
    let (images, cache): (Vec<&DockerItem>, Vec<&DockerItem>) = before
        .iter()
        .filter(is_picked)
        .partition(|item| item.kind == DockerItemKind::DanglingImage);
    let error = delete_build_cache(&cache)
        .and_then(|()| delete_images(&images))
        .err();
    let after = match list_items() {
        Ok(items) => items,
        Err(why) => return failed(error.as_deref().unwrap_or(why.note())),
    };
    let held = |items: &[DockerItem]| items.iter().map(|i| i.reclaimable_size).sum::<u64>();
    Pruned {
        freed: held(&before).saturating_sub(held(&after)),
        kept: if error.is_none() {
            after.iter().filter(is_picked).count()
        } else {
            0
        },
        failed: error,
    }
}

/// Deletes these build cache entries, and no others, each in the builder
/// that holds it: Docker's own first. `--all` only lets the filter match
/// every type of entry.
fn delete_build_cache(cache: &[&DockerItem]) -> Result<(), String> {
    let mut by_builder: BTreeMap<Option<&str>, Vec<&str>> = BTreeMap::new();
    for item in cache {
        let ids = by_builder.entry(item.other_builder()).or_default();
        ids.push(&item.id);
    }
    for (builder, ids) in by_builder {
        let filter = format!("id~=^({})$", ids.join("|"));
        match builder {
            None => run(&["builder", "prune", "--all", "--force", "--filter", &filter])?,
            Some(builder) => run(&[
                "exec", builder, "buildctl", "prune", "--all", "--filter", &filter,
            ])?,
        }
    }
    Ok(())
}

/// Deletes these images. Without `--force`, so Docker refuses one that a
/// container uses.
fn delete_images(images: &[&DockerItem]) -> Result<(), String> {
    if images.is_empty() {
        return Ok(());
    }
    let mut args = vec!["image", "rm"];
    args.extend(images.iter().map(|i| i.id.as_str()));
    run(&args)
}

/// Runs one `docker` command, or returns Docker's message when it fails.
fn run(args: &[&str]) -> Result<(), String> {
    let out = Command::new("docker")
        .args(args)
        .output()
        .map_err(|e| format!("can't run docker: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    Err(if why.is_empty() {
        format!("docker {} {} failed ({})", args[0], args[1], out.status)
    } else {
        why
    })
}

/// Four items for the picker's tests: a base layer an image shares, a step
/// built on it, a step built on that one, and a dangling image.
#[cfg(test)]
pub(crate) fn sample_items() -> Vec<DockerItem> {
    let cache = |id: &str, name: &str, size, parent: &str, shared| DockerItem {
        id: id.to_owned(),
        kind: DockerItemKind::BuildCache {
            parents: vec![parent.to_owned()],
            shared,
            builder: None,
        },
        name: name.to_owned(),
        reclaimable_size: size,
        age: "2 days ago".to_owned(),
    };
    vec![
        cache("base", "base image layer base", 0, "", true),
        cache("deps", "RUN npm ci", 6_000_000, "base", false),
        cache("copy", "[4/5] COPY . /app", 40_000, "deps", false),
        DockerItem {
            id: "sha256:0123456789ab".to_owned(),
            kind: DockerItemKind::DanglingImage,
            name: "untagged image 0123456789ab".to_owned(),
            reclaimable_size: 2_000_000,
            age: "3 weeks ago".to_owned(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trimmed from Docker 29's real output: a step and the step built on
    /// it, a base layer an image shares, an entry in use, a tagged image, a
    /// dangling one, and a dangling one with a container.
    const DF: &str = r#"{"BuildCache":[
{"ID":"aaa","Parent":"base","Description":"mount / from exec /bin/sh -c npm ci \u0026\u0026\n  npm run build","InUse":"false","Shared":"false","Size":"6.01MB","LastUsedSince":"2 days ago"},
{"ID":"bbb","Parent":"aaa, ccc","Description":"[2/4] COPY a.txt /a.txt","InUse":"false","Shared":"false","Size":"8.3kB","LastUsedSince":""},
{"ID":"base","Parent":"","Description":"","InUse":"false","Shared":"true","Size":"30.3MB","LastUsedSince":"2 days ago"},
{"ID":"busy","Parent":"","Description":"local source for context","InUse":"true","Shared":"false","Size":"4kB","LastUsedSince":"now"}],
"Containers":[{"ID":"c1"}],"Volumes":[{"Name":"db","Size":"9GB"}],
"Images":[
{"ID":"sha256:0123456789abcdef","Repository":"<none>","Tag":"<none>","Containers":"0","UniqueSize":"1.2GB","CreatedSince":"3 weeks ago"},
{"ID":"sha256:feed","Repository":"<none>","Tag":"<none>","Containers":"1","UniqueSize":"5MB","CreatedSince":"3 weeks ago"},
{"ID":"sha256:beef","Repository":"python","Tag":"3.13-slim","Containers":"0","UniqueSize":"204.1MB","CreatedSince":"9 days ago"},
{"ID":"sha256:cafe","Repository":"python","Tag":"<none>","Containers":"0","UniqueSize":"204.1MB","CreatedSince":"9 days ago"}]}"#;

    #[test]
    fn parses_docker_sizes_in_powers_of_1000() {
        assert_eq!(parse_size("0B"), Some(0));
        assert_eq!(parse_size("4.096kB"), Some(4096));
        assert_eq!(parse_size("1.485GB"), Some(1_485_000_000));
        assert_eq!(parse_size("12MB"), Some(12_000_000));
        assert_eq!(parse_size("2TB"), Some(2_000_000_000_000));
        assert_eq!(parse_size("N/A"), None);
        assert_eq!(parse_size("3PB"), None);
    }

    #[test]
    fn lists_unused_build_cache_and_dangling_images_only() {
        let items = parse_items(DF).unwrap();
        let shown: Vec<(&str, u64)> = items
            .iter()
            .map(|i| (i.name.as_str(), i.reclaimable_size))
            .collect();
        assert_eq!(
            shown,
            [
                ("RUN npm ci && npm run build", 6_010_000),
                ("[2/4] COPY a.txt /a.txt", 8_300),
                // An image holds it too, so it frees nothing by itself.
                ("base image layer base", 0),
                ("untagged image 0123456789ab", 1_200_000_000),
            ]
        );
        assert_eq!(items[0].about(), "build cache, last used 2 days ago");
        assert_eq!(items[1].about(), "build cache");
        assert_eq!(items[3].about(), "dangling image, created 3 weeks ago");
    }

    #[test]
    fn knows_which_step_builds_on_which() {
        let items = parse_items(DF).unwrap();
        assert!(items[1].builds_on(&items[0]));
        assert!(items[0].builds_on(&items[2]));
        assert!(!items[0].builds_on(&items[1]));
        assert!(!items[3].builds_on(&items[0]));
    }

    /// `BuildKit` 0.33's real `buildctl du` output, trimmed: a step, the step
    /// built on it, and an entry in use.
    const DU: &str = r#"[
{"id":"aaa","inUse":false,"size":628710000,"lastUsedAt":"2026-10-11T12:57:51.624230585Z","parents":null,"description":"pulled from docker.io/library/python:3.13","shared":false},
{"id":"bbb","inUse":false,"size":20480,"lastUsedAt":"2026-12-28T12:57:51Z","parents":["aaa"],"description":"[stage-0 5/5] COPY handler.py /var/task/","shared":false},
{"id":"busy","inUse":true,"size":1,"description":"","shared":false}]"#;

    fn builder_items() -> Vec<DockerItem> {
        let now = humantime::parse_rfc3339("2026-12-29T13:00:00Z").unwrap();
        parse_builder_items(DU, "buildx_buildkit_ci0", now).unwrap()
    }

    #[test]
    fn lists_the_unused_build_cache_of_another_builder() {
        let items = builder_items();
        let shown: Vec<(&str, u64, String)> = items
            .iter()
            .map(|i| (i.name.as_str(), i.reclaimable_size, i.about()))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "pulled from docker.io/library/python:3.13",
                    628_710_000,
                    "build cache in builder ci0, last used 2 months ago".to_owned()
                ),
                (
                    "[stage-0 5/5] COPY handler.py /var/task/",
                    20_480,
                    "build cache in builder ci0, last used 1 day ago".to_owned()
                ),
            ]
        );
        assert!(items[1].builds_on(&items[0]));
        let now = SystemTime::now();
        assert_eq!(parse_builder_items("null", "b", now), Some(Vec::new()));
        assert_eq!(parse_builder_items("error", "b", now), None);
    }

    #[test]
    fn the_same_id_in_two_builders_is_two_items() {
        let own = parse_items(DF).unwrap();
        let other = builder_items();
        assert_eq!(own[0].id, other[0].id);
        assert!(!own[0].is_same(&other[0]));
        assert!(!own[1].builds_on(&other[0]));
        assert!(!other[1].builds_on(&own[0]));
    }

    #[test]
    fn yes_leaves_other_builders_to_the_picker() {
        let mut items = parse_items(DF).unwrap();
        let own = items.clone();
        items.extend(builder_items());
        assert_eq!(yes_items(&items), own);
        let text = render_would_prune(&items);
        assert!(
            text.contains("would delete 4 Docker items, 1.2 GB"),
            "{text}"
        );
        assert!(
            text.contains("Left out 2 Docker items, 628.7 MB, in the separate builder ci0"),
            "{text}"
        );
        assert!(!text.contains("handler.py"), "{text}");
    }

    #[test]
    fn only_builders_containers_are_asked() {
        assert_eq!(
            builder_containers(
                "buildx_buildkit_ci0\nmy_buildx_buildkit_x\nbuildx_buildkit_a b\n\n"
            ),
            ["buildx_buildkit_ci0"]
        );
    }

    #[test]
    fn ago_counts_in_the_largest_fitting_unit() {
        let hours = |h: u64| ago(Duration::from_secs(h * 60 * 60));
        assert_eq!(hours(0), "less than an hour ago");
        assert_eq!(hours(1), "1 hour ago");
        assert_eq!(hours(24 * 13), "13 days ago");
        assert_eq!(hours(24 * 14), "2 weeks ago");
        assert_eq!(hours(24 * 79), "2 months ago");
    }

    #[test]
    fn output_that_isnt_dockers_list_is_no_list() {
        assert_eq!(parse_items("not json"), None);
        assert_eq!(
            parse_items(r#"{"Images":null,"BuildCache":null}"#),
            Some(Vec::new())
        );
    }

    #[test]
    fn an_id_that_isnt_plain_is_left_out() {
        let df = DF.replace(r#""ID":"aaa""#, r#""ID":".*""#);
        let items = parse_items(&df).unwrap();
        assert!(items.iter().all(|i| i.id != ".*"));
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn the_dry_run_lists_each_item_largest_first() {
        let text = render_would_prune(&parse_items(DF).unwrap());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0].trim_start(),
            "1.2 GB  untagged image 0123456789ab (dangling image, created 3 weeks ago)"
        );
        assert!(
            lines[4].contains("would delete 4 Docker items, 1.2 GB"),
            "{text}"
        );
        assert!(lines[4].contains("clean --yes"), "{text}");
        assert!(render_would_prune(&[]).contains("no build cache"));
    }

    #[test]
    fn the_report_says_what_was_freed_and_kept() {
        let mut pruned = Pruned {
            freed: 2_000,
            ..Pruned::default()
        };
        assert!(render_pruned(&pruned).starts_with("Docker freed 2.0 kB."));
        assert!(!render_pruned(&pruned).contains("kept"));
        pruned.kept = 1;
        assert!(
            render_pruned(&pruned).contains("Docker kept 1 Docker item: something still uses it.")
        );
    }
}
