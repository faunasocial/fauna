"""tier_3: an iPad window reads medium or wider and paints the sidebar.

`docs/goal/ui/README.md` § Navigation model: an iPad window is medium and
wider (FaunaKit's one observer, `FaunaLayout`), and there ios paints FaunaKit's
shared `FaunaNavSidebar` — every destination a `{page}-tab` row in one column,
no bottom bar and no More hub — over the same selection the compact bar
writes. The rest of the iOS suite drives an iPhone in portrait, compact
(`test_ios_short_window.py` alone turns it), so this is the iPad lane's witness (`ipad_app`, the
`IOS_SIM_IPAD_DEVICE_NAME` simulator).

The walk clicks every sidebar row, as a user would, and asserts the row in
force publishes `state` on and every other row off — the one-of-N current
choice the systematic walk reads — so the selection follows the click and
stays put until the next one. The page cases read the page shape the class
decides (§ Navigation model → *Page shape per class*): Conversations, Contacts
and Feed paint list and detail side by side, two panes, where an iPhone pushes
the detail over the list; Events and Backups paint their list beside the
second region and push the third over it, all three side by side only at
large — which an iPad simulator's window never reads, so those cases branch on
``layout_class()``. Crossing a class with a page open is not driven
here: ios walks at its device's class only (`drivers/ios.py::set_window_size`
is a declared absence, `e2e-systematic-ui-walks.md` § Layout classes).
"""

from __future__ import annotations

import pytest

from helpers import budgets
from helpers.other_profile import seed_accepted_contact
from helpers.waiting import wait_until

pytestmark = [pytest.mark.tier_3, pytest.mark.ios]

#: Every destination the Fauna app's sidebar carries (`MoreHubItem.primary`
#: then `MoreHubItem.catalogue`, ContentView's `wideItems`); the gated
#: `admin-tab` / `family-tab` sit on the Settings root, as ui.yaml places them
#: on mobile.
_ROWS = (
    "conversations-tab", "feed-tab", "contacts-tab", "profile-tab", "events-tab",
    "media-tab", "backups-tab", "bridges-tab", "notifications-tab", "moderation-tab",
    "settings-tab",
)


def _state(d, tab: str) -> str:
    return (d.get_attr(tab, "state") or "").lower()


def _wait_in_force(d, tab: str) -> None:
    wait_until(
        lambda: _state(d, tab) == "on"
        and all(_state(d, other) == "off" for other in _ROWS if other != tab),
        budgets.UI_SETTLE_S,
        diagnose=lambda: (
            f"{tab} must publish state=on and every other sidebar row state=off; read "
            + ", ".join(f"{t}={_state(d, t)!r}" for t in _ROWS)
            + f"; error-message={d.get_text('error-message') if d.is_visible('error-message') else ''!r}"
        ),
    )


def test_ipad_reads_medium_or_wider_and_paints_the_sidebar(ipad_app):
    d = ipad_app.driver
    wait_until(
        lambda: d.layout_class() in ("medium", "expanded", "large"),
        budgets.UI_SETTLE_S,
        diagnose=lambda: f"an iPad window must read medium or wider; layout_class={d.layout_class()!r}",
    )
    for row in _ROWS:
        assert d.is_visible(row), (
            f"the iPad sidebar must carry {row}; layout_class={d.layout_class()!r}"
        )
    assert d.is_absent("more-tab"), (
        "an iPad window medium or wider paints the sidebar, never the compact bar's more-tab"
    )


def test_ipad_sidebar_walk_moves_the_selection_by_clicks(ipad_app):
    d = ipad_app.driver
    for row in _ROWS:
        d.click(row)
        _wait_in_force(d, row)
    # The selection stays where the last click put it.
    _wait_in_force(d, _ROWS[-1])
    d.click("conversations-tab")
    _wait_in_force(d, "conversations-tab")


def test_ipad_conversations_paint_list_and_detail_side_by_side(ipad_app):
    """`docs/goal/ui/README.md` § Navigation model → *Page shape per class*:
    medium and wider are two panes, list and detail side by side. Opening a
    thread from the list on an iPad paints its detail beside the list — the
    list's rows stay on screen — where an iPhone pushes the detail over it."""
    d = ipad_app.driver
    conv = ipad_app.conversations
    d.click("conversations-tab")
    _wait_in_force(d, "conversations-tab")
    thread_id = conv.inject_and_open_thread(
        rail="FaunaMls", sender="ipad-split@self-nest.test", body="side by side",
    )
    wait_until(
        lambda: d.is_visible("thread-header") and d.is_visible("conversation-item"),
        budgets.UI_SETTLE_S,
        diagnose=lambda: (
            "an iPad window must paint the thread detail beside the list: "
            f"thread-header visible={d.is_visible('thread-header')}, "
            f"conversation-item visible={d.is_visible('conversation-item')}, "
            f"layout_class={d.layout_class()!r}, opened thread={thread_id!r}; "
            f"error-message={d.get_text('error-message') if d.is_visible('error-message') else ''!r}"
        ),
    )


def _error(d) -> str:
    return d.get_text("error-message") if d.is_visible("error-message") else ""


def test_ipad_contacts_paint_roster_and_profile_side_by_side(ipad_app, nest_instance, test_user):
    """The Contacts pair on an iPad window: the roster is the list and the
    selected contact's Profile the detail (`docs/goal/ui/contacts.md`
    § Relationship to Profile), side by side — a row's tap paints the Profile
    beside the roster, whose rows stay on screen, where an iPhone switches to
    the Profile page."""
    d = ipad_app.driver
    other = seed_accepted_contact(nest_instance, test_user)
    ipad_app.contacts.open_contact_profile(other)
    wait_until(
        lambda: d.is_visible("profile-view") and d.is_visible("contact-row"),
        budgets.UI_SETTLE_S,
        diagnose=lambda: (
            "an iPad window must paint the contact's Profile beside the roster: "
            f"profile-view visible={d.is_visible('profile-view')}, "
            f"contact-row visible={d.is_visible('contact-row')}, "
            f"contacts-tab state={_state(d, 'contacts-tab')!r}, "
            f"layout_class={d.layout_class()!r}; error-message={_error(d)!r}"
        ),
    )
    assert _state(d, "contacts-tab") == "on", (
        "the Profile is the Contacts page's own detail column on an iPad window, "
        f"never a jump to another page; contacts-tab state={_state(d, 'contacts-tab')!r}"
    )


def test_ipad_feed_paints_feed_list_and_posts_side_by_side(ipad_app):
    """The Feed page on an iPad window: the feed list (Local, Trending, the
    custom feeds) beside the selected feed's composer and posts, two panes,
    where an iPhone paints one scrolling column."""
    d = ipad_app.driver
    posts = [
        {"post_id": c * 64, "author": "1" * 64, "body": f"ipad split post {c}"}
        for c in ("a", "b")
    ]
    count = ipad_app.feed.seed_posts(posts)
    assert count == len(posts), f"seeded {len(posts)} posts, the feed paints {count}"
    wait_until(
        lambda: d.is_visible("feed-local-item")
        and d.is_visible("compose-text-field")
        and d.count("post-card") == len(posts),
        budgets.UI_SETTLE_S,
        diagnose=lambda: (
            "an iPad window must paint the feed list beside the posts: "
            f"feed-local-item visible={d.is_visible('feed-local-item')}, "
            f"compose-text-field visible={d.is_visible('compose-text-field')}, "
            f"post-card count={d.count('post-card')}, "
            f"layout_class={d.layout_class()!r}; error-message={_error(d)!r}"
        ),
    )


def _wait_panes(d, page: str, shown: tuple[str, ...], hidden: tuple[str, ...]) -> None:
    """Wait until every pane landmark in ``shown`` is on screen and every one in
    ``hidden`` is gone — the page shape the window's class decides."""
    wait_until(
        lambda: all(d.is_visible(e) for e in shown) and all(not d.is_visible(e) for e in hidden),
        budgets.UI_SETTLE_S,
        diagnose=lambda: (
            f"{page} at layout_class={d.layout_class()!r} must show {shown} and hide {hidden}; read "
            + ", ".join(f"{e} visible={d.is_visible(e)}" for e in shown + hidden)
            + f"; error-message={_error(d)!r}"
        ),
    )


def test_ipad_events_paint_calendars_beside_events_and_the_detail_by_class(ipad_app):
    """Events, a three-region page (`docs/goal/ui/events.md` § Layout & flow):
    on an iPad window the calendar list sits beside the events; an opened event
    is pushed over the events pane in medium and expanded — the calendar list
    still beside it — and joins them as a third pane at large. Back closes it."""
    d = ipad_app.driver
    ev = ipad_app.events
    name = "ipad-split-cal"
    summary = "ipad split event"
    ev.navigate()
    ev.create_calendar(name)
    ev.select_calendar(name)
    ev.create_event(summary, "2026-12-01T10:00", "2026-12-01T11:00")
    _wait_panes(d, "events", ("calendar-item", "event-card"), ())
    ev.open_detail_by_summary(summary)
    if d.layout_class() == "large":
        _wait_panes(d, "events", ("calendar-item", "event-card", "event-detail-summary"), ())
    else:
        _wait_panes(d, "events", ("calendar-item", "event-detail-summary"), ("event-card",))
    ev.leave_detail()
    _wait_panes(d, "events", ("calendar-item", "event-card"), ("event-detail-summary",))


def test_ipad_backups_paint_folders_beside_snapshots_and_the_snapshot_by_class(
    ipad_app, nest_instance, test_user,
):
    """Backups, a three-region page (macOS's `BackupSplitView` shape): on an
    iPad window the folder list sits beside the snapshots; an opened snapshot's
    files are pushed over the snapshots in medium and expanded — the folders
    still beside them — and join them as a third pane at large."""
    from tests.test_backups import _seed_folder_with_snapshot

    d = ipad_app.driver
    bk = ipad_app.backups
    folder, snapshot_id = _seed_folder_with_snapshot(nest_instance, test_user)
    bk.navigate()
    bk.select_folder(folder)
    index = bk.wait_for_snapshot_row(snapshot_id)
    _wait_panes(d, "backups", ("backup-folder-selector", "snapshot-item"), ())
    bk.open_snapshot(index=index)
    if d.layout_class() == "large":
        _wait_panes(d, "backups", ("backup-folder-selector", "snapshot-item", "snapshot-detail-files"), ())
    else:
        _wait_panes(d, "backups", ("backup-folder-selector", "snapshot-detail-files"), ("snapshot-item",))
