"""The use case *sign in to my Bluesky account from Fauna*, walked by gestures
on the lead app: Settings → AT Protocol → Linked account → the handle → Link →
the provider's sign-in page opens in the browser → once the person has signed
in there, the page shows the account as linked.

Owner: `docs/use-cases/sign-in-to-bluesky.md` (its moments) and
`docs/goal/behavior/main-use-cases.md` § The journeys; the link's mechanics
`docs/goal/behavior/bridges.md` and `docs/goal/ui/atproto.md` § Layout & flow
(the Linked panel reuses the shared bridge link form).

**What is arranged, and why it is not a shortcut (convention 8, carve-out
(b)).** The provider's sign-in page is the browser's, which no app owns: the
app hands the authorize URL to its OS opener (witnessed through the session's
opener record, fixture ``opened_urls``), and the test plays what the
provider's page does once the person signs in there — the redirect to the
nest's real callback route with the ``state`` the nest sent at PAR — as
`test_bluesky_feed_ingest.py`'s precondition does. Everything the person does
in the app is a gesture. The far network is
:class:`helpers.atproto_fakes.FakeAtprotoFarEnd`.

tier_3: a locally-built ``bluesky`` nest and the real app; the atproto network
is a fake.
"""

from __future__ import annotations

import pytest
import requests

from helpers.use_case_walk import assert_use_case_walked
from helpers.waiting import wait_until
from tests.test_bluesky_feed_ingest import (  # noqa: F401 — fixtures
    atproto_far_end,
    bluesky_feed_nest,
    bluesky_feed_spa_url,
)

pytestmark = [pytest.mark.tier_3]

#: The app's own re-read of the bridge after the provider's redirect lands
#: (the nest's `fauna.bridges.push.link_changed` stales the bridge list and
#: the app re-reads it — no polling) plus a paint.
LINKED_PAINT_S = 30.0

#: From the Link press to the authorize URL reaching the OS opener: one
#: `fauna.bridges.link` round trip, which runs PAR against the far end.
OPENER_S = 30.0


@pytest.mark.use_case("sign-in-to-bluesky")
@pytest.mark.tui
@pytest.mark.macos
@pytest.mark.ios
def test_a_person_signs_in_to_their_bluesky_account_from_the_app(
    request, app, bluesky_feed_nest, atproto_far_end, opened_urls,
):
    from conftest import _login_app_as

    nest, far = bluesky_feed_nest, atproto_far_end
    _login_app_as(
        app, request, nest, nest["user"],
        spa_url_fixture="bluesky_feed_spa_url", verify_live_actor=True,
    )
    d = app.driver
    bs = app.atproto_settings

    app.settings.open_rail_row_by_click("settings-nav-row[atproto]", "atproto-depth-selector")
    bs.select_depth("linked")
    assert bs.wait_for_linked_panel(True), (
        "choosing Linked account must reveal the link form; "
        f"level={bs.depth_level()!r} error={bs.page_error_text()!r} "
        f"diagnose: {d.diagnose('bridge-link-field-handle')}"
    )

    opened_before = len(opened_urls())
    pars_before = len(far.par_states)
    d.clear_and_type("bridge-link-field-handle", far.handle)
    d.click("bridge-action-button")

    authorize = f"{far.issuer}/oauth/authorize"
    urls = wait_until(
        lambda: [u for u in opened_urls()[opened_before:] if u.startswith(authorize)],
        OPENER_S,
        diagnose=lambda: (
            f"Link never handed the provider's sign-in page to the opener; "
            f"opened since the press: {opened_urls()[opened_before:]!r}; "
            f"PAR requests at the far end: {len(far.par_states) - pars_before}; "
            f"error={bs.page_error_text()!r}"
        ),
    )
    assert len(far.par_states) > pars_before, far.requests

    # The person signs in on the provider's page; it redirects to the nest.
    resp = requests.get(
        f"{nest['url']}/api/v1/bluesky/auth/callback",
        params={"code": "fake-code", "state": far.par_states[-1], "iss": far.issuer},
        allow_redirects=False, verify=False, timeout=30,
    )
    assert "result=linked" in resp.headers.get("location", ""), (
        f"the callback must complete the link; status {resp.status_code}, "
        f"Location {resp.headers.get('location')!r}; opened {urls!r}"
    )

    identity = wait_until(
        lambda: d.is_visible("bridge-identity") and d.get_text("bridge-identity"),
        LINKED_PAINT_S,
        diagnose=lambda: (
            "the page never showed the account as linked after the sign-in "
            f"completed: {d.diagnose('bridge-identity')}; "
            f"error={bs.page_error_text()!r}"
        ),
    )
    assert far.handle in identity, (
        f"the linked card names the account signed in to ({far.handle!r}); got {identity!r}"
    )
    assert_use_case_walked(d, "sign-in-to-bluesky")
