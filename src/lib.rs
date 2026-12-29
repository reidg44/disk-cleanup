//! disk-cleanup: find clutter and measure how much disk space it would reclaim.
//!
//! Terms follow `GLOSSARY.md`. The scan is read-only. The only code that
//! changes the disk moves candidates to the Trash (ADR 0002), through
//! [`Trasher`].

mod app_cache;
mod config;
mod docker;
mod dormant;
mod exclude;
mod history;
mod interrupt;
mod large_file;
mod owner;
mod permission;
mod picker;
mod plan;
mod pool;
mod progress;
mod reclaimable;
mod report;
mod restore;
mod scan;
mod scan_record;
mod tool_cache;
mod trash;
mod treemap;
pub mod tui;
mod untrashable;
mod xdg;

pub use app_cache::{
    DEFAULT_APP_CACHE_MIN, find as find_app_caches, hide_small as hide_small_app_caches,
    in_folder as app_caches_in, root as app_cache_root,
};
pub use config::{
    Config, ConfigError, IfMissing, add_exclude, default_path as default_config_path,
};
pub use docker::{
    DockerItem, DockerItemKind, NoDockerList, Pruned, list_items as list_docker_items,
    prune as prune_docker, render_pruned, render_would_prune, yes_items as docker_yes_items,
};
pub use exclude::Excludes;
pub use history::{History, HistoryEntry, default_path as default_history_path};
pub use interrupt::StopOnCtrlC;
pub use large_file::{
    DEFAULT_LARGE_FILE_MIN, DEFAULT_STALE_DOWNLOAD_DAYS, DEFAULT_STALE_DOWNLOAD_MIN,
    find_unopened_downloads,
};
pub use owner::{OwnerCheck, RunningProcesses};
pub use permission::{
    FULL_DISK_ACCESS_URL, NOTICE as PERMISSION_NOTICE, notice_marker, notice_once, offer_access,
    open_full_disk_access, reads_protected, render_denied,
};
pub use picker::{
    AMBIGUOUS, Action, Entry, Group, GroupStats, IN_USE, IN_USE_MESSAGE, Key, Lock, NOT_IN_TRASH,
    NOTHING_TICKED_MESSAGE, PATH_TAKEN, Picker, Purpose, Refusal, Row,
};
pub use plan::{TrashOutcome, TrashPlan, plan, trash_candidates};
pub use progress::{Phase, Progress, TerminalProgress, render_progress, with_progress};
pub use report::{
    free_after_trash_line, free_space_line, grower_lines, hidden_note, render_dry_run,
    render_human, render_json, render_outcome, render_restore, render_untrashable,
    since_last_scan_line, unreadable_note,
};
pub use restore::{
    Restorability, Restorable, RestoreOutcome, Restored, Which, restorable, restore,
};
pub use scan::{Candidate, ClutterKind, HiddenAppCaches, ScanReport, scan, scan_all};
pub use scan_record::{
    Growth, PerKind, RecordedCandidate, ScanRecord, ScanRecords, SinceLastScan,
    default_path as default_scans_path,
};
pub use tool_cache::{
    CacheLocation, Os, TOOL_CACHE_VARS, find as find_tool_caches, known as known_tool_caches,
};
pub use trash::{SystemTrash, TrashError, Trasher, home_trash_items};
pub use untrashable::{
    DOCKER_DISK_IMAGES, Untrashable, find as find_untrashable, list_local_snapshots,
};
