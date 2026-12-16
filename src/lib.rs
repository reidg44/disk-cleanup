//! disk-cleanup: find clutter and measure how much disk space it would reclaim.
//!
//! Terms follow `GLOSSARY.md`. The scan is read-only: nothing here changes the
//! disk.

mod exclude;
mod reclaimable;
mod report;
mod scan;

pub use exclude::Excludes;
pub use report::{render_human, render_json, unreadable_note};
pub use scan::{Candidate, ClutterKind, ScanReport, scan};
