//! Docker prune: the one thing the tool frees for good instead of trashing
//! (ADR 0004). Docker manages its own disk image, so the space comes back
//! only through Docker's own prune commands. It prunes the build cache and
//! dangling images, and never containers, networks, tagged images, or
//! volumes, which can hold data that is stored nowhere else.
//!
//! Only three `docker` commands ever run: `docker system df` to read what
//! Docker could free, and, after the user's explicit consent, `docker
//! builder prune --all --force` then `docker image prune --force`. `docker`
//! is found on `PATH`, so tests put a fake one first.

use std::process::Command;

use serde::Deserialize;

/// What the Docker prune row shows in the picker, in place of a path: the
/// commands [`prune`] runs.
pub const DOCKER_PRUNE_NAME: &str = "docker builder prune -af && docker image prune -f";

/// The note when `docker` isn't installed or its daemon doesn't answer:
/// there is no Docker prune row.
pub const DOCKER_DOWN_NOTE: &str =
    "Docker isn't running, so there's nothing to prune; start Docker Desktop to prune it.";

/// The dry run's line: what a prune would free, and how to run it.
#[must_use]
pub fn would_free_line(size: u64) -> String {
    format!(
        "Docker prune would free up to {} (build cache, dangling images; never containers or volumes). \
         `disk-cleanup clean --yes` runs it, and it can't be undone.",
        crate::report::human_size(size)
    )
}

/// The line after a prune: what Docker freed.
#[must_use]
pub fn freed_line(freed: u64) -> String {
    format!(
        "Docker freed {}. Docker Desktop's disk image can take a while to shrink on disk.",
        crate::report::human_size(freed)
    )
}

/// The `docker system df` types that a prune frees. Containers and volumes
/// are left out on purpose.
const PRUNED_TYPES: [&str; 2] = ["Images", "Build Cache"];

/// One line of `docker system df --format '{{json .}}'`.
#[derive(Deserialize)]
struct DfLine {
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "Reclaimable")]
    reclaimable: String,
}

/// The most bytes a prune could free from the build cache and images, read
/// from `docker system df --format '{{json .}}'` output. It is an upper
/// bound: `df` counts every unused image, and a prune removes only dangling
/// ones. Containers and volumes don't count, and lines that don't parse are
/// skipped.
#[must_use]
pub fn reclaimable_size(df_output: &str) -> u64 {
    df_output
        .lines()
        .filter_map(|line| serde_json::from_str::<DfLine>(line).ok())
        .filter(|line| PRUNED_TYPES.contains(&line.kind.as_str()))
        .filter_map(|line| parse_size(line.reclaimable.split_whitespace().next()?))
        .sum()
}

/// The space a prune command says it freed, or `None` when it doesn't say.
/// `docker image prune` ends with "Total reclaimed space: 1.2GB"; `docker
/// builder prune` ends with "Total: 1.2GB" when buildx runs it.
#[must_use]
pub fn reclaimed_size(prune_output: &str) -> Option<u64> {
    prune_output
        .lines()
        .find_map(|line| {
            let line = line.trim();
            line.strip_prefix("Total reclaimed space:")
                .or_else(|| line.strip_prefix("Total:"))
        })
        .and_then(|size| parse_size(size.trim()))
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

/// Asks Docker what a prune would free: runs `docker system df`, which only
/// reads. `None` when `docker` isn't on `PATH` or its daemon doesn't answer.
#[must_use]
pub fn probe() -> Option<u64> {
    let out = Command::new("docker")
        .args(["system", "df", "--format", "{{json .}}"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| reclaimable_size(&String::from_utf8_lossy(&out.stdout)))
}

/// What a prune did.
#[derive(Debug)]
pub struct Pruned {
    /// The bytes Docker says it freed (0 when it doesn't say).
    pub freed: u64,
    /// Docker's message when a command failed. `freed` still counts the
    /// commands before it.
    pub failed: Option<String>,
}

/// Removes the whole build cache, then dangling images: `docker builder
/// prune --all --force && docker image prune --force`. The first failure
/// stops it.
#[must_use]
pub fn prune() -> Pruned {
    let mut freed = 0;
    for args in [
        &["builder", "prune", "--all", "--force"][..],
        // Never `--all` here: that removes tagged images too.
        &["image", "prune", "--force"],
    ] {
        match run_prune(args) {
            Ok(bytes) => freed += bytes,
            Err(why) => {
                return Pruned {
                    freed,
                    failed: Some(why),
                };
            }
        }
    }
    Pruned {
        freed,
        failed: None,
    }
}

/// Runs one prune command and returns what it says it freed (0 when it
/// doesn't say), or Docker's message when it fails.
fn run_prune(args: &[&str]) -> Result<u64, String> {
    let out = Command::new("docker")
        .args(args)
        .output()
        .map_err(|e| format!("can't run docker: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(if why.is_empty() {
            format!("docker {} failed ({})", args.join(" "), out.status)
        } else {
            why
        });
    }
    Ok(reclaimed_size(&String::from_utf8_lossy(&out.stdout)).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DF: &str = r#"{"Active":"3","Reclaimable":"1.2GB (40%)","Size":"3GB","TotalCount":"5","Type":"Images"}
{"Active":"2","Reclaimable":"4.096kB (6%)","Size":"65.54kB","TotalCount":"3","Type":"Containers"}
{"Active":"2","Reclaimable":"9.466GB (89%)","Size":"10.62GB","TotalCount":"32","Type":"Local Volumes"}
{"Active":"0","Reclaimable":"300MB","Size":"300MB","TotalCount":"4","Type":"Build Cache"}
"#;

    #[test]
    fn parses_docker_sizes_in_powers_of_1000() {
        assert_eq!(parse_size("0B"), Some(0));
        assert_eq!(parse_size("4.096kB"), Some(4096));
        assert_eq!(parse_size("1.485GB"), Some(1_485_000_000));
        assert_eq!(parse_size("12MB"), Some(12_000_000));
        assert_eq!(parse_size("2TB"), Some(2_000_000_000_000));
        assert_eq!(parse_size("lots"), None);
        assert_eq!(parse_size("3PB"), None);
    }

    #[test]
    fn reclaimable_size_counts_images_and_build_cache_never_containers_or_volumes() {
        assert_eq!(reclaimable_size(DF), 1_200_000_000 + 300_000_000);
    }

    #[test]
    fn reclaimable_size_skips_lines_that_dont_parse() {
        assert_eq!(reclaimable_size("not json\n"), 0);
        assert_eq!(reclaimable_size(""), 0);
    }

    #[test]
    fn lines_say_what_was_or_would_be_freed() {
        let would = would_free_line(1_500_000_000);
        assert!(would.contains("1.5 GB"), "{would}");
        assert!(would.contains("never containers or volumes"), "{would}");
        assert!(would.contains("--yes"), "{would}");
        assert!(freed_line(2_000).starts_with("Docker freed 2.0 kB."));
    }

    #[test]
    fn reads_the_total_prune_reclaimed() {
        let image = "Deleted Images:\ndeleted: sha256:abc\n\nTotal reclaimed space: 1.5GB\n";
        assert_eq!(reclaimed_size(image), Some(1_500_000_000));
        let buildx =
            "ID\tRECLAIMABLE\tSIZE\tLAST ACCESSED\nabc*\ttrue\t1kB\t2 days ago\nTotal:\t2.5GB\n";
        assert_eq!(reclaimed_size(buildx), Some(2_500_000_000));
        assert_eq!(reclaimed_size("nothing here"), None);
    }
}
