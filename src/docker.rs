//! Docker prune: the one thing the tool frees for good instead of trashing
//! (ADR 0004). Docker manages its own disk image, so the space comes back
//! only through `docker system prune`. It never prunes volumes, which can
//! hold data that is stored nowhere else.
//!
//! Only two `docker` commands ever run: `docker system df` to read what
//! Docker could free, and `docker system prune --force`, after the user's
//! explicit consent. `docker` is found on `PATH`, so tests put a fake one
//! first.

use std::process::Command;

use serde::Deserialize;

/// What the Docker prune row shows in the picker, in place of a path.
pub const DOCKER_PRUNE_NAME: &str = "docker system prune";

/// The note when `docker` isn't installed or its daemon doesn't answer:
/// there is no Docker prune row.
pub const DOCKER_DOWN_NOTE: &str =
    "Docker isn't running, so there's nothing to prune; start Docker Desktop to prune it.";

/// The dry run's line: what a prune would free, and how to run it.
#[must_use]
pub fn would_free_line(size: u64) -> String {
    format!(
        "Docker prune would free up to {} (images, containers, build cache; never volumes). \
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

/// The `docker system df` types that a plain prune frees. Volumes are left
/// out on purpose.
const PRUNED_TYPES: [&str; 3] = ["Images", "Containers", "Build Cache"];

/// One line of `docker system df --format '{{json .}}'`.
#[derive(Deserialize)]
struct DfLine {
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "Reclaimable")]
    reclaimable: String,
}

/// The bytes Docker could free from images, containers, and build cache,
/// read from `docker system df --format '{{json .}}'` output. Volumes don't
/// count, and lines that don't parse are skipped.
#[must_use]
pub fn reclaimable_size(df_output: &str) -> u64 {
    df_output
        .lines()
        .filter_map(|line| serde_json::from_str::<DfLine>(line).ok())
        .filter(|line| PRUNED_TYPES.contains(&line.kind.as_str()))
        .filter_map(|line| parse_size(line.reclaimable.split_whitespace().next()?))
        .sum()
}

/// The space `docker system prune` says it freed, from its "Total reclaimed
/// space: 1.2GB" line, or `None` when there is no such line.
#[must_use]
pub fn reclaimed_size(prune_output: &str) -> Option<u64> {
    prune_output
        .lines()
        .find_map(|line| line.trim().strip_prefix("Total reclaimed space:"))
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

/// Runs `docker system prune --force`, never with `--volumes` or `--all`,
/// and returns what it says it freed (0 when it doesn't say).
///
/// # Errors
///
/// When `docker` can't run or the prune fails, with Docker's message.
pub fn prune() -> Result<u64, String> {
    let out = Command::new("docker")
        .args(["system", "prune", "--force"])
        .output()
        .map_err(|e| format!("can't run docker: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(if why.is_empty() {
            format!("docker system prune failed ({})", out.status)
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
    fn reclaimable_size_counts_images_containers_and_build_cache_never_volumes() {
        assert_eq!(reclaimable_size(DF), 1_200_000_000 + 4096 + 300_000_000);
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
        assert!(would.contains("never volumes"), "{would}");
        assert!(would.contains("--yes"), "{would}");
        assert!(freed_line(2_000).starts_with("Docker freed 2.0 kB."));
    }

    #[test]
    fn reads_the_total_prune_reclaimed() {
        let out = "Deleted Containers:\nabc\n\nTotal reclaimed space: 1.5GB\n";
        assert_eq!(reclaimed_size(out), Some(1_500_000_000));
        assert_eq!(reclaimed_size("nothing here"), None);
    }
}
