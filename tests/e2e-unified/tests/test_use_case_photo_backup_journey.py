"""The `back-up-my-phones-photos` main use case, walked by gestures alone
(`docs/goal/behavior/main-use-cases.md` § The journeys; the steps are on its
page, `docs/use-cases/back-up-my-phones-photos.md`).

A person turns photo backup on once on their phone and then finds the photos
from the phone's library among their files in the app. The journey arranges the
world first: the Photos grant (a SpringBoard alert no in-process driver can
answer, so it is pre-granted with a cold relaunch, `helpers/photo_backup.
prepare_photos_access`) and one photo in the library, which stands in for the
camera. Then, from the feed:

1. Settings → Folders by its tab and rail row.
2. `photo-backup-enable-toggle`, once. Enabling is itself a trigger (the grant
   branch starts the library observer and runs a first pass), so nothing else
   is pressed.
3. Media by its tab, where the photo is listed (`fauna.media.list`, the nest's
   own listing). Media pulls the list only when navigation enters the page, so
   the test re-enters until the row is there; those re-entries come after the
   use case's last act and are the reading of the outcome.

The outcome where a person sees it: the photo from their phone is listed among
their files in the app.

tier_3: a real nest and the real app on a simulator or emulator with a real
photo library. tui, the desktop apps and web have no device photo library — the
photo-backup controls are scoped to iOS, android and macOS in ui.yaml — so the
journey leads on iOS. macOS backs up the host's own Photos library, which an
ordinary launch must not touch (convention 10); it is not marked here.
"""

from __future__ import annotations

import pytest

from helpers import budgets
from helpers.nav_tab_click import click_nav_tab
from helpers.photo_backup import (
    a_real_png,
    a_tag,
    granted,
    media_rows_carrying,
    prepare_photos_access,
)
from helpers.use_case_walk import assert_use_case_walked
from helpers.waiting import describe_photo_backup_funnel, wait_until

pytestmark = [pytest.mark.tier_3, pytest.mark.ios, pytest.mark.android]


@pytest.mark.use_case("back-up-my-phones-photos")
def test_a_person_backs_up_their_phones_photos(logged_in_app, tmp_path):
    app = logged_in_app
    driver = app.driver

    # The world: Photos granted, and a photo already taken.
    prepare_photos_access(app)
    tag = a_tag()
    driver.add_photo_to_library(str(a_real_png(tmp_path, tag=tag)))

    # The use case starts on the feed (its page, docs/use-cases/).
    app.feed.navigate()

    # ── 1. Settings → Folders. ──
    app.backups.navigate_folders(by_click=True)
    wait_until(
        lambda: driver.is_visible("photo-backup-enable-toggle"),
        budgets.UI_SETTLE_S,
        diagnose=lambda: (
            "Settings -> Folders did not render photo-backup-enable-toggle: "
            f"{driver.diagnose('photo-backup-enable-toggle')}"
        ),
    )

    # ── 2. Turn backup on, once. A person who finds it already on does not
    # tap it (helpers/photo_backup.enable_photo_backup's idempotence note).
    if driver.get_attr("photo-backup-enable-toggle", "value") != "on":
        driver.click("photo-backup-enable-toggle")
    granted(app)

    # ── 3. The photo is among my files in the app. ──
    click_nav_tab(driver, "media-tab")
    wait_until(
        lambda: media_rows_carrying(driver, tag),
        budgets.MAIL_AGENT_WRITEBACK_S,
        diagnose=lambda: (
            "the phone's photo never appeared in Media after backup was turned "
            f"on; the pass funnel: {describe_photo_backup_funnel(driver)}; "
            f"error={app.error_text()!r}"
        ),
    )
    assert_use_case_walked(driver, "back-up-my-phones-photos")
