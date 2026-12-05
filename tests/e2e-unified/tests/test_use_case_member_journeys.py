"""Two of the invited member's required use cases, walked by gestures alone —
`sign-in-on-a-second-device` and `notice-a-new-message`
(`docs/goal/behavior/main-use-cases.md` § The journeys; the moments are on
their pages, `docs/use-cases/<id>.md`).

No earlier test walked either by gestures (§ The journeys, point 4): the suite's
second devices are signed in by state (`alice_second_device`), and its unread
test opens the thread by its id after filtering the list with a search.

* `sign-in-on-a-second-device` — the member uses the account on device A (the
  app under test, a dedicated actor). On A they open Settings, Account and show
  their code; device B is a second launch holding nothing, which takes the code
  in on `identity_import`, checks the handle the code carries and continues
  into the app. The outcome is B signed in as the same account: its Status page
  reads A's actor id. The walk asserted is B's (each driver keeps its own
  record; the page says so). **The one stand-in:** B is given the code the QR
  on A encodes, `fauna://identity?secret=…&handle=…` in the shared grammar
  (`fauna_core::identity_qr::IdentityQr::to_uri`), typed into the paste field
  a scan fills — a terminal cannot read a QR off another terminal. That A
  showed the code is asserted on A's screen.
* `notice-a-new-message` — someone writes to the member (the arrival is the
  world, injected on the mail rail as `test_messaging.py`'s unread test does).
  From the feed the member opens Conversations by its tab, sees the row marked
  unread, opens it by pressing the row and reads the message. The platform
  notification that announces it is outside the app's own screens
  (`message-banners.md` is the decision behind it; its witness is
  `test_conversations_message_banner.py`), so the walk starts at the tab.

tier_3: a real nest and real apps, nothing stubbed. tui is the lead app; the
other apps run it through the background tester.
"""

from __future__ import annotations

import secrets
from contextlib import contextmanager

import pytest

from helpers.budgets import UI_SETTLE_S
from helpers.nav_tab_click import click_nav_tab
from helpers.recovery_restore import (
    assert_restored_the_same_account,
    point_the_restore_at,
    qualified_account,
    sign_in_after_restore,
    wait_for_restore_landing,
)
from helpers.succession_ceremony import (
    SUCCESSION_AND_RELAUNCH_S,
    settled_actor_id,
)
from helpers.use_case_walk import assert_use_case_walked
from helpers.waiting import wait_until

pytestmark = [pytest.mark.tier_3]


@pytest.fixture
def new_device_seat(request, nest_instance):
    """One more device with nothing on it, as `test_identity_succession_cross_device.py`'s
    `succession_fresh_seat` opens it (whose docstring owns the per-app mechanics):
    a second launch with its own fresh state root, a twin page on web, and a tui
    seat beside the emulator on android. DECLARED, so the prebuild hoist builds
    the tui binary outside the test's budget."""
    from conftest import ActionLayer, _second_seat_config, create_driver
    from helpers.app_surface import app_name

    @contextmanager
    def open_seat(app):
        name = app_name(app.driver)
        if name == "web":
            driver = app.driver.open_twin_page()
        elif name == "android":
            driver = create_driver("tui")
            driver.launch(_second_seat_config("tui", nest_instance, request))
        else:
            driver = create_driver(name)
            driver.launch(_second_seat_config(name, nest_instance, request))
        try:
            yield ActionLayer(driver)
        finally:
            try:
                driver.screenshot("teardown-second-device")
            except Exception:  # noqa: BLE001 — teardown must not mask the result
                pass
            driver.teardown()

    yield open_seat


@pytest.mark.use_case("sign-in-on-a-second-device")
@pytest.mark.tui
@pytest.mark.web
@pytest.mark.linux
@pytest.mark.macos
@pytest.mark.ios
@pytest.mark.android
def test_a_member_signs_in_on_a_second_device_with_the_code_from_the_first(
    succeedable_app, nest_instance, new_device_seat
):
    app, user = succeedable_app
    a_actor = wait_until(
        lambda: settled_actor_id(app) or None,
        UI_SETTLE_S,
        diagnose=lambda: f"device A shows no actor id; error={app.error_text()!r}",
    )
    account = qualified_account(app, nest_instance)

    # ── Device A: Settings, Account, show the code ──────────────────────────
    app.settings._navigate_subpage("account")
    app.driver.wait_for("identity-export-show-qr-button", timeout=UI_SETTLE_S)
    app.settings.toggle_identity_qr()
    wait_until(
        app.settings.identity_qr_shown,
        UI_SETTLE_S,
        diagnose=lambda: (
            "pressing show on device A never painted the identity code: "
            f"{app.driver.diagnose('identity-export-qr')}; error={app.error_text()!r}"
        ),
    )
    code = f"fauna://identity?secret={user['signing_key'].encode().hex()}&handle={account}"

    with new_device_seat(app) as seat_b:
        # ── Device B: take the code in, check the handle, continue ──────────
        seat_b.onboarding.navigate_to_status()
        point_the_restore_at(seat_b, nest_instance)
        seat_b.onboarding.import_key(code)
        wait_for_restore_landing(seat_b)
        prefilled = seat_b.driver.get_text("handle-input")
        assert prefilled == account, (
            "the code carries the account, so the new device must not ask for it "
            f"again; handle-input reads {prefilled!r}, wanted {account!r}"
        )
        assert_restored_the_same_account(seat_b)
        sign_in_after_restore(seat_b)

        b_actor = wait_until(
            lambda: settled_actor_id(seat_b) or None,
            SUCCESSION_AND_RELAUNCH_S,
            diagnose=lambda: (
                "the second device never showed an actor id after signing in; "
                f"error={seat_b.error_text()!r}"
            ),
        )
        assert b_actor == a_actor, (
            "the second device must be signed in as the same account as the "
            f"first; B reads {b_actor!r}, A is {a_actor!r}"
        )
        assert_use_case_walked(seat_b.driver, "sign-in-on-a-second-device")


@pytest.mark.use_case("notice-a-new-message")
@pytest.mark.tui
@pytest.mark.web
@pytest.mark.linux
@pytest.mark.windows
@pytest.mark.macos
@pytest.mark.ios
@pytest.mark.android
def test_a_member_notices_a_new_message_and_opens_it(logged_in_app):
    app = logged_in_app
    d = app.driver
    conv = app.conversations
    tag = "notice" + secrets.token_hex(3)
    subject = f"{tag} from a neighbour"
    body = f"{tag}: are you coming tonight?"

    # The world: someone writes to the member.
    conv.inject_and_resolve_thread(
        rail="Smtp", sender=f"n-{tag}@host.test", subject=subject, body=body,
    )

    app.feed.navigate()
    click_nav_tab(d, "conversations-tab", canary="new-conversation-button")

    def the_row() -> int | None:
        """One more than the index of the new conversation's row once it paints
        unread (a wait reads 0 as not yet), else None.

        The row is found by the run's own ``tag``, which both the subject and
        the body carry: the row's ``dm-subject`` is the message snippet on tui
        and linux (the ui.yaml label is a misnomer they resolve that way), the
        subject elsewhere, so matching the subject alone never finds it there."""
        for i in range(d.count("conversation-item")):
            scope = f"conversation-item[{i}]"
            if tag in d.get_text("dm-subject", scope=scope):
                return i + 1 if d.count("dm-unread-indicator", scope=scope) > 0 else None
        return None

    row = wait_until(
        the_row,
        UI_SETTLE_S,
        diagnose=lambda: (
            f"the new conversation {subject!r} never showed in the list marked "
            f"unread: {d.diagnose('conversation-item')} "
            f"{d.diagnose('dm-unread-indicator')}; error={app.error_text()!r}"
        ),
    )
    d.click("conversation-item", index=row - 1)

    wait_until(
        lambda: any(
            body in d.get_text("dm-message-text", index=i)
            for i in range(d.count("dm-message-text"))
        ),
        UI_SETTLE_S,
        diagnose=lambda: (
            f"opening the conversation never showed the message {body!r}: "
            f"{d.diagnose('dm-message-text')}; error={app.error_text()!r}"
        ),
    )
    assert_use_case_walked(d, "notice-a-new-message")
