//! Ctrl-C while trashing: it raises a stop flag instead of killing the run,
//! so the candidate in progress finishes and the rest are left untouched
//! (decided in #20).

use std::io;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use signal_hook::SigId;
use signal_hook::consts::SIGINT;

/// While alive, Ctrl-C (SIGINT) sets [`StopOnCtrlC::flag`] instead of
/// ending the process. Every Ctrl-C after the first does the same, so a
/// second one doesn't abandon the candidate in progress. Dropping it removes
/// the handler; a Ctrl-C after that is ignored until the process exits.
pub struct StopOnCtrlC {
    flag: Arc<AtomicBool>,
    id: SigId,
}

impl StopOnCtrlC {
    /// Installs the handler.
    ///
    /// # Errors
    ///
    /// When the operating system refuses the handler.
    pub fn install() -> io::Result<Self> {
        let flag = Arc::new(AtomicBool::new(false));
        let id = signal_hook::flag::register(SIGINT, Arc::clone(&flag))?;
        Ok(Self { flag, id })
    }

    /// Set once Ctrl-C was pressed.
    #[must_use]
    pub fn flag(&self) -> &AtomicBool {
        &self.flag
    }
}

impl Drop for StopOnCtrlC {
    fn drop(&mut self) {
        signal_hook::low_level::unregister(self.id);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn ctrl_c_sets_the_flag_and_a_second_one_does_too() {
        let stop = StopOnCtrlC::install().unwrap();
        assert!(!stop.flag().load(Ordering::SeqCst));
        // Without the handler, SIGINT would end this test process.
        signal_hook::low_level::raise(SIGINT).unwrap();
        assert!(stop.flag().load(Ordering::SeqCst));
        signal_hook::low_level::raise(SIGINT).unwrap();
        assert!(
            stop.flag().load(Ordering::SeqCst),
            "still alive and stopping"
        );
    }
}
