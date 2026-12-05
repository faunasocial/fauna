//! The one possibility answer of the compose controls the new-thread composer
//! and an open thread's reply bar share — `dm-text-field`, `dm-send-button`,
//! `attachment-button` and `topic-toggle-button` (`docs/goal/ui/README.md`
//! § Offer only what is possible, rule 6; § Placement, cost and explanation →
//! *The ui.yaml fields*: one `possibility` per id, the same on every page that
//! carries it).
//!
//! Each id is painted by two forms, and each form already has its predicate:
//! the composer's [`crate::new_thread_controls::new_thread_possibility`] (the
//! rail the recipient decides) and the reply bar's
//! [`ThreadCapabilities::possibility`] / [`ThreadCapabilities::send_possibility`]
//! (the thread's resolved capabilities). [`compose_control_possibility`] is the
//! single function the registry names: it takes which form is asking and
//! answers through the form's own predicate, so the ids keep one value and no
//! answer is re-derived.

use crate::capabilities::ThreadCapabilities;
use crate::compose::ComposeState;
use crate::new_thread_controls::{NewThreadControl, new_thread_possibility};
use crate::thread_controls::ThreadControl;
use fauna_core::possibility::Possibility;

/// A compose control both forms paint. Each names its element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposeControl {
    /// `dm-text-field`.
    Body,
    /// `dm-send-button`.
    Send,
    /// `attachment-button`.
    Attach,
    /// `topic-toggle-button`.
    Topic,
}

/// Which form is asking.
#[derive(Clone, Copy, Debug)]
pub enum ComposeForm<'a> {
    /// The new-thread composer; `None` when no composer is open.
    NewThread(Option<&'a ComposeState>),
    /// An open thread's reply bar, answered from its resolved capabilities.
    Thread(&'a ThreadCapabilities),
}

/// Whether `control` can succeed now in `form`.
///
/// - **new thread:** the body always takes text (a message is written first and
///   addressed later, and typing is what opens the draft); Send, attach and topic
///   are [`new_thread_possibility`]'s answer;
/// - **reply bar:** the body and Send are [`ThreadCapabilities::send_possibility`]
///   (read-only where the room takes no send); attach and topic are
///   [`ThreadCapabilities::possibility`] of [`ThreadControl::Attach`] and
///   [`ThreadControl::Subject`].
pub fn compose_control_possibility(form: ComposeForm<'_>, control: ComposeControl) -> Possibility {
    match form {
        ComposeForm::NewThread(compose) => match control {
            // Typing is what opens the draft, so the body never waits on one.
            ComposeControl::Body => Possibility::Possible,
            ComposeControl::Send => new_thread_possibility(compose, NewThreadControl::Send),
            ComposeControl::Attach => new_thread_possibility(compose, NewThreadControl::Attach),
            ComposeControl::Topic => new_thread_possibility(compose, NewThreadControl::Topic),
        },
        ComposeForm::Thread(caps) => match control {
            ComposeControl::Body | ComposeControl::Send => caps.send_possibility(),
            ComposeControl::Attach => caps.possibility(ThreadControl::Attach, None),
            ComposeControl::Topic => caps.possibility(ThreadControl::Subject, None),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::Rail;
    use crate::capabilities::derive_capabilities;
    use crate::thread::ThreadFlavor;

    #[test]
    fn the_new_thread_form_answers_through_its_own_predicate() {
        let compose = ComposeState::default();
        for (control, twin) in [
            (ComposeControl::Send, NewThreadControl::Send),
            (ComposeControl::Attach, NewThreadControl::Attach),
            (ComposeControl::Topic, NewThreadControl::Topic),
        ] {
            assert_eq!(
                compose_control_possibility(ComposeForm::NewThread(Some(&compose)), control),
                new_thread_possibility(Some(&compose), twin),
                "{control:?}"
            );
        }
        assert!(
            compose_control_possibility(
                ComposeForm::NewThread(Some(&compose)),
                ComposeControl::Body
            )
            .is_possible()
        );
        for control in [
            ComposeControl::Send,
            ComposeControl::Attach,
            ComposeControl::Topic,
        ] {
            assert_eq!(
                compose_control_possibility(ComposeForm::NewThread(None), control),
                Possibility::Absent,
                "{control:?}"
            );
        }
        assert!(
            compose_control_possibility(ComposeForm::NewThread(None), ComposeControl::Body)
                .is_possible(),
            "typing opens the draft"
        );
    }

    #[test]
    fn the_reply_bar_answers_from_the_threads_capabilities() {
        let bridged = derive_capabilities(Rail::Bridged, ThreadFlavor::OneToOne);
        let form = ComposeForm::Thread(&bridged);
        assert_eq!(
            compose_control_possibility(form, ComposeControl::Body),
            bridged.send_possibility()
        );
        assert_eq!(
            compose_control_possibility(form, ComposeControl::Send),
            bridged.send_possibility()
        );
        assert_eq!(
            compose_control_possibility(form, ComposeControl::Attach),
            bridged.possibility(ThreadControl::Attach, None)
        );
        assert_eq!(
            compose_control_possibility(form, ComposeControl::Topic),
            Possibility::Absent,
            "a bridged rail carries no topic"
        );
        let shut = ThreadCapabilities {
            can_send: false,
            ..derive_capabilities(Rail::FaunaMls, ThreadFlavor::OneToOne)
        };
        assert!(
            !compose_control_possibility(ComposeForm::Thread(&shut), ComposeControl::Body)
                .is_possible(),
            "a room that takes no send keeps its body read-only"
        );
    }
}
