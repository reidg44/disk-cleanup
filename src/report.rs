//! Turning a scan report into human or JSON output.

use std::fmt::Write as _;
use std::path::Path;

use crate::plan::{TrashOutcome, TrashPlan};
use crate::restore::RestoreOutcome;
use crate::scan::{Candidate, ClutterKind, ScanReport};
use crate::scan_record::SinceLastScan;
use crate::untrashable::Untrashable;

/// One row per candidate (clutter kind, reclaimable size, path), largest first,
/// then a total and, when small app caches were hidden, [`hidden_note`]. The
/// unreadable note is separate: see [`unreadable_note`].
#[must_use]
pub fn render_human(report: &ScanReport, home: &Path) -> String {
    let mut out = String::new();
    for c in &report.candidates {
        push_row(&mut out, "", c, Some(home));
    }
    let count = report.candidates.len();
    let _ = writeln!(
        out,
        "Total: {}, {} reclaimable",
        candidates(count),
        human_size(report.total_reclaimable_size())
    );
    if let Some(note) = hidden_note(report) {
        let _ = writeln!(out, "{note}");
    }
    out
}

/// A `clean` dry run: the candidates `--trash` would trash, then a line
/// saying nothing changed, and how many active projects' build artifacts were
/// left out.
#[must_use]
pub fn render_dry_run(plan: &TrashPlan, dormant_days: u64, home: &Path) -> String {
    let mut out = String::new();
    for c in &plan.to_trash {
        push_row(&mut out, "", c, Some(home));
    }
    let _ = writeln!(
        out,
        "Dry run: would trash {}, {} reclaimable. Nothing was changed; run `clean --trash` to move them to the Trash.",
        candidates(plan.to_trash.len()),
        human_size(plan.total_reclaimable_size())
    );
    let count = |kind: ClutterKind| {
        plan.left_out
            .iter()
            .filter(|c| c.clutter_kind == kind)
            .count()
    };
    let in_use = plan
        .left_out
        .iter()
        .filter(|c| c.in_use && c.clutter_kind == ClutterKind::ToolCache)
        .count();
    let active = count(ClutterKind::BuildArtifact);
    if active > 0 {
        let _ = writeln!(
            out,
            "Left out {} in projects changed in the last {dormant_days} days.",
            plural(active, "build artifact", "build artifacts")
        );
    }
    if in_use > 0 {
        let _ = writeln!(
            out,
            "Left out {} in use: {} owner is running.",
            plural(in_use, "tool cache", "tool caches"),
            if in_use == 1 { "its" } else { "their" }
        );
    }
    // Only Xcode's DerivedData is never pre-ticked within its clutter kind.
    if plan
        .left_out
        .iter()
        .any(|c| !c.in_use && c.never_pre_ticked.is_some())
    {
        out.push_str(
            "Left out Xcode's DerivedData: each project's next build is slow without it, so only the picker trashes it.\n",
        );
    }
    let apps = count(ClutterKind::AppCache);
    if apps > 0 {
        let _ = writeln!(
            out,
            "Left out {}: clearing one can log you out of its app, so only the picker trashes {}.",
            plural(apps, "app cache", "app caches"),
            if apps == 1 { "it" } else { "them" }
        );
    }
    let large = count(ClutterKind::LargeFile);
    if large > 0 {
        let _ = writeln!(
            out,
            "Left out {}: {} can't be rebuilt, so only the picker trashes {}.",
            plural(large, "large file", "large files"),
            if large == 1 { "it" } else { "they" },
            if large == 1 { "it" } else { "them" }
        );
    }
    out
}

/// A `clean --trash` run: one row per candidate trashed, skipped, already
/// gone, failed, or not reached because Ctrl-C stopped the run, then the summary, ending with
/// "Empty the Trash to free <size>".
#[must_use]
pub fn render_outcome(outcome: &TrashOutcome) -> String {
    let mut out = String::new();
    for c in &outcome.trashed {
        push_row(&mut out, "Trashed  ", c, None);
    }
    for c in &outcome.in_use {
        let _ = writeln!(
            out,
            "Can't trash (in use, its owner is running): {}",
            c.path.display()
        );
    }
    for c in &outcome.other_disk {
        let _ = writeln!(out, "Can't trash (other disk): {}", c.path.display());
    }
    for c in &outcome.gone {
        let _ = writeln!(out, "Already gone: {}", c.path.display());
    }
    for (c, why) in &outcome.failed {
        let _ = writeln!(out, "Couldn't trash {}: {why}", c.path.display());
    }
    for (c, why) in &outcome.history_failed {
        let _ = writeln!(
            out,
            "Trashed {} but couldn't record it in the history: {why}",
            c.path.display()
        );
    }
    for c in &outcome.not_reached {
        let _ = writeln!(out, "Not trashed (stopped by Ctrl-C): {}", c.path.display());
    }
    if outcome.stopped {
        let _ = writeln!(
            out,
            "Stopped by Ctrl-C: {} not reached.",
            candidates(outcome.not_reached.len())
        );
    }
    if outcome.trashed.is_empty() {
        out.push_str("Nothing was trashed.\n");
    } else {
        let size = human_size(outcome.trashed_reclaimable_size());
        let _ = writeln!(
            out,
            "Trashed {}, {size} reclaimable. Empty the Trash to free {size}.",
            candidates(outcome.trashed.len())
        );
    }
    out
}

/// What `restore` did (or, with `dry_run`, would do), one line per
/// candidate, then a total.
#[must_use]
pub fn render_restore(outcome: &RestoreOutcome, dry_run: bool) -> String {
    let mut out = String::new();
    let verb = if dry_run { "Would restore" } else { "Restored" };
    for r in &outcome.restored {
        let _ = writeln!(
            out,
            "{verb} {:>9}  {}",
            human_size(r.reclaimable_size),
            r.path.display()
        );
    }
    for r in &outcome.already_there {
        let _ = writeln!(
            out,
            "Left in the Trash (something is at {} now): {}",
            r.path.display(),
            r.from.display()
        );
    }
    for path in &outcome.ambiguous {
        let _ = writeln!(
            out,
            "Left in the Trash (more than one item could be it; drag it back yourself): {}",
            path.display()
        );
    }
    for path in &outcome.not_in_trash {
        let _ = writeln!(out, "Not in the Trash any more: {}", path.display());
    }
    for path in &outcome.not_in_history {
        let _ = writeln!(out, "Never trashed by disk-cleanup: {}", path.display());
    }
    for (path, why) in &outcome.failed {
        let _ = writeln!(out, "Couldn't restore {}: {why}", path.display());
    }
    if let Some(why) = &outcome.trash_unreadable {
        let _ = writeln!(
            out,
            "Couldn't look in the Trash ({why}). On macOS, give your terminal Full Disk Access and run restore again."
        );
    }
    let size = human_size(outcome.restored.iter().map(|r| r.reclaimable_size).sum());
    let _ = match (outcome.restored.len(), dry_run) {
        (0, _) => writeln!(out, "Nothing to restore."),
        (n, true) => writeln!(out, "Would restore {}, {size}.", candidates(n)),
        (n, false) => writeln!(out, "Restored {}, {size}.", candidates(n)),
    };
    out
}

/// One candidate row: clutter kind, reclaimable size, path (`~/…` under
/// `home`, when given), and "(in use)" when its owner is running.
fn push_row(out: &mut String, prefix: &str, c: &Candidate, home: Option<&Path>) {
    let path = home.map_or_else(
        || c.path.display().to_string(),
        |home| crate::progress::tilde(&c.path, home),
    );
    let _ = writeln!(
        out,
        "{prefix}{:<15} {:>9}  {}{}",
        c.clutter_kind.label(),
        human_size(c.reclaimable_size),
        path,
        in_use_note(c)
    );
}

/// "  (in use)" for an in-use candidate, else nothing.
pub(crate) fn in_use_note(c: &Candidate) -> &'static str {
    if c.in_use { "  (in use)" } else { "" }
}

pub(crate) fn candidates(count: usize) -> String {
    plural(count, "candidate", "candidates")
}

pub(crate) fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The scan as JSON: `{"candidates": [...], "skipped": [...], "free_space":
/// N, "untrashable": [...], "since_last_scan": {...}}`. Each candidate has `clutter_kind`, `path`,
/// `reclaimable_size`, `in_use`, and `owners` when it has any; `skipped`
/// lists the folders the OS refused to let the scan read; `free_space` is the
/// home disk's free space in bytes, or `null` when it couldn't be read;
/// `untrashable` lists the untrashable space, each with a `kind`
/// (`docker_disk_image` with `path` and `disk_size`, or
/// `local_snapshots` with `count`); `since_last_scan` is the last scan of
/// the same scan roots (`time`), the change in bytes per clutter kind
/// (`change`), and the candidates that grew most (`grew`: `path`, `kind`,
/// `before`, which is `null` for a new one, and `after`), or `null` when
/// there was none.
///
/// # Panics
/// Never in practice: candidates hold only strings and integers.
#[must_use]
pub fn render_json(
    report: &ScanReport,
    free_space: Option<u64>,
    untrashable: &[Untrashable],
    since_last_scan: Option<&SinceLastScan>,
) -> String {
    let skipped: Vec<String> = report
        .denied
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let json = serde_json::json!({
        "candidates": report.candidates,
        "skipped": skipped,
        "free_space": free_space,
        "untrashable": untrashable,
        "since_last_scan": since_last_scan,
    });
    serde_json::to_string_pretty(&json).expect("candidates serialize")
}

/// The section after `scan`'s results listing untrashable space, one line
/// each with how to reclaim it. `None` when there is none.
#[must_use]
pub fn render_untrashable(untrashable: &[Untrashable]) -> Option<String> {
    if untrashable.is_empty() {
        return None;
    }
    let mut out = String::from("Space disk-cleanup can't trash:\n");
    for space in untrashable {
        let _ = match space {
            Untrashable::DockerDiskImage { path, disk_size } => writeln!(
                out,
                "  Docker disk image {} at {}. Reclaim it with Docker prune in `disk-cleanup clean`, or Docker Desktop's settings.",
                human_size(*disk_size),
                path.display()
            ),
            Untrashable::LocalSnapshots { count } => writeln!(
                out,
                "  {}. macOS deletes local snapshots on its own when space runs low, or `tmutil` can delete them sooner (see `man tmutil`).",
                plural(*count, "APFS local snapshot", "APFS local snapshots")
            ),
        };
    }
    Some(out)
}

/// One line saying how each clutter kind's reclaimable size changed since
/// the last scan of the same scan roots: "Since last scan (Dec 10): build
/// artifacts +8.1 GB, tool caches −200 MB, app caches +40 MB, large files
/// 0 B". The date is the earlier scan's (UTC), with its year when that isn't
/// `now`'s year.
#[must_use]
pub fn since_last_scan_line(since: &SinceLastScan, now: std::time::SystemTime) -> String {
    let changes: Vec<String> = ClutterKind::ALL
        .into_iter()
        .map(|kind| {
            let change = since.change.get(kind);
            let sign = match change.signum() {
                1 => "+",
                -1 => "\u{2212}",
                _ => "",
            };
            format!(
                "{}s {sign}{}",
                kind.label(),
                human_size(change.unsigned_abs())
            )
        })
        .collect();
    format!(
        "Since last scan ({}): {}",
        short_date(&since.time, now),
        changes.join(", ")
    )
}

/// The lines under [`since_last_scan_line`] naming the candidates that
/// grew most, one each: "  `node_modules` in ~/code/app grew 8.1 GB", with
/// " (new)" for one that is new since the last scan. Empty when none grew.
#[must_use]
pub fn grower_lines(since: &SinceLastScan, home: &std::path::Path) -> String {
    let mut out = String::new();
    for g in &since.grew {
        let place = match (g.path.file_name(), g.path.parent()) {
            (Some(name), Some(parent)) => format!(
                "{} in {}",
                name.to_string_lossy(),
                crate::progress::tilde(parent, home)
            ),
            _ => crate::progress::tilde(&g.path, home),
        };
        let new = if g.is_new() { " (new)" } else { "" };
        let _ = writeln!(out, "  {place} grew {}{new}", human_size(g.grown_by()));
    }
    out
}

/// "Dec 10" from an RFC 3339 time, plus ", 2025" when its year isn't
/// `now`'s. A time that doesn't look like one is shown as it is.
fn short_date(time: &str, now: std::time::SystemTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let part =
        |range: std::ops::Range<usize>| time.get(range).and_then(|p| p.parse::<usize>().ok());
    let (Some(year), Some(month), Some(day)) = (part(0..4), part(5..7), part(8..10)) else {
        return time.to_owned();
    };
    let Some(name) = month.checked_sub(1).and_then(|m| MONTHS.get(m)) else {
        return time.to_owned();
    };
    let this_year = humantime::format_rfc3339_seconds(now).to_string();
    if this_year.get(0..4) == Some(&year.to_string()) {
        format!("{name} {day}")
    } else {
        format!("{name} {day}, {year}")
    }
}

/// One line with the home disk's free space: "Free space on your home disk:
/// <size>."
#[must_use]
pub fn free_space_line(free: u64) -> String {
    format!("Free space on your home disk: {}.", human_size(free))
}

/// After trashing: the home disk's free space now, and about how much will be
/// free once the Trash is emptied (now plus `trashed`, the trashed reclaimable
/// size). With nothing trashed, just [`free_space_line`].
#[must_use]
pub fn free_after_trash_line(free_now: u64, trashed: u64) -> String {
    if trashed == 0 {
        return free_space_line(free_now);
    }
    format!(
        "{} free now, about {} once you empty the Trash.",
        human_size(free_now),
        human_size(free_now.saturating_add(trashed))
    )
}

/// One line saying how many small app caches the scan hid: "Hid N app
/// caches under <min> (<total> in all)". `None` when it hid none.
#[must_use]
pub fn hidden_note(report: &ScanReport) -> Option<String> {
    let hidden = report.hidden_app_caches;
    (hidden.count > 0).then(|| {
        format!(
            "Hid {} under {} ({} in all).",
            plural(hidden.count, "app cache", "app caches"),
            human_size(hidden.min),
            human_size(hidden.reclaimable_size)
        )
    })
}

/// One line telling the user how many folders the scan couldn't read.
#[must_use]
pub fn unreadable_note(unreadable: usize) -> Option<String> {
    match unreadable {
        0 => None,
        1 => Some("Couldn't read 1 folder; its contents aren't counted.".to_string()),
        n => Some(format!(
            "Couldn't read {n} folders; their contents aren't counted."
        )),
    }
}

/// Bytes in decimal units (kB, MB, GB), as Finder and most file managers show.
pub(crate) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["kB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes;
    let mut unit = 0;
    // Keep one decimal place by working in tenths. Step up at 999.95 so
    // rounding never prints "1000.0 kB".
    while value >= 999_950 && unit < UNITS.len() - 1 {
        value /= 1000;
        unit += 1;
    }
    let tenths = (value + 50) / 100;
    format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_size_uses_decimal_units() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1000), "1.0 kB");
        assert_eq!(human_size(999_960), "1.0 MB");
        assert_eq!(human_size(1_550_000), "1.6 MB");
        assert_eq!(human_size(23_400_000_000), "23.4 GB");
    }

    #[test]
    fn free_space_line_names_the_home_disk() {
        assert_eq!(
            free_space_line(12_000_000_000),
            "Free space on your home disk: 12.0 GB."
        );
    }

    #[test]
    fn after_trashing_free_space_adds_what_emptying_the_trash_frees() {
        assert_eq!(
            free_after_trash_line(12_000_000_000, 46_000_000_000),
            "12.0 GB free now, about 58.0 GB once you empty the Trash."
        );
        // Nothing trashed: only the free space now.
        assert_eq!(
            free_after_trash_line(12_000_000_000, 0),
            "Free space on your home disk: 12.0 GB."
        );
    }

    #[test]
    fn json_has_free_space_in_bytes_beside_the_old_fields() {
        let report = ScanReport::default();
        let json: serde_json::Value =
            serde_json::from_str(&render_json(&report, Some(12_345), &[], None)).unwrap();
        assert_eq!(json["free_space"], 12_345);
        assert_eq!(json["candidates"], serde_json::json!([]));
        assert_eq!(json["skipped"], serde_json::json!([]));
        assert_eq!(json["untrashable"], serde_json::json!([]));
        let json: serde_json::Value =
            serde_json::from_str(&render_json(&report, None, &[], None)).unwrap();
        assert_eq!(json["free_space"], serde_json::Value::Null);
        assert_eq!(json["since_last_scan"], serde_json::Value::Null);
    }

    fn since(time: &str) -> SinceLastScan {
        SinceLastScan {
            time: time.to_owned(),
            change: crate::scan_record::PerKind {
                build_artifact: 8_100_000_000,
                tool_cache: -200_000_000,
                app_cache: 40_000_000,
                large_file: 0,
            },
            grew: Vec::new(),
        }
    }

    #[test]
    fn grower_lines_name_each_grower_and_mark_new_ones() {
        let mut since = since("2025-12-01T10:00:00Z");
        assert_eq!(grower_lines(&since, std::path::Path::new("/h")), "");
        since.grew = vec![
            crate::scan_record::Growth {
                path: "/h/code/app/node_modules".into(),
                kind: ClutterKind::BuildArtifact,
                before: Some(100_000_000),
                after: 8_200_000_000,
            },
            crate::scan_record::Growth {
                path: "/elsewhere/target".into(),
                kind: ClutterKind::BuildArtifact,
                before: None,
                after: 150_000_000,
            },
        ];
        assert_eq!(
            grower_lines(&since, std::path::Path::new("/h")),
            "  node_modules in ~/code/app grew 8.1 GB\n  target in /elsewhere grew 150.0 MB (new)\n"
        );
    }

    #[test]
    fn since_last_scan_line_signs_each_kind() {
        // 2025-12-06.
        let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_765_000_000);
        assert_eq!(
            since_last_scan_line(&since("2025-12-01T10:00:00Z"), now),
            "Since last scan (Dec 1): build artifacts +8.1 GB, tool caches \u{2212}200.0 MB, app caches +40.0 MB, large files 0 B"
        );
        assert!(
            since_last_scan_line(&since("2024-11-30T10:00:00Z"), now)
                .starts_with("Since last scan (Nov 30, 2024): ")
        );
    }

    #[test]
    fn json_carries_since_last_scan() {
        let since = since("2025-12-01T10:00:00Z");
        let json: serde_json::Value = serde_json::from_str(&render_json(
            &ScanReport::default(),
            None,
            &[],
            Some(&since),
        ))
        .unwrap();
        assert_eq!(json["since_last_scan"]["time"], "2025-12-01T10:00:00Z");
        assert_eq!(
            json["since_last_scan"]["change"]["tool_cache"],
            -200_000_000
        );
        assert_eq!(json["since_last_scan"]["grew"], serde_json::json!([]));
    }

    #[test]
    fn json_lists_untrashable_space_apart_from_candidates() {
        let untrashable = [
            Untrashable::DockerDiskImage {
                path: "/h/Docker.raw".into(),
                disk_size: 7,
            },
            Untrashable::LocalSnapshots { count: 2 },
        ];
        let json: serde_json::Value = serde_json::from_str(&render_json(
            &ScanReport::default(),
            None,
            &untrashable,
            None,
        ))
        .unwrap();
        assert_eq!(json["candidates"], serde_json::json!([]));
        assert_eq!(json["untrashable"][0]["kind"], "docker_disk_image");
        assert_eq!(json["untrashable"][1]["count"], 2);
    }

    #[test]
    fn untrashable_section_only_when_some_is_found() {
        assert_eq!(render_untrashable(&[]), None);
        let section = render_untrashable(&[
            Untrashable::DockerDiskImage {
                path: "/h/Docker.raw".into(),
                disk_size: 15_100_000_000,
            },
            Untrashable::LocalSnapshots { count: 1 },
        ])
        .unwrap();
        insta::assert_snapshot!(section);
    }

    #[test]
    fn note_only_when_something_was_skipped() {
        assert_eq!(unreadable_note(0), None);
        assert_eq!(
            unreadable_note(3).unwrap(),
            "Couldn't read 3 folders; their contents aren't counted."
        );
    }
}
