"""tier_3 e2e: the macOS driver's layout-class doors — ``driver.set_window_size``
sizes the main window through the in-process agent's ``window_set_size`` and
``driver.layout_class()`` reads back the class the app's one observer decided
(FaunaKit's ``FaunaLayout`` over the shared thresholds;
``docs/goal/ui/README.md`` § Navigation model).

Why it exists: every ``layout_class()`` branch and a driver-level walk at each
class (``docs/goal/architecture/e2e-systematic-ui-walks.md`` § Layout classes)
rest on a real resize reaching the app's observer and the class coming back as
the app decided it. It is the driver's contract test, not a sample of layouts:
the layout invariants are the walk's. The compact half drives the narrow
layout's click paths the actions key on that class, as the tui twin
``test_window_size_driver.py`` does: the bottom bar and the More hub
(``more-tab`` → a ``{page}-tab`` row → ``more-back-button``) and the gated
``admin-tab`` on the Settings root (``AdminActions.enter_by_click``), whose
rail is the root of the shell's push stack in a compact window. The floor
half measures the window's content width (the app's ``layout_size``) at the
320-point floor with each formerly two-column page open, and the feed's push
stack keeps its selection across every threshold.

tier_3: a real nest and a real app, nothing stubbed.
"""

import pytest

pytestmark = [
    pytest.mark.tier_3,
    pytest.mark.macos,
]


def test_a_resize_reaches_the_app_at_every_wider_class(admin_main_app):
    """Each class from medium up reads back as itself, and the page open
    before the first resize is still open after the last."""
    driver = admin_main_app.driver
    driver.wait_for("feed-tab", timeout=30.0)
    try:
        for layout_class in ("expanded", "large", "medium", "expanded"):
            driver.set_window_size(layout_class)
            assert driver.layout_class() == layout_class
            assert driver.is_visible("feed-tab"), (
                f"the page nav survives the move to {layout_class}: "
                f"{driver.diagnose('feed-tab')}"
            )
    finally:
        driver.set_window_size("expanded")


def test_compact_paints_the_bar_and_reaches_every_page(admin_main_app):
    """compact → the bar, the hub and the gated tab on the Settings root, by
    clicks; the admin sub-page opened there survives every wider class."""
    driver = admin_main_app.driver
    driver.wait_for("feed-tab", timeout=30.0)
    try:
        driver.set_window_size("compact")
        assert driver.layout_class() == "compact"
        driver.wait_for("more-tab", timeout=15.0)
        assert driver.is_absent("profile-tab"), (
            "a compact window keeps profile-tab in the More hub, off the bar: "
            f"{driver.diagnose('profile-tab')}"
        )
        driver.click("more-tab")
        driver.wait_for("more-view", timeout=15.0)
        driver.click("profile-tab")
        driver.wait_for("more-back-button", timeout=15.0)
        driver.click("more-back-button")
        driver.wait_for("more-view", timeout=15.0)

        admin_main_app.admin.enter_by_click()
        dashboard_row = "admin-nav-row[admin-dashboard]"
        driver.wait_for(dashboard_row, timeout=15.0)
        driver.click(dashboard_row)
        driver.wait_for("admin-dashboard-heading", timeout=15.0)
        assert driver.is_absent(dashboard_row), (
            "a compact admin sub-page is pushed over its rail: "
            f"{driver.diagnose(dashboard_row)}"
        )

        for layout_class in ("medium", "expanded", "large"):
            driver.set_window_size(layout_class)
            assert driver.layout_class() == layout_class
            assert driver.is_visible("admin-dashboard-heading"), (
                f"the open admin page survives the move to {layout_class}: "
                f"{driver.diagnose('admin-dashboard-heading')}"
            )
            assert driver.is_absent("more-tab"), driver.diagnose("more-tab")
    finally:
        driver.set_window_size("expanded")


#: The pages that were a fixed two-column split before the layout classes,
#: each with an element its compact pane paints: (page, bar tab or None for a
#: More-hub page, landmark).
_FLOOR_PAGES = (
    ("contacts", "contacts-tab", "contacts-view"),
    ("feed", "feed-tab", "compose-text-field"),
    ("conversations", "conversations-tab", "new-conversation-button"),
    ("media", None, "media-view-toggle"),
)

#: The desktop floor's width (`fauna_core::presentation::layout::FLOOR_WIDTH_UNITS`).
_FLOOR_WIDTH = 320.0


def _measured_width(driver) -> float | None:
    size = driver.get_state("layout_size")
    return None if size is None else float(size["width"])


def test_every_split_page_lays_out_at_the_floor(admin_main_app):
    """A compact window is the 320-point floor (the driver's compact width),
    and the window's measured content width stays at it with each formerly
    two-column page open: no column minimum holds the window wider
    (`docs/goal/ui/README.md` § Navigation model → *Floors*)."""
    from helpers.waiting import wait_until

    driver = admin_main_app.driver
    driver.wait_for("feed-tab", timeout=30.0)
    try:
        driver.set_window_size("compact")
        for page, tab, landmark in _FLOOR_PAGES:
            if tab is None:
                driver.click("more-tab")
                driver.wait_for("more-view", timeout=15.0)
                driver.click(f"{page}-tab")
            else:
                driver.click(tab)
            try:
                driver.wait_for(landmark, timeout=15.0)
            except TimeoutError as exc:
                # A pane wider than the window is laid out off its edge, so
                # the landmark itself may be what a held-wide page loses.
                raise AssertionError(
                    f"the {page} page's {landmark} never showed in a compact "
                    f"window measured {_measured_width(driver)!r} points wide "
                    f"(the floor is {_FLOOR_WIDTH:g}): {exc}"
                ) from exc
            wait_until(
                lambda: (w := _measured_width(driver)) is not None
                and w <= _FLOOR_WIDTH + 0.5 or None,
                15.0,
                diagnose=lambda: (
                    f"the {page} page holds the window at "
                    f"{_measured_width(driver)!r} points, wider than the "
                    f"{_FLOOR_WIDTH:g}-point floor (layout_class "
                    f"{driver.layout_class()!r}, error {driver.error_text()!r})"
                ),
            )
            assert driver.layout_class() == "compact"
            if tab is None:
                driver.click("more-back-button")
                driver.wait_for("more-view", timeout=15.0)
                driver.click("feed-tab")
                driver.wait_for("compose-text-field", timeout=15.0)
    finally:
        driver.set_window_size("expanded")


def test_feed_is_one_pane_in_compact_and_keeps_its_selection(admin_main_app):
    """compact paints the feed as a push stack — the selected feed's posts
    with back to the feed list — and widening shows list + those posts; the
    selection (Local) survives each threshold (`docs/goal/ui/README.md`
    § Navigation model → *Page shape per class*)."""
    driver = admin_main_app.driver
    driver.wait_for("feed-tab", timeout=30.0)
    try:
        driver.click("feed-tab")
        driver.wait_for("feed-local-item", timeout=15.0)
        driver.set_window_size("compact")
        driver.wait_for("compose-text-field", timeout=15.0)
        assert driver.is_absent("feed-local-item"), (
            "a compact feed pushes the posts over the feed list: "
            f"{driver.diagnose('feed-local-item')}"
        )
        for layout_class in ("medium", "expanded", "large"):
            driver.set_window_size(layout_class)
            driver.wait_for("feed-local-item", timeout=15.0)
            assert driver.is_visible("compose-text-field"), (
                f"{layout_class} paints the feed list beside its posts: "
                f"{driver.diagnose('compose-text-field')}"
            )
            assert driver.get_attr("feed-local-item", "state") == "on", (
                f"the Local selection survives the move to {layout_class}"
            )
    finally:
        driver.set_window_size("expanded")


def test_short_is_a_declared_absence_on_macos(admin_main_app):
    """The desktop floor is the short line itself: asking for a short window
    is refused loudly, never a silent no-op."""
    with pytest.raises(NotImplementedError):
        admin_main_app.driver.set_window_size("medium", short=True)
