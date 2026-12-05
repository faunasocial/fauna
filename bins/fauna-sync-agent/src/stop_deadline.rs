//! The agent's bounded stop — every request to stop (SIGTERM, ctrl-c, the
//! windows system close) ends the process within [`STOP_EXIT_BUDGET`]
//! (`docs/goal/architecture/apps/sync-agent.md` § Packaging + lifecycle, the
//! bounded-stop paragraph).
//!
//! The run loop's orderly path stops every host and awaits each; a host whose
//! work does not observe the stop — a pass or a connect in flight against a nest
//! that never answers — would hold the process for as long as that work's own
//! timeout, and a service manager's stop then ends in a kill (measured live: over
//! 40 s after SIGTERM with the nest gone). So the moment a stop is requested a
//! deadline is armed on an OS thread of its own, outside the async runtime it
//! guards: past the budget it exits the process with [`STOP_OVERRUN_EXIT_CODE`],
//! whatever the runtime is doing. An orderly stop inside the budget returns from
//! `main` first and exits 0, and the deadline thread dies with the process.
//!
//! The ending is crash-safe by construction: every state a stop can cut is one a
//! crash at the same point leaves, which each host's boot reconcile already
//! recovers (`nest/common.md` § Client-state recoverability).

use std::time::Duration;

/// How long a stop may take, from the request to the process's exit, before the
/// agent ends itself. Under every system's patience for a closing process
/// (systemd's default `TimeoutStopSec`, launchd's exit timeout, windows'
/// session-end wait), with room to spare; the orderly teardown of an agent with
/// no capability takes milliseconds.
pub(crate) const STOP_EXIT_BUDGET: Duration = Duration::from_secs(3);

/// The exit code of a stop whose orderly teardown overran [`STOP_EXIT_BUDGET`]:
/// the process still stopped as asked, inside the bound, but not by the run
/// loop's path. An orderly stop exits 0. Distinct so a witness can tell the two
/// apart from the exit code alone (`tests/agent_sigterm.rs`,
/// `tests/agent_close_request.rs`).
pub(crate) const STOP_OVERRUN_EXIT_CODE: i32 = 2;

/// Arm the stop deadline: past [`STOP_EXIT_BUDGET`] the process exits with
/// [`STOP_OVERRUN_EXIT_CODE`]. Called once a stop is requested; arming twice is
/// harmless (the first to lapse ends the process).
pub(crate) fn arm(why: &'static str) {
    arm_with(STOP_EXIT_BUDGET, move || {
        tracing::warn!(
            budget = ?STOP_EXIT_BUDGET,
            why,
            "the orderly stop overran its budget; the agent ends itself"
        );
        std::process::exit(STOP_OVERRUN_EXIT_CODE);
    });
}

/// [`arm`] over any budget and any ending — the seam the unit tests drive.
fn arm_with(budget: Duration, on_overrun: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("fauna-stop-deadline".into())
        .spawn(move || {
            std::thread::sleep(budget);
            on_overrun();
        });
    if let Err(e) = spawned {
        // No thread, no bound: the orderly path still runs, as before the
        // deadline existed.
        tracing::warn!(error = %e, "could not arm the stop deadline");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn the_deadline_fires_at_its_budget_whatever_the_caller_is_doing() {
        let (tx, rx) = std::sync::mpsc::channel();
        let armed = Instant::now();
        arm_with(Duration::from_millis(50), move || {
            let _ = tx.send(Instant::now());
        });
        // The caller blocks — the shape of a run loop stuck behind a connect.
        let fired = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the deadline fires while the arming thread is blocked");
        assert!(fired - armed >= Duration::from_millis(50), "fired early");
    }

    #[test]
    fn the_budget_is_seconds_not_tens_of_seconds() {
        assert!(STOP_EXIT_BUDGET <= Duration::from_secs(5));
        assert_ne!(STOP_OVERRUN_EXIT_CODE, 0);
    }
}
