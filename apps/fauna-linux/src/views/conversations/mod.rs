//! Conversations page orchestrator.
//!
//! Wires the list pane + detail pane (3-state stack) over a shared
//! `ConversationsManager`. Subscribes a `GtkConversationsObserver` and
//! drives a `Refresh` closure on every snapshot tick that re-reads the
//! current snapshot + thread detail and rebuilds widget contents.
//!
//! Cheap full-rebuild model mirrors Windows Phase 5c — small lists, no
//! diffing. The observer marshals onto the GTK main loop via
//! `glib::MainContext::default().spawn_local`.

mod add_participant_overlay;
pub mod compose_bar;
mod compose_decoration;
pub mod compose_toolbar;
pub mod detail;
pub mod list;
pub mod message_bubble;
// `pub` so the folders Sharing UI can reuse the picker (priority #2 — no new
// picker IDs; folders.md § Sharing reuses the conversations recipient-picker).
pub mod recipient_picker;
mod rename_overlay;
mod room_labelers;
mod room_search;
mod room_settings_overlay;
mod subject_divider;
mod thread_header;

use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use gtk::glib;

use fauna_conversations::ConversationsManager;

use crate::conversations::observer;

/// The shared answer for a thread or room control a role or the rail decides
/// (`ThreadCapabilities::possibility`; `ui/conversations.md` § Errors & edge
/// cases → *Controls this person can never use*), for the viewer's role in
/// the room (`None` on a policy-less thread). Every such control on this page
/// is painted from it through [`crate::possible::paint`] and its handler asks
/// the same answer, so linux never decides absent-versus-blocked itself.
pub(crate) fn thread_control(
    detail: &fauna_conversations::snapshot::ThreadDetail,
    control: fauna_conversations::ThreadControl,
) -> fauna_core::possibility::Possibility {
    let my_role = detail.room.as_ref().and_then(|room| room.my_role);
    detail.capabilities.possibility(control, my_role)
}

/// Whether `control` is possible in the open new-thread composer — the same
/// `new_thread_possibility` answer [`compose_bar::ComposeBar::paint_new_thread_controls`]
/// painted, asked again by the handler (`ui/README.md` § Offer only what is
/// possible, rule 6). A refusal is said on `error-message` with the reason the
/// paint showed, never dropped (rule 7); `false` means the handler stops.
pub(crate) fn new_thread_control(
    manager: &ConversationsManager,
    client: &crate::client::FaunaClient,
    control: fauna_conversations::NewThreadControl,
) -> bool {
    let compose = manager.snapshot().new_thread_compose;
    let answer = fauna_conversations::new_thread_possibility(compose.as_ref(), control);
    if let Some(reason) = answer.reason() {
        client.tx().send(crate::app::UiMessage::Action(
            crate::app::ActionResult::FailedLocalized {
                message: reason.resolve(crate::i18n::strings::lookup),
            },
        ));
    }
    answer.is_possible()
}

/// Build the conversations page widget. Returns the outer `NavigationSplitView`
/// for placement into the main window's `gtk::Stack`. The page owns its own
/// observer subscription; calling `build_conversations_view` repeatedly
/// would attach multiple observers — the orchestrator is intended to be
/// called once per app session.
///
/// `member_reviews` is the window's post-succession review roster, shared with
/// the contacts badge — the one piece of this page's state it does not own.
///
/// `open_room_post` is the feed page's deep-link door for a room-search post hit:
/// the post's id and the room's home when another nest holds it.
pub fn build_conversations_view(
    manager: Arc<ConversationsManager>,
    client: std::rc::Rc<crate::client::FaunaClient>,
    rt: tokio::runtime::Handle,
    member_reviews: std::rc::Rc<crate::settings::member_review::Roster>,
    open_room_post: std::rc::Rc<dyn Fn(String, Option<String>)>,
) -> adw::NavigationSplitView {
    // The session's own actor — never `active_actor_id_hex()`, which can name
    // a different account than the one this process serves on a bound
    // (secondary) launch (`account-scoping.md:818-837`).
    let actor_id_hex = client.actor_id().unwrap_or_default();
    let list_pane = list::ConversationList::new(manager.clone(), actor_id_hex, rt.clone());
    let detail_pane = detail::ConversationDetail::new(
        manager.clone(),
        client,
        rt.clone(),
        member_reviews,
        open_room_post,
    );

    // Wrap in NavigationSplitView (mirrors the previous layout shape).
    let list_page = adw::NavigationPage::builder()
        .title(crate::i18n::strings::conversations::list::TITLE)
        .child(&list_pane.root)
        .build();
    // The detail's header carries the way back to the list while the split is
    // collapsed (compact's push stack); wider, the list beside it is the way
    // back and the header is not painted.
    let detail_header = adw::HeaderBar::builder()
        .show_end_title_buttons(false)
        .show_start_title_buttons(false)
        .visible(false)
        .build();
    let detail_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    detail_column.append(&detail_header);
    detail_column.append(&detail_pane.root);
    let detail_page = adw::NavigationPage::builder()
        .title(crate::i18n::strings::conversations::detail::TITLE)
        .child(&detail_column)
        .build();

    let split = adw::NavigationSplitView::new();
    split.set_sidebar(Some(&list_page));
    split.set_content(Some(&detail_page));
    split.connect_collapsed_notify(move |split| {
        detail_header.set_visible(split.is_collapsed());
    });

    // Re-entering the page re-reads the open thread's withheld badges
    // (`dm-message-withheld-badge`): a decision made while the author was elsewhere
    // lands on a thread that stays selected, so the thread-open read alone
    // (`detail.rs`) would never see it. The snapshot notify repaints.
    {
        let manager = manager.clone();
        let rt = rt.clone();
        split.connect_map(move |_| {
            if let Some(thread_id) = manager.selected_thread_id() {
                let manager = manager.clone();
                rt.spawn(async move { manager.refresh_withheld_messages(thread_id).await });
            }
        });
    }

    // Subscribe to snapshot changes. The receiver runs on the GTK main
    // loop via `spawn_wake_loop`; on every coalesced wake re-render both panes.
    let rx = observer::attach(&manager);
    {
        let manager = manager.clone();
        // Initial render so the empty state shows correctly even
        // before the first mutation.
        refresh(&manager, &list_pane, &detail_pane, &split);
        {
            // Self-terminate when this view's window is torn down. The
            // authenticated window is rebuilt on every session change (re-login,
            // and — in e2e — every `set_state` session patch), each rebuild
            // calling `build_conversations_view` again against the *app-level*
            // `ConversationsManager` singleton. The old window is destroyed
            // (`main.rs` `v.window.destroy()`) but this `spawn_local` task is not
            // explicitly aborted, so without this guard each rebuild leaks an
            // observer + detail pane that keeps re-rendering destroyed widgets
            // forever against the shared manager — and, whenever
            // `snapshot.add_participant` is set, every leaked pane re-presents the
            // add-participant dialog (an N-way dialog storm that wedges the UI).
            // Once our widget tree has been rooted and then loses its window
            // (the rebuild destroyed it), exit: dropping `list_pane`/`detail_pane`
            // closes our now-orphaned dialog and frees the observer, leaving only
            // the live window's observer attached.
            let panes = Rc::new((list_pane, detail_pane));
            let split_weak = split.downgrade();
            // A change to the reporter-side hide list (a report just filed, or
            // the list landing after sign-in) is a render source outside the
            // manager's snapshot: re-render the open thread through the same
            // path, with the same self-terminating guard.
            {
                let panes = Rc::clone(&panes);
                let manager = manager.clone();
                let split_weak = split_weak.clone();
                let mut was_rooted = false;
                crate::async_helper::spawn_wake_loop(
                    crate::report::subscribe_repaint(),
                    move || {
                        if panes.1.root.root().is_some() {
                            was_rooted = true;
                        } else if was_rooted {
                            return glib::ControlFlow::Break;
                        }
                        if let Some(split) = split_weak.upgrade() {
                            refresh(&manager, &panes.0, &panes.1, &split);
                        }
                        glib::ControlFlow::Continue
                    },
                );
            }
            let mut was_rooted = false;
            // A closed channel (sender dropped) shouldn't happen — the loop's
            // exit on it is the right behavior either way.
            crate::async_helper::spawn_wake_loop(rx, move || {
                if panes.1.root.root().is_some() {
                    was_rooted = true;
                } else if was_rooted {
                    return glib::ControlFlow::Break;
                }
                if let Some(split) = split_weak.upgrade() {
                    refresh(&manager, &panes.0, &panes.1, &split);
                }
                glib::ControlFlow::Continue
            });
        }
    }

    split
}

fn refresh(
    manager: &Arc<ConversationsManager>,
    list_pane: &list::ConversationList,
    detail_pane: &detail::ConversationDetail,
    split: &adw::NavigationSplitView,
) {
    let snap = manager.snapshot();
    // The detail shows a new-thread compose over a selected thread (the
    // detail's own stack order), else the selected thread.
    let selection = if snap.new_thread_compose.is_some() {
        Some("new-thread".to_string())
    } else {
        snap.selected_thread_id
            .as_ref()
            .map(|i| format!("thread:{}", i.0))
    };
    crate::layout_class::note_selection(split, selection.as_deref());
    let active_detail = snap
        .selected_thread_id
        .as_ref()
        .and_then(|id| manager.thread_detail(id.clone()));
    list_pane.render_invitations(&snap.room_invitations);
    list_pane.render_sort(snap.sort);
    list_pane.render(
        &snap.threads,
        snap.loaded,
        snap.selected_thread_id.as_ref().map(|i| i.0.as_str()),
    );
    // Linux app doesn't yet thread the local user's display handle
    // through to here; pass empty so all bubbles render as peer for now.
    // Future cleanup can lift this out of session state once the
    // launch flow finishes plumbing it.
    let self_handle = "";
    detail_pane.render(
        &snap,
        active_detail.as_ref(),
        self_handle,
        manager.engine_served_elsewhere(),
        manager.engine_state_needs_newer_app(),
        manager.receive_stopped(),
        manager.unopenable_mail_count(),
    );
}
