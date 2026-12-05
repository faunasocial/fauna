mod feed_list;
pub mod post_detail;
mod post_list;
mod video_thumbnail;

pub use post_list::PostListHandles;
// The profile's Posts tab paints its author window through the feed's own cards
// (`profile.md` § The Posts tab → *What a row is*).
pub(crate) use post_list::paint_post_cards;
// The cue probe (`feed::viewport`) reads the inline player's progress.
pub(crate) use video_thumbnail::{is_engaged, played_position_us};
// Shared by the document walker's quoted-post embed (`views::document`) as well
// as the feed post list/detail — the muted "unverified source" badge builder.
pub use post_list::{build_delegated_origin_badge, build_unverified_badge};

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;

use crate::client::FaunaClient;
use crate::feed::host::LinuxFeedManager;
use crate::feed::observer;
use fauna_feed::{BridgeFeedView, FeedSummaryView};

/// Handles for the feed view returned to `app.rs`.
#[allow(dead_code)]
pub struct FeedViewHandles {
    /// The NavigationSplitView itself.
    pub split: adw::NavigationSplitView,
    /// Opens the Feed post-detail pane for a post named only by id — the
    /// `search-result-item` deep-link door (`ui/search.md` § Where logic lives
    /// → Result navigation (deep link)). Resolves via `FeedManager::resolve_post`
    /// first, so a post the timeline never loaded still renders real content
    /// instead of a blank dialog.
    pub open_post_detail: Rc<dyn Fn(String)>,
    /// [`Self::open_post_detail`] for a post named with the nest that holds it
    /// (`Some(home_nest_url)`) — the room search's post hit in a room homed on
    /// another nest; it resolves through `FeedManager::resolve_post_from`
    /// (`room-search.md` § The surface → *Opening a hit*).
    pub open_post_detail_from: Rc<dyn Fn(String, Option<String>)>,
}

/// Build the full feed view: a navigation split with the feed selector on the
/// left and the post list on the right, rendered entirely from the shared
/// `FeedManager` snapshot via a `FeedSnapshotObserver`. The manager must already be
/// initialised (`crate::feed::host::init`) — `build_main_window` does that right
/// before calling this.
pub fn build_feed_view(client: &Rc<FaunaClient>) -> (adw::NavigationSplitView, FeedViewHandles) {
    let manager = crate::feed::host::manager()
        .expect("feed manager must be initialised before build_feed_view");
    let rt = client.runtime_handle();

    let (list_widget, feed_list_handles) =
        feed_list::build_feed_list_with_boxes(&manager, client, &rt);
    let (post_widget, post_list_handles) = post_list::build_post_list_wired(&manager, client, &rt);

    let list_page = adw::NavigationPage::builder()
        .title(crate::i18n::strings::common::FEED)
        .child(&list_widget)
        .build();
    let detail_page = adw::NavigationPage::builder()
        .title(crate::i18n::strings::common::POSTS)
        .child(&post_widget)
        .build();

    let split = adw::NavigationSplitView::new();
    split.set_sidebar(Some(&list_page));
    split.set_content(Some(&detail_page));
    // The feed always holds a selection — Local until another feed is picked
    // (`paint_selector_choice`) — so a collapsed split opens on that feed's
    // posts, with the way back to the feed list (`ui/README.md` § Navigation
    // model). A press on a feed row pushes its posts again.
    crate::layout_class::note_selection(&split, Some("feed"));

    let trending_list = feed_list_handles.trending_list.clone();
    let local_list = feed_list_handles.local_list.clone();
    let feeds_list = feed_list_handles.feeds_list.clone();
    let bridge_list = feed_list_handles.bridge_list.clone();
    let subscribe_btn = feed_list_handles.subscribe_btn.clone();
    // Built from a BORROW of `post_list_handles` (not yet moved into the
    // observer loop below) — the deep-link door search wires into its
    // `search-result-item` activation.
    let open_post_detail =
        post_list::open_post_detail_fn(&post_list_handles, &manager, client, &rt);
    let open_post_detail_from =
        post_list::open_post_detail_from_fn(&post_list_handles, &manager, client, &rt);

    // The two selector lists (Trending + the user's own feeds) share one logical
    // selection: picking one clears the other's highlight. `unselect_all()`
    // emits `row-selected(None)` **synchronously**, which the handlers below
    // would otherwise read as "re-query the local feed" — so a shared suppress
    // flag, set around every *programmatic* clear, makes the cleared list's
    // handler a no-op. GTK signals are all on the main thread, so `Cell` suffices.
    let suppress = Rc::new(Cell::new(false));

    // Trending (`feed-trending-item`) → the built-in virtual feed.
    {
        let m = Arc::clone(&manager);
        let rt = rt.clone();
        let feeds_list = feeds_list.clone();
        let local_list = local_list.clone();
        let suppress = Rc::clone(&suppress);
        trending_list.connect_row_selected(move |_, row| {
            if suppress.get() || row.is_none() {
                return; // programmatic clear, or a deselect (feeds_list drives local)
            }
            suppress.set(true);
            feeds_list.unselect_all();
            local_list.unselect_all();
            suppress.set(false);
            let m = Arc::clone(&m);
            rt.spawn(async move { m.select_trending_feed().await });
        });
        trending_list.connect_row_activated(|list, row| {
            if !row.is_selected() {
                list.select_row(Some(row));
            }
            crate::layout_class::show_detail_from(list);
        });
    }

    // Local (`feed-local-item`) → the nest's local feed via the shared
    // `select_feed(None)`; clears the other lists' highlights.
    {
        let m = Arc::clone(&manager);
        let rt = rt.clone();
        let feeds_list = feeds_list.clone();
        let trending_list = trending_list.clone();
        let suppress = Rc::clone(&suppress);
        local_list.connect_row_selected(move |_, row| {
            if suppress.get() || row.is_none() {
                return; // programmatic clear
            }
            suppress.set(true);
            feeds_list.unselect_all();
            trending_list.unselect_all();
            suppress.set(false);
            let m = Arc::clone(&m);
            rt.spawn(async move { m.select_feed(None).await });
        });
        local_list.connect_row_activated(|list, row| {
            if !row.is_selected() {
                list.select_row(Some(row));
            }
            crate::layout_class::show_detail_from(list);
        });
    }

    // Feed-item selection → re-query that feed; no row selected ⇒ the nest's
    // local feed. The row index maps 1:1 into `snapshot.feeds` (`render_feeds`
    // appends in order) — the post-card idiom. It CANNOT ride `widget_name`:
    // `set_test_id(row, "feed-item")` owns that (the automation finder matches
    // widget_name only), and the old widget-name read silently selected the
    // literal feed id "feed-item" on every click, erroring the re-query.
    {
        let m = Arc::clone(&manager);
        let rt = rt.clone();
        let trending_list = trending_list.clone();
        let local_list = local_list.clone();
        let suppress = Rc::clone(&suppress);
        feeds_list.connect_row_selected(move |_, row| {
            if suppress.get() {
                return; // programmatic clear (Trending was picked)
            }
            let feed_id = row.and_then(|r| {
                let idx = usize::try_from(r.index()).ok()?;
                m.snapshot().feeds.get(idx).map(|f| f.feed_id.clone())
            });
            // A `None` here is a deselect — including the feed-list rebuild on a
            // feeds change (`render_feeds` clears the list). Don't stomp an
            // active Trending selection back to the local feed.
            if feed_id.is_none() && m.snapshot().trending_selected {
                return;
            }
            // Picking a real custom feed clears the Trending row's highlight.
            if row.is_some() {
                suppress.set(true);
                trending_list.unselect_all();
                local_list.unselect_all();
                suppress.set(false);
            }
            let m = Arc::clone(&m);
            rt.spawn(async move { m.select_feed(feed_id).await });
        });
        // The automation agent's ListBoxRow "click" emits only
        // `row-activated` (a pointer click selects first, so this is a no-op
        // for real users): route activation into selection so both input
        // paths hit the single `row_selected` re-query above exactly once.
        feeds_list.connect_row_activated(|list, row| {
            if !row.is_selected() {
                list.select_row(Some(row));
            }
            crate::layout_class::show_detail_from(list);
        });
    }

    // ── Observer → main-thread refresh loop ──────────────────────────────
    // The feeds/bridge lists are only re-rendered when they actually change
    // (cheap PartialEq), so a frequent post-only refresh never rebuilds the
    // selector rows (which would fire `row_selected(None)` and reset the
    // selection on every tick).
    {
        let manager_loop = Arc::clone(&manager);
        let client_loop = Rc::clone(client);
        let rt_loop = rt.clone();
        let feeds_list = feeds_list.clone();
        let trending_list = trending_list.clone();
        let local_list = local_list.clone();
        let suppress = Rc::clone(&suppress);
        let bridge_list = bridge_list.clone();
        let subscribe_btn = subscribe_btn.clone();
        let feeds_cache: Rc<RefCell<Vec<FeedSummaryView>>> = Rc::new(RefCell::new(Vec::new()));
        let bridge_cache: Rc<RefCell<Vec<BridgeFeedView>>> = Rc::new(RefCell::new(Vec::new()));
        let rx = observer::attach(&manager);
        let content_stack_loop = post_list_handles.content_stack.clone();
        let render = Rc::new(move || {
            refresh(
                &manager_loop,
                &post_list_handles,
                &feeds_list,
                &bridge_list,
                &subscribe_btn,
                &client_loop,
                &rt_loop,
                &feeds_cache,
                &bridge_cache,
            );
            paint_selector_choice(
                &manager_loop.snapshot(),
                &trending_list,
                &local_list,
                &feeds_list,
                &suppress,
            );
        });
        // Initial render so the empty state shows before the first mutation.
        render();
        // A change to the reporter-side hide list (a report just filed, or the
        // list landing after sign-in) is a render source outside the manager's
        // snapshot: repaint the cards through the same path.
        let repaint_rx = crate::report::subscribe_repaint();
        // Both loops below also retire on an actor change: this view's window
        // outlives `destroy()` (the tree never finalizes, so `root()` stays
        // set), and a render after the switch would paint the outgoing actor's
        // cards under the incoming actor's content policy — and count them into
        // its Guardian Notify report (`family-safety.md` § Guardian Notify).
        let built_for = crate::actor_scope::current_generation();
        {
            let render = Rc::clone(&render);
            let content_stack_loop = content_stack_loop.clone();
            let mut was_rooted = false;
            crate::async_helper::spawn_wake_loop(repaint_rx, move || {
                if !crate::actor_scope::poll_still_current(built_for) {
                    return glib::ControlFlow::Break;
                }
                if content_stack_loop.root().is_some() {
                    was_rooted = true;
                } else if was_rooted {
                    return glib::ControlFlow::Break;
                }
                render();
                glib::ControlFlow::Continue
            });
        }
        let mut was_rooted = false;
        crate::async_helper::spawn_wake_loop(rx, move || {
            // Self-terminate once this view's window is torn down, so a
            // re-auth's fresh observer loop doesn't race a dead one.
            if !crate::actor_scope::poll_still_current(built_for) {
                return glib::ControlFlow::Break;
            }
            if content_stack_loop.root().is_some() {
                was_rooted = true;
            } else if was_rooted {
                return glib::ControlFlow::Break;
            }
            render();
            glib::ControlFlow::Continue
        });
    }

    // Refresh when the feed becomes visible — re-list feeds + bridge feeds and
    // reload the current selection (the feed has no poll backstop, so a nav
    // back must re-pull).
    {
        let m = Arc::clone(&manager);
        let rt = rt.clone();
        split.connect_map(move |_| {
            let m = Arc::clone(&m);
            rt.spawn(async move {
                m.refresh_feeds().await;
                m.refresh_bridge_feeds().await;
                m.refresh_available_bridges().await;
                // Re-pull the current selection — preserving Trending, which is
                // not a `selected_feed` id (trending.md § The Trending feed).
                // The shared seam owns that branch, so every re-pull site reads
                // the same one line instead of re-deriving it.
                m.refresh_current_feed().await;
            });
        });
    }

    let handles = FeedViewHandles {
        split: split.clone(),
        open_post_detail,
        open_post_detail_from,
    };
    (split, handles)
}

/// Re-read the snapshot and re-render every pane. The selector lists rebuild
/// only when changed (so a post-only refresh leaves the selection intact).
#[allow(clippy::too_many_arguments)]
fn refresh(
    manager: &Arc<LinuxFeedManager>,
    post_handles: &PostListHandles,
    feeds_list: &gtk::ListBox,
    bridge_list: &gtk::ListBox,
    subscribe_btn: &gtk::Button,
    client: &Rc<FaunaClient>,
    rt: &tokio::runtime::Handle,
    feeds_cache: &RefCell<Vec<FeedSummaryView>>,
    bridge_cache: &RefCell<Vec<BridgeFeedView>>,
) {
    let snap = manager.snapshot();
    // Show the subscribe affordance only when the nest supports at least one
    // bridge (Dim 3 gating — never offer a feed-subscribe for a protocol the
    // nest can't serve).
    subscribe_btn.set_visible(!snap.available_bridges.is_empty());
    if *feeds_cache.borrow() != snap.feeds {
        feed_list::render_feeds(feeds_list, &snap.feeds, manager, rt);
        *feeds_cache.borrow_mut() = snap.feeds.clone();
    }
    if *bridge_cache.borrow() != snap.bridge_feeds {
        feed_list::render_bridge_feeds(bridge_list, &snap.bridge_feeds, manager, rt);
        *bridge_cache.borrow_mut() = snap.bridge_feeds.clone();
    }
    post_list::render_posts(post_handles, &snap, manager, client, rt);
}

/// Paint the selector's current choice from the snapshot — the entry in force
/// is selected and every other list cleared, launch included, by the one rule
/// every app paints from (`FeedSnapshot::selector_choice`; `ui/feed.md`
/// § Element IDs, `feed-local-item`: "selected while the selection is Local").
/// Before this, nothing was selected until a row was pressed, so the entry in
/// force was unnamed at launch (the one-of-N rule, `ui/README.md`), and a
/// press moved only its own list's highlight. Runs under `suppress`, so the
/// lists' own selection handlers read it as programmatic and dispatch nothing.
fn paint_selector_choice(
    snap: &fauna_feed::FeedSnapshot,
    trending_list: &gtk::ListBox,
    local_list: &gtk::ListBox,
    feeds_list: &gtk::ListBox,
    suppress: &Cell<bool>,
) {
    use fauna_feed::FeedSelectorChoice as Choice;
    let choice = snap.selector_choice();
    let feed_row = match choice {
        Choice::Feed(id) => snap
            .feeds
            .iter()
            .position(|f| f.feed_id == id)
            .and_then(|i| i32::try_from(i).ok())
            .and_then(|i| feeds_list.row_at_index(i)),
        _ => None,
    };
    let only = |list: &gtk::ListBox, row: Option<gtk::ListBoxRow>| match row {
        Some(row) if !row.is_selected() => list.select_row(Some(&row)),
        Some(_) => {}
        None if list.selected_row().is_some() => list.unselect_all(),
        None => {}
    };
    suppress.set(true);
    only(
        trending_list,
        (choice == Choice::Trending)
            .then(|| trending_list.row_at_index(0))
            .flatten(),
    );
    only(
        local_list,
        (choice == Choice::Local)
            .then(|| local_list.row_at_index(0))
            .flatten(),
    );
    only(feeds_list, feed_row);
    suppress.set(false);
}

/// First `gtk::Label` in a widget subtree (depth-first), so a test can read
/// the count label nested inside an interaction button's or engagement
/// indicator's icon+count box. Shared by `post_list`'s and `post_detail`'s own
/// tests, which each hand-copied this walk under their own private
/// `first_label` before this lift.
#[cfg(test)]
pub(super) fn first_label(root: &impl gtk::prelude::IsA<gtk::Widget>) -> Option<gtk::Label> {
    fn walk(w: &gtk::Widget) -> Option<gtk::Label> {
        if let Some(l) = w.downcast_ref::<gtk::Label>() {
            return Some(l.clone());
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            if let Some(found) = walk(&child) {
                return Some(found);
            }
            c = child.next_sibling();
        }
        None
    }
    walk(root.upcast_ref())
}
