"""The `calendar-and-contacts-in-phone-apps` main use case, walked by gestures
alone (`docs/goal/behavior/main-use-cases.md` § The journeys; the steps are on
their page, `docs/use-cases/calendar-and-contacts-in-phone-apps.md`).

A person takes the password the app makes for their other apps, reads off the
calendar server, its port and the username, and their phone's own calendar and
contacts apps then reach their account. The journey starts where a signed-in
user is, on the feed, and goes:

1. Settings → Mail by its tab and rail row (`settings-nav-row[mail-settings]`).
2. The enable toggle, the add-credential form with the password the app
   generates (the `use-my-usual-mail-app` path: the person keeps the generated
   password and reads it off the screen), and its submit.
3. The page's setup lines for a calendar app: `mail-settings-mua-caldav-host`,
   `-caldav-port` and `-username-format`, each read with its text.

The outcome where a person would see it is their phone's calendar and contacts
apps, which a test cannot open; the stock clients stand in for them
(`helpers/caldav_client.sign_in_round_trip`, `helpers/carddav_client.
CardDAVClient`): each signs in with the password read off the screen, writes an
event or a card and reads it back, which proves the credential unwrapped at the
MDA (`caldav-server.md` § Authentication, `carddav-server.md`). CardDAV is served
on the same listener as CalDAV whenever mail is on, so one host, port and
password serve both.

tier_3: a dedicated nest with a real MTA and MDA (`dedicated_mail_nest`: mail +
CalDAV), a real app and real DAV clients. tui is the lead app; the other apps
render the same mail-settings page and join through the background tester.
"""

from __future__ import annotations

import uuid

import pytest

from helpers.caldav_client import sign_in_round_trip
from helpers.carddav_client import CardDAVClient, build_vcard
from helpers.mail_dedicated_nest import (
    alias_admin_to_address as _alias_admin_to_address,
    dedicated_node_url as _dedicated_node_url,
    login_as_nest_admin as _login_as_nest_admin,
)
from helpers.use_case_walk import assert_use_case_walked
from helpers.waiting import wait_until

pytestmark = [pytest.mark.tier_3, pytest.mark.tui]

#: What the page shows a person setting up their phone's calendar and contacts
#: accounts (ui.yaml `mail-settings-mua-instructions`).
_DAV_SETTINGS_SHOWN = (
    "mail-settings-mua-caldav-host",
    "mail-settings-mua-caldav-port",
    "mail-settings-mua-username-format",
)


@pytest.mark.use_case("calendar-and-contacts-in-phone-apps")
def test_a_persons_phone_apps_reach_their_calendar_and_contacts(
    app, dedicated_mail_nest, request
):
    handle = dedicated_mail_nest
    nest = handle.nest
    _login_as_nest_admin(app, nest, _dedicated_node_url(app, handle, request))
    addr = _alias_admin_to_address(nest, handle.domain)

    # ── 1. Settings → Mail, from the feed, by its clicks. ──
    app.feed.navigate()
    app.settings.open_rail_row_by_click(
        "settings-nav-row[mail-settings]", "mail-settings-enabled-toggle"
    )

    # ── 2. The password the app makes for my other apps. ──
    password = app.mail_settings.provision_default_credential_autogen()
    assert password, (
        "the add-credential form showed no generated password to copy into the "
        f"phone's accounts; error: {app.mail_settings.page_error_text(timeout=2.0)!r}"
    )
    assert app.mail_settings.wait_for_credential_count_at_least(
        1, timeout=app.mail_settings.ENABLE_SETTLE_S
    ), (
        "the generated password minted no credential; "
        f"error: {app.mail_settings.page_error_text(timeout=2.0)!r}"
    )

    # ── 3. The server, port and username the phone asks for. ──
    for element in _DAV_SETTINGS_SHOWN:
        wait_until(
            lambda element=element: (
                app.driver.get_text(element).strip()
                if app.driver.is_visible(element) else None
            ) or None,
            app.mail_settings.ENABLE_SETTLE_S,
            diagnose=lambda element=element: (
                f"with mail on, the page shows no {element} for a calendar app: "
                f"{app.driver.diagnose(element)}; "
                f"error={app.mail_settings.page_error_text(timeout=2.0)!r}"
            ),
        )

    # The enable opened the deployment gates; with no s6 in the binaries venue
    # the test plays supervisor so the DAV listener binds (mail-bridge-
    # lifecycle.md § Default-off) — the enable's own deployment consequence.
    handle.rebind_after_enable()

    # ── The outcome: the phone's calendar and contacts apps sign in. ──
    base = f"https://127.0.0.1:{handle.caldav_port}"
    sign_in_round_trip(base, addr, password)

    contacts = CardDAVClient(base, addr, password, verify=False)
    contacts.wait_until_serving()
    book = contacts.contacts_addressbook()
    uid = f"urn:uuid:{uuid.uuid4()}"
    contacts.put_card(book, uid, build_vcard(uid, "A Friend From The Phone"))
    wait_until(
        lambda: uid in contacts.uids(book),
        30.0,
        diagnose=lambda: (
            f"the contact the phone's contacts app wrote as {addr} did not read "
            f"back from {book}: {contacts.uids(book)!r}"
        ),
    )
    assert_use_case_walked(app.driver, "calendar-and-contacts-in-phone-apps")
