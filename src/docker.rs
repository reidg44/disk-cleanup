//! Docker prune: the one thing the tool frees for good instead of trashing
//! (ADR 0004). Docker manages its own disk image, so the space comes back
//! only through Docker's own commands. It lists what `docker builder prune
//! -af && docker image prune -f` would delete, the build cache and dangling
//! images, and deletes the ones the user picks. Containers, networks, tagged
//! images, and volumes, which can hold data that is stored nowhere else, are
//! never listed or touched.
//!
//! Only three `docker` commands ever run: `docker system df -v` to list the
//! items, and, after the user's explicit consent, `docker builder prune` and
//! `docker image rm`, each given the picked items' IDs. `docker` is found on
//! `PATH`, so tests put a fake one first.

use std::fmt::Write as _;
use std::process::Command;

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
    },
    /// An image with no tag that no container uses.
    DanglingImage,
}

impl DockerItem {
    /// Whether `self` is build cache made on top of `other`.
    #[must_use]
    pub fn builds_on(&self, other: &Self) -> bool {
        matches!(&self.kind, DockerItemKind::BuildCache { parents, .. } if parents.contains(&other.id))
    }

    /// What it is and how old, for the Details box: "build cache, last used
    /// 2 days ago".
    #[must_use]
    pub fn about(&self) -> String {
        let (what, when) = match self.kind {
            DockerItemKind::BuildCache { .. } => ("build cache", "last used"),
            DockerItemKind::DanglingImage => ("dangling image", "created"),
        };
        if self.age.is_empty() {
            what.to_owned()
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

/// The dry run's lines: each item a prune would delete, largest first, and
/// how to run it.
#[must_use]
pub fn render_would_prune(items: &[DockerItem]) -> String {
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

/// Asks Docker what a prune can delete: runs `docker system df -v`, which
/// only reads.
///
/// # Errors
///
/// When `docker` isn't on `PATH`, its daemon doesn't answer, or its answer
/// can't be read.
pub fn list_items() -> Result<Vec<DockerItem>, NoDockerList> {
    let out = Command::new("docker")
        .args(["system", "df", "-v", "--format", "{{json .}}"])
        .output()
        .map_err(|_| NoDockerList::NotRunning)?;
    if !out.status.success() {
        return Err(NoDockerList::NotRunning);
    }
    parse_items(&String::from_utf8_lossy(&out.stdout)).ok_or(NoDockerList::Unreadable)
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
    let is_picked = |item: &&DockerItem| picked.iter().any(|p| p.id == item.id);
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

/// Deletes these build cache entries, and no others. `--all` only lets the
/// filter match every type of entry.
fn delete_build_cache(cache: &[&DockerItem]) -> Result<(), String> {
    if cache.is_empty() {
        return Ok(());
    }
    let ids: Vec<&str> = cache.iter().map(|c| c.id.as_str()).collect();
    let filter = format!("id~=^({})$", ids.join("|"));
    run(&["builder", "prune", "--all", "--force", "--filter", &filter])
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
