"""Two of the store reviewer's required use cases, walked by gestures alone —
`read-the-terms-and-guidelines` and `find-account-deletion`
(`docs/goal/behavior/main-use-cases.md` § The journeys; the steps are on their
pages, `docs/use-cases/<id>.md`; the reviewer's script is
`docs/goal/architecture/installers/store-review.md` § The review-access notes).

The reviewer's own walk (`helpers/store_reviewer_walk.py`, step 8) reads the
same elements, but reaches Settings by a navigation write, so it walks neither
use case (§ The journeys, point 4: a new journey where the test that reaches the
outcome takes a shortcut). These start where a signed-in person is, on the feed,
and press what the person presses.

* `read-the-terms-and-guidelines` — the Settings tab, then the terms link read
  where it sits: beside the app's version on the Settings page (tui, and the
  phone apps), which on a terminal shows the address itself, since a terminal
  opens no browser. The sidebar shells keep the link on their General page, one
  rail row further, so this path is not theirs and the test is not marked for
  them.
* `find-account-deletion` — the Settings tab, then Account, and the deletion
  section read: its confirmation text and its button, which stays disabled
  because nobody types the confirmation here (the walk's non-destructive
  carve-out — nothing is deleted).

tier_3: a real nest and a real app, nothing stubbed. tui is the lead app; the
other apps run it through the background tester.
"""

from __future__ import annotations

import pytest

from helpers.settings_tab_click import click_settings_tab
from helpers.store_reviewer_walk import TERMS_URL
from helpers.use_case_walk import assert_use_case_walked
from i18n.strings import S

pytestmark = [pytest.mark.tier_3]


@pytest.mark.use_case("read-the-terms-and-guidelines")
@pytest.mark.tui
@pytest.mark.android
@pytest.mark.ios
def test_a_person_finds_the_terms_and_guidelines_in_settings(logged_in_app):
    app = logged_in_app
    d = app.driver
    # Where a signed-in person starts: the feed (before the first act).
    app.feed.navigate()
    click_settings_tab(d)
    d.wait_for("settings-terms-link", timeout=30)
    terms = d.get_text("settings-terms-link") or ""
    assert S.settings.terms_link in terms, (
        f"the Settings terms link reads {terms!r}; error={app.error_text()!r}"
    )
    if d.is_tui():
        assert TERMS_URL in terms, (
            f"a terminal shows the terms address itself; the link reads {terms!r}"
        )
    assert_use_case_walked(d, "read-the-terms-and-guidelines")


@pytest.mark.use_case("find-account-deletion")
def test_a_person_finds_where_to_delete_the_account_without_deleting_it(logged_in_app):
    app = logged_in_app
    d = app.driver
    app.feed.navigate()
    # The Settings tab, then the Account rail row, by their clicks.
    app.settings.open_rail_row_by_click("account-settings-link",
                                        "settings-delete-confirm-text")
    text = (d.get_text("settings-delete-confirm-text") or "").strip()
    assert text, (
        "Settings → Account must state what deleting the account does; "
        f"error={app.error_text()!r}"
    )
    assert d.is_visible("settings-delete-account-button"), (
        f"the delete button beside its confirmation: "
        f"{d.diagnose('settings-delete-account-button')}"
    )
    assert not d.is_enabled("settings-delete-account-button"), (
        "account deletion must stay disarmed until its confirmation is typed — "
        "this test never types it"
    )
    assert_use_case_walked(d, "find-account-deletion")
