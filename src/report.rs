//! Turning a scan report into human or JSON output.

use std::fmt::Write as _;

use crate::scan::ScanReport;

/// One row per candidate (clutter kind, reclaimable size, path), largest first,
/// then a total. The unreadable note is separate: see [`unreadable_note`].
#[must_use]
pub fn render_human(report: &ScanReport) -> String {
    let mut out = String::new();
    for c in &report.candidates {
        let _ = writeln!(
            out,
            "{:<15} {:>9}  {}",
            c.clutter_kind.label(),
            human_size(c.reclaimable_size),
            c.path.display()
        );
    }
    let count = report.candidates.len();
    let _ = writeln!(
        out,
        "Total: {count} {}, {} reclaimable",
        if count == 1 {
            "candidate"
        } else {
            "candidates"
        },
        human_size(report.total_reclaimable_size())
    );
    out
}

/// The candidates as a JSON array of `{clutter_kind, path, reclaimable_size}`.
///
/// # Panics
/// Never in practice: candidates hold only strings and integers.
#[must_use]
pub fn render_json(report: &ScanReport) -> String {
    serde_json::to_string_pretty(&report.candidates).expect("candidates serialize")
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
fn human_size(bytes: u64) -> String {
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
    fn note_only_when_something_was_skipped() {
        assert_eq!(unreadable_note(0), None);
        assert_eq!(
            unreadable_note(3).unwrap(),
            "Couldn't read 3 folders; their contents aren't counted."
        );
    }
}
