"""tier_3 e2e: the driver's two layout-class doors — ``driver.set_window_size``
puts the app's window in a class and ``driver.layout_class()`` reads the class
the app itself decided back from its state (``layout_class``,
``docs/goal/ui/README.md`` § Navigation model; convention 3 of
``docs/goal/architecture/e2e-conventions.md``).

Why it exists: the in-process walk proves every surface at every class
(``apps/fauna-tui/src/walk.rs``), but only through the model; this proves the
real seam a driver-level walk and every ``layout_class()`` branch rest on — a
resize (tui's pty, web's viewport) reaching the running app's one observer, the class it publishes, and the
narrow layout's click paths the actions key on that class: the More hub
(``more-tab`` → a ``{page}-tab`` row → ``more-back-button``) and the gated
``admin-tab`` on the Settings root (``AdminActions.enter_by_click``). It is the
driver's contract test, not a sample of layouts: the layout invariants are the
walk's.

tier_3: a real nest and a real app, nothing stubbed. tui (a pty resize), web
(a Playwright viewport) and linux (the GTK window's default size) can size
their windows; each other app joins with its own layout-class row.
"""

import pytest

pytestmark = [
    pytest.mark.tier_3,
    pytest.mark.tui,
    pytest.mark.web,
    pytest.mark.linux,
]


def test_a_resize_reaches_the_app_and_compact_reaches_every_page(admin_main_app):
    """compact → the bar, the hub and the gated tab inside Settings, by clicks;
    then every wider class reads back as itself."""
    driver = admin_main_app.driver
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
        driver.wait_for("admin-dashboard-heading", timeout=15.0)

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
