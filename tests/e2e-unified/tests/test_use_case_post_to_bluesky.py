"""The use case *post once and have it appear on Bluesky*, walked by gestures on
the lead app: Settings → AT Protocol → the linked account's cross-posting
setting set to automatic → back to the feed → a post written in the composer
and published → the linked account's repo receives it as an
``app.bsky.feed.post`` carrying the same words.

Owner: `docs/use-cases/post-once-and-reach-bluesky.md` (its moments) and
`docs/goal/behavior/main-use-cases.md` § The journeys; the mechanism
`docs/goal/behavior/bridges.md` § Cross-posting (Fauna → Bluesky): the
``write_through`` setting on the Bluesky bridge's card (``1`` cross-posts every
post) and the write-through's create leg.

`test_bluesky_linked_account.py` witnesses every write-through mode at the far
end but drives no app (its posts and the mode go over the user's own WS-RPC
calls), so this is the journey: the setting and the post are the person's
gestures.

**What is arranged (convention 8, carve-out (b)).** The AT Protocol level is
set to Linked and the link to the Bluesky account goes through the nest's real
OAuth callback, as
`test_bluesky_feed_ingest.py`'s precondition does — signing in is its own use
case (`sign-in-to-bluesky`), which this one requires. The far network is
:class:`helpers.atproto_fakes.FakeAtprotoFarEnd`, which records every
``createRecord`` body.

tier_3: a locally-built ``bluesky`` nest and the real app; the atproto network
is a fake. Walked on tui, macos and ios: the cross-posting control is each app's
generic bridge ``select`` setting, painting option labels and committing the
chosen option's own (integer) value.
"""

from __future__ import annotations

import pytest

from clients.ws_rpc_admin_client import WsRpcAdminClient
from helpers.use_case_walk import assert_use_case_walked
from helpers.waiting import wait_until
from tests.test_bluesky_feed_ingest import (  # noqa: F401 — fixtures
    _link_through_callback,
    atproto_far_end,
    bluesky_feed_nest,
    bluesky_feed_spa_url,
)

pytestmark = [pytest.mark.tier_3]

#: The fire-and-forget write-through leg: the post lands nest-side, then one
#: ``createRecord`` round trip to the far end.
REACH_S = 30.0

#: The setting's label for ``write_through`` 1 (`bluesky/bridge_provider.rs`).
AUTO_LABEL = "Auto"

SETTING = "bridge-setting[write_through]"


def _arrange_signed_in_to_bluesky(nest, far) -> None:
    """The ``sign-in-to-bluesky`` precondition as that use case leaves it: the
    AT Protocol page at the Linked level (the effect-free Off→Linked move,
    `docs/goal/ui/atproto.md` § the transition matrix) and the account linked
    through the nest's real OAuth callback. At Off the page shows no linked
    account card, so the cross-posting setting would not be reachable."""
    user = nest["user"]
    with WsRpcAdminClient(
        nest["url"],
        actor_id=bytes.fromhex(user["actor_id_hex"]),
        signing_key=bytes(user["signing_key"]),
    ) as client:
        client.call(
            "fauna.bridges.atproto.set_integration_level",
            {"target_level": "linked", "did_method": "",
             "user_rotation_pub_did_key": "", "history_backfill": False},
        )
    _link_through_callback(nest, far)


def _back_to_the_feed(d, timeout: float = 30.0) -> None:
    """Leave the Settings shell by its own way out until the feed tab shows,
    then press it — the way a person returns from a Settings sub-page."""
    def feed_tab_shown():
        if d.is_visible("feed-tab"):
            return True
        if d.is_visible("settings-nav-back"):
            d.click("settings-nav-back")
        return None

    wait_until(feed_tab_shown, timeout,
               diagnose=lambda: f"{d.diagnose('feed-tab')}; {d.diagnose('settings-nav-back')}")
    d.click("feed-tab")


@pytest.mark.use_case("post-once-and-reach-bluesky")
@pytest.mark.tui
@pytest.mark.macos
@pytest.mark.ios
@pytest.mark.feature("atproto")
def test_a_person_posts_once_and_the_post_reaches_bluesky(
    request, app, bluesky_feed_nest, atproto_far_end,
):
    from conftest import _login_app_as

    nest, far = bluesky_feed_nest, atproto_far_end
    _arrange_signed_in_to_bluesky(nest, far)
    _login_app_as(
        app, request, nest, nest["user"],
        spa_url_fixture="bluesky_feed_spa_url", verify_live_actor=True,
    )
    d = app.driver
    bs = app.atproto_settings

    app.settings.open_rail_row_by_click("settings-nav-row[atproto]", "atproto-depth-selector")
    wait_until(
        lambda: d.is_visible(SETTING) or None, 30.0,
        diagnose=lambda: (
            "the linked account's card never showed its cross-posting setting; "
            f"level={bs.depth_level()!r} error={bs.page_error_text()!r}; "
            f"{d.diagnose(SETTING)}"
        ),
    )
    d.select(SETTING, AUTO_LABEL)
    wait_until(
        lambda: AUTO_LABEL in (d.get_text(SETTING) or "") or None, 30.0,
        diagnose=lambda: (
            f"the cross-posting setting never read {AUTO_LABEL!r} after the choice: "
            f"{d.get_text(SETTING)!r}; error={bs.page_error_text()!r}"
        ),
    )

    _back_to_the_feed(d)
    text = "new photos from the weekend are up"
    app.feed.create_post(text=text)

    def published():
        return [
            r for r in far.created_snapshot()
            if r.get("collection") == "app.bsky.feed.post"
            and (r.get("record") or {}).get("text") == text
        ] or None

    records = wait_until(
        published, REACH_S,
        diagnose=lambda: (
            f"the post never reached the linked Bluesky account; createRecord bodies: "
            f"{far.created_snapshot()!r}; app error={app.error_text()!r}"
        ),
    )
    assert len(records) == 1, f"one post, one Bluesky record: {records!r}"
    assert records[0].get("repo") == far.did, (
        f"the record is written to the linked account's repo {far.did!r}: {records[0]!r}"
    )
    assert_use_case_walked(d, "post-once-and-reach-bluesky")
