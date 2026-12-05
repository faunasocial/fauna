"""tier_3 e2e: the macOS Cmd+K quick switcher sheet (open, pick, Escape).

Authority: ``docs/goal/architecture/apps/macos.md`` § Quick Switcher — Cmd+K opens a
sheet over the main window (a search field and the matching conversations, files
and sidebar pages); Escape or a pick dismisses it, and a pick navigates to the
target. The sheet's width cap is ``docs/goal/ui/README.md`` § Navigation model →
*Floors*; this file pins the behaviour, not the width.

Ids: ``quick-switcher``, ``quick-switcher-search``, ``quick-switcher-item`` (indexed,
scoped by its declared position) and ``quick-switcher-open`` (ui.yaml
``global.platform_elements.macos``).

**What the test does not witness: the key chord.** Cmd+K is a SwiftUI menu command,
which sits outside the view tree the e2e registry reads, so the driver opens the
switcher through ``quick-switcher-open`` — the same one-line action the menu item
runs (``showingQuickSwitcher = true``). Pressing the chord itself would need a
driver that can invoke a menu command or send a modified key; that mile is the
only part a keystroke adds, and it is one line of SwiftUI.

macOS-only: the other six apps have no quick switcher (ui.yaml declares the ids
under ``platform_elements.macos``).
"""
from __future__ import annotations

import time

import pytest

from helpers.budgets import UI_SETTLE_S

pytestmark = [pytest.mark.tier1, pytest.mark.tier_3, pytest.mark.macos]

OPEN = "quick-switcher-open"
SHEET = "quick-switcher"
SEARCH = "quick-switcher-search"
ITEM = "quick-switcher-item"

# The sidebar page the pick journey navigates to, found by its visible label.
TARGET_QUERY = "media"
TARGET_VIEW = "media"


def _wait_gone(driver, element_id: str, timeout: float = UI_SETTLE_S) -> None:
    """Wait (condition-based, no fixed sleep) until ``element_id`` is not visible."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not driver.is_visible(element_id):
            return
        time.sleep(0.1)
    raise AssertionError(f"{element_id} still visible after {timeout}s")


def _current_view(driver) -> str:
    return driver.get_state("nav")["stack"][0]["view"]


class TestQuickSwitcher:
    @pytest.fixture(scope="class")
    def app(self, persistent_app, nest_instance, test_user):
        """Log in once, start on the feed."""
        persistent_app.driver.set_state({
            "session": {
                "authenticated": True,
                "node_url": nest_instance["url"],
                "secret_hex": test_user["signing_key"].encode().hex(),
                "handle": "e2e-quick-switcher-user",
                "actor_id": test_user["actor_id_hex"],
                "device_id": "test-device-quick-switcher",
            },
            "nav": {"stack": [{"view": "feed"}]},
        })
        return persistent_app

    @pytest.fixture(autouse=True)
    def _start_on_feed_closed(self, app):
        """Each test starts with the switcher closed on the feed page."""
        d = app.driver
        if d.is_visible(SHEET):
            d.press_key(SHEET, "Escape")
            _wait_gone(d, SHEET)
        d.set_state({"nav": {"stack": [{"view": "feed"}]}})

    def test_open_shows_the_sheet_and_the_search_field(self, app):
        d = app.driver
        d.click(OPEN)
        d.wait_for(SHEET, timeout=UI_SETTLE_S)
        d.wait_for(SEARCH, timeout=UI_SETTLE_S)
        # The empty-query list is the sidebar pages — a pick target even before typing.
        d.wait_for(ITEM, timeout=UI_SETTLE_S, scope=f"{ITEM}[0]")

    def test_pick_navigates_and_dismisses(self, app):
        d = app.driver
        assert _current_view(d) == "feed"
        d.click(OPEN)
        d.wait_for(SEARCH, timeout=UI_SETTLE_S)
        d.fill(SEARCH, TARGET_QUERY)

        # Find the sidebar-page row by its title (a file or thread can match the same
        # query, and rows sort by score) — latency-independent: wait for it to appear.
        deadline = time.monotonic() + UI_SETTLE_S
        picked = None
        while picked is None and time.monotonic() < deadline:
            for i in range(15):
                scope = f"{ITEM}[{i}]"
                if not d.is_visible(ITEM, scope=scope):
                    break
                title = d.get_attr(ITEM, "value", scope=scope) or ""
                if title.strip().lower() == TARGET_QUERY:
                    picked = scope
                    break
            else:
                continue
            if picked is None:
                time.sleep(0.1)
        assert picked is not None, (
            f"no quick-switcher-item titled {TARGET_QUERY!r} after typing it"
        )

        d.click(ITEM, scope=picked)
        _wait_gone(d, SHEET)
        assert _current_view(d) == TARGET_VIEW, (
            f"a pick should open the {TARGET_VIEW} page, got {_current_view(d)!r}"
        )

    def test_escape_dismisses_without_navigating(self, app):
        d = app.driver
        d.click(OPEN)
        d.wait_for(SHEET, timeout=UI_SETTLE_S)
        d.press_key(SHEET, "Escape")
        _wait_gone(d, SHEET)
        assert _current_view(d) == "feed", "Escape must not navigate"
