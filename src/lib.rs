//! disk-cleanup: find clutter and measure how much disk space it would reclaim.
//!
//! Terms follow `GLOSSARY.md`. The scan is read-only. The only code that
//! changes the disk moves candidates to the Trash (ADR 0002), through
//! [`Trasher`].

mod config;
mod dormant;
mod exclude;
mod history;
mod picker;
mod plan;
mod reclaimable;
mod report;
mod scan;
mod trash;
mod xdg;

pub use config::{Config, ConfigError, IfMissing, default_path as default_config_path};
pub use exclude::Excludes;
pub use history::{History, default_path as default_history_path};
pub use picker::{Picker, Row, run_picker};
pub use plan::{TrashOutcome, TrashPlan, plan, trash_candidates};
pub use report::{render_dry_run, render_human, render_json, render_outcome, unreadable_note};
pub use scan::{Candidate, ClutterKind, ScanReport, scan, scan_all};
pub use trash::{SystemTrash, TrashError, Trasher};
