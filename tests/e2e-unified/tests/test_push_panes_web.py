"""tier_3 e2e: web's page shape per layout class — a list / detail page is one
pane with a push stack in a compact window, two panes wider, and the selection
survives the move (``docs/goal/ui/README.md`` § Navigation model → *Page shape
per class*; web's one shape for it is ``PushPanes.svelte`` over
``#lib/panes``' ``paneShape``, unit-tested in ``panes.test.ts``).

What this witnesses that the unit test cannot: the class the running app's
one observer decides reaching the page's panes — the pushed pane painted alone
with its back control (``feed-list-back``, ``event-detail-back``), the back
popping to the list, and widening a pushed detail giving list + that detail.
The general invariants at every class (no sideways scroll, no zero-area text,
first-view reachability) are the systematic walk's, not this file's.

tier_3: a real nest and the real SPA, nothing stubbed. web only: its driver
sizes the viewport, and the back controls are web's ``platform_elements``.
"""

import uuid
from datetime import datetime, timedelta

import pytest

pytestmark = [
    pytest.mark.tier_3,
    pytest.mark.web,
]


def _unique(prefix: str) -> str:
    return f"{prefix}-{uuid.uuid4().hex[:8]}"


def _future_dt(days: int, hour: int) -> str:
    d = (datetime.now() + timedelta(days=days)).replace(hour=hour, minute=0, second=0, microsecond=0)
    return d.strftime("%Y-%m-%dT%H:%M")


def test_feed_opens_on_its_posts_and_back_pops_to_the_feed_list(logged_in_app):
    driver = logged_in_app.driver
    try:
        driver.set_window_size("compact")
        assert driver.layout_class() == "compact"
        driver.click("feed-tab")
        driver.wait_for("feed-list-back", timeout=15.0)
        # negative-visibility-ok: web only — a pane PushPanes does not paint is display:none (no fold), and a back control unpainted is out of the DOM
        assert not driver.is_visible("feed-local-item"), (
            "compact paints the selected feed's posts alone, the feed list "
            f"pushed away: {driver.diagnose('feed-local-item')}"
        )
        driver.click("feed-list-back")
        driver.wait_for("feed-local-item", timeout=15.0)
        # negative-visibility-ok: web only — a pane PushPanes does not paint is display:none (no fold), and a back control unpainted is out of the DOM
        assert not driver.is_visible("feed-list-back"), driver.diagnose("feed-list-back")
        driver.click("feed-local-item")
        driver.wait_for("feed-list-back", timeout=15.0)

        driver.set_window_size("medium")
        assert driver.layout_class() == "medium"
        driver.wait_for("feed-local-item", timeout=15.0)
        # negative-visibility-ok: web only — a pane PushPanes does not paint is display:none (no fold), and a back control unpainted is out of the DOM
        assert not driver.is_visible("feed-list-back"), (
            "medium paints the feed list beside the posts, no back: "
            f"{driver.diagnose('feed-list-back')}"
        )
    finally:
        driver.set_window_size("expanded")


def test_event_detail_is_pushed_in_compact_and_survives_widening(logged_in_app):
    driver = logged_in_app.driver
    ev = logged_in_app.events
    cal_name = _unique("pushcal")
    summary = _unique("PushEvent")
    try:
        driver.set_window_size("expanded")
        ev.navigate()
        ev.create_calendar(cal_name)
        ev.select_calendar(cal_name)
        ev.create_event(summary=summary, start=_future_dt(7, 10), end=_future_dt(7, 11))

        driver.set_window_size("compact")
        assert driver.layout_class() == "compact"
        ev.open_detail_by_summary(summary)
        driver.wait_for("event-detail-back", timeout=15.0)
        # negative-visibility-ok: web only — a pane PushPanes does not paint is display:none (no fold), and a back control unpainted is out of the DOM
        assert not driver.is_visible("event-card"), (
            "compact paints the event detail alone, the list pushed away: "
            f"{driver.diagnose('event-card')}"
        )
        driver.click("event-detail-back")
        driver.wait_for("event-card", timeout=15.0)
        # negative-visibility-ok: web only — a pane PushPanes does not paint is display:none (no fold), and a back control unpainted is out of the DOM
        assert not driver.is_visible("event-detail-summary"), driver.diagnose("event-detail-summary")

        ev.open_detail_by_summary(summary)
        driver.wait_for("event-detail-summary", timeout=15.0)
        driver.set_window_size("medium")
        assert driver.layout_class() == "medium"
        driver.wait_for("event-card", timeout=15.0)
        assert driver.is_visible("event-detail-summary"), (
            "widening a pushed detail gives list + that detail: "
            f"{driver.diagnose('event-detail-summary')}"
        )
        # negative-visibility-ok: web only — a pane PushPanes does not paint is display:none (no fold), and a back control unpainted is out of the DOM
        assert not driver.is_visible("event-detail-back"), driver.diagnose("event-detail-back")
    finally:
        driver.set_window_size("expanded")
