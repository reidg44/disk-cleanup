//! Choosing the candidates a non-interactive `clean --trash` may trash, and
//! trashing them. Trashing happens only through a [`Trasher`] (ADR 0002).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use crate::dormant::is_dormant;
use crate::exclude::Excludes;
use crate::history::History;
use crate::owner::{OwnerCheck, cache_in_use};
use crate::scan::{Candidate, ClutterKind, ScanReport, total_reclaimable_size};
use crate::trash::{TrashError, Trasher};

/// What a `clean --trash` run would trash, from one scan.
#[derive(Debug, Clone, Default)]
pub struct TrashPlan {
    /// Pre-tickable candidates, largest first: what `--trash` trashes.
    pub to_trash: Vec<Candidate>,
    /// Candidates left out because they aren't pre-tickable (build artifacts
    /// of active projects, tool caches in use, Xcode's `DerivedData`, app
    /// caches, large files),
    /// largest first.
    /// The picker shows them unticked.
    pub left_out: Vec<Candidate>,
}

impl TrashPlan {
    /// Sum of the reclaimable sizes of [`TrashPlan::to_trash`].
    #[must_use]
    pub fn total_reclaimable_size(&self) -> u64 {
        total_reclaimable_size(&self.to_trash)
    }
}

/// Splits a scan into what the picker would pre-tick and the rest. A build
/// artifact is pre-tickable when its project (the folder holding it) is
/// dormant: no file outside its build artifacts and `excludes` changed after
/// `cutoff`. A tool cache is pre-tickable unless it is in use or never
/// pre-ticked (Xcode's `DerivedData`). An app cache
/// never is (clearing one can log the user out of its app), and neither is
/// a large file, which is irreplaceable.
#[must_use]
pub fn plan(report: ScanReport, excludes: &Excludes, cutoff: SystemTime) -> TrashPlan {
    let mut plan = TrashPlan::default();
    for candidate in report.candidates {
        let pre_tickable = match candidate.clutter_kind {
            ClutterKind::BuildArtifact => candidate
                .path
                .parent()
                .is_some_and(|project| is_dormant(project, excludes, cutoff)),
            ClutterKind::ToolCache => !candidate.in_use && candidate.never_pre_ticked.is_none(),
            // Clearing an app cache can log the user out of the app, and a
            // large file can't be rebuilt.
            ClutterKind::AppCache | ClutterKind::LargeFile => false,
        };
        if pre_tickable {
            plan.to_trash.push(candidate);
        } else {
            plan.left_out.push(candidate);
        }
    }
    plan
}

/// What happened when a `clean --trash` run trashed its candidates.
#[derive(Debug, Clone, Default)]
pub struct TrashOutcome {
    /// Candidates now in the Trash.
    pub trashed: Vec<Candidate>,
    /// Candidates skipped because they are in use: marked so by the scan, or
    /// their owner started running before they were trashed.
    pub in_use: Vec<Candidate>,
    /// Candidates skipped because their disk has no Trash of its own.
    pub other_disk: Vec<Candidate>,
    /// Candidates no longer at their path when their turn came: something
    /// else removed them after the scan (a worktree cleanup, say). Not an
    /// error: there is nothing left to trash.
    pub gone: Vec<Candidate>,
    /// Candidates that failed to trash, with the reason.
    pub failed: Vec<(Candidate, String)>,
    /// Trashed candidates whose history line couldn't be written, with the
    /// reason.
    pub history_failed: Vec<(Candidate, String)>,
    /// Candidates never tried because Ctrl-C stopped the run first. They
    /// are untouched.
    pub not_reached: Vec<Candidate>,
    /// Whether Ctrl-C stopped the run (even during its last candidate, when
    /// nothing is left unreached).
    pub stopped: bool,
}

impl TrashOutcome {
    /// Sum of the reclaimable sizes of [`TrashOutcome::trashed`].
    #[must_use]
    pub fn trashed_reclaimable_size(&self) -> u64 {
        total_reclaimable_size(&self.trashed)
    }

    /// Whether anything went wrong (a failed trash or history line).
    #[must_use]
    pub fn had_errors(&self) -> bool {
        !self.failed.is_empty() || !self.history_failed.is_empty()
    }
}

/// Trashes each candidate in turn and records each trashed one in `history`.
/// A candidate that can't be trashed is skipped; the rest still go.
///
/// `stop` is checked before each candidate: once it is set (by Ctrl-C), the
/// candidate in progress finishes, and the rest go to
/// [`TrashOutcome::not_reached`] untouched.
///
/// A candidate that is in use is never trashed: one the scan marked in use,
/// or one whose owner `owner_check` now finds running, or that a process now
/// has a file open in (it may have started since the scan).
///
/// A candidate no longer at its path goes to [`TrashOutcome::gone`]
/// without asking the Trash.
pub fn trash_candidates(
    candidates: Vec<Candidate>,
    trasher: &dyn Trasher,
    history: &History,
    owner_check: &dyn OwnerCheck,
    stop: &AtomicBool,
) -> TrashOutcome {
    let mut outcome = TrashOutcome::default();
    // One time for the whole run, so `restore` can tell runs apart.
    let run_time = SystemTime::now();
    let mut candidates = candidates.into_iter();
    while let Some(candidate) = candidates.next() {
        if stop.load(Ordering::SeqCst) {
            outcome.not_reached.push(candidate);
            outcome.not_reached.extend(candidates);
            break;
        }
        if candidate
            .path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            outcome.gone.push(candidate);
            continue;
        }
        if candidate.in_use
            || (!candidate.owners.is_empty()
                && cache_in_use(owner_check, &candidate.owners, &candidate.path))
        {
            outcome.in_use.push(candidate);
            continue;
        }
        match trasher.trash(&candidate.path) {
            Ok(landed) => {
                if let Err(e) = history.record(&candidate, run_time, landed.as_deref()) {
                    outcome
                        .history_failed
                        .push((candidate.clone(), e.to_string()));
                }
                outcome.trashed.push(candidate);
            }
            Err(TrashError::OtherDisk) => outcome.other_disk.push(candidate),
            Err(TrashError::Failed(why)) => outcome.failed.push((candidate, why)),
        }
    }
    outcome.stopped = stop.load(Ordering::SeqCst);
    outcome
}
