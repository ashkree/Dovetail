//! Ending the app: sessions are asked to stop, killed if they don't, and always reaped before
//! the core thread ends (B23: sessions end with the app).

use std::time::Duration;

use super::Core;

/// How long sessions get to exit on quit before they are killed.
pub(crate) const QUIT_GRACE: Duration = Duration::from_secs(3);

/// The project the user picked to open next, with an optional prompt to forward across `exec()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SwitchTarget {
    pub(crate) id: String,
    pub(crate) prompt: Option<String>,
}

/// Waits for the core thread, so sessions are shut down and reaped before the app exits.
#[derive(Debug)]
pub struct CoreHandle {
    pub(crate) thread: std::thread::JoinHandle<()>,
    /// Set by the core when the user said `y` on "Upgrade ready" and the app is quitting to
    /// restart into the new build (ADR 0014).
    pub(crate) restart: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Set by the core when the user picked another project (B24): the app quits and the binary
    /// starts again on it.
    pub(crate) switch_to: std::sync::Arc<std::sync::Mutex<Option<SwitchTarget>>>,
}

impl CoreHandle {
    /// Whether the app quit to restart into an upgrade. Read it before [`CoreHandle::wait`].
    pub fn restart_requested(&self) -> bool {
        self.restart.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The id of the project the user picked to open next, if the app quit for that. Read it
    /// before [`CoreHandle::wait`].
    pub fn switch_requested(&self) -> Option<String> {
        // A poisoned lock means the core panicked mid-write: nothing reliable to switch to.
        self.switch_to
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|t| t.id.clone()))
    }

    /// The optional initial prompt to forward across `exec()` to the project being opened.
    pub fn switch_prompt(&self) -> Option<String> {
        self.switch_to
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().and_then(|t| t.prompt.clone()))
    }

    /// Blocks until the core has stopped or `timeout` passed. `true` if it stopped.
    pub fn wait(self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while !self.thread.is_finished() {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Finished, so join returns at once; a panic was already logged by the hook.
        let _ = self.thread.join();
        true
    }
}

impl Core {
    /// Asks every session to stop; the loop ends once all have exited.
    pub(crate) fn begin_quit(&mut self) {
        if self.quitting.is_some() {
            return;
        }
        self.cancel_upgrade_build();
        self.stop_all_previews();
        self.stop_trying();
        for live in self.sessions.live.values_mut() {
            live.stopping = true;
            live.session.shutdown(QUIT_GRACE);
        }
        self.quitting = Some(tokio::time::Instant::now() + QUIT_GRACE + Duration::from_secs(1));
    }

    /// The quit deadline passed: kill what is left, then give the supervisors a moment to reap.
    /// `true` when the loop should stop waiting.
    pub(crate) fn quit_deadline(&mut self) -> bool {
        if self.killed {
            tracing::warn!(
                "{} sessions still not reaped; giving up",
                self.sessions.live.len()
            );
            return true;
        }
        tracing::warn!("sessions did not exit in time; killing them");
        for live in self.sessions.live.values() {
            live.session.kill();
        }
        self.killed = true;
        self.quitting = Some(tokio::time::Instant::now() + Duration::from_secs(2));
        false
    }
}
