"""The parent's required use cases, walked by gestures alone —
`create-a-supervised-account-for-my-child`, `decide-who-can-reach-my-child`
and `see-and-change-my-childs-limits` (the fourth,
`sign-my-child-in-on-the-kids-app`, is walked on the kids build, in
`test_kids_app.py`)
(`docs/goal/behavior/main-use-cases.md` § The journeys; the steps are on their
pages, `docs/use-cases/<id>.md`; the behaviour is
`docs/goal/behavior/family-safety.md`).

The family gesture tests of `test_family.py` reach the Family and admin pages
by the state-protocol navigation, so none walks a use case's own navigation
acts; these journeys reach each page by its tab (and the admin page by its rail
row), act with the page's own controls, and read the outcome where a person
would see it, or over the wire as an observation (convention 5). Then
`assert_use_case_walked` checks the gesture record against the page's moments
(convention 8: the mutation under test is a UI gesture; an API call only
arranges the world).

* `create-a-supervised-account-for-my-child` — the parent, as the nest's admin,
  mints an invite code naming the parent's own account as guardian and the
  child's age band. The account comes into being when the child redeems the
  code; the outcome here is the code row echoing the band and the nest holding
  the band on the code.
* `decide-who-can-reach-my-child` — the world holds a guardian, a ward and a
  friend of the ward. The guardian picks the ward and approves the friend ahead
  of any request; the outcome is the ward's edge toward the friend, accepted.
* `see-and-change-my-childs-limits` — the guardian picks the ward and sets a
  daily screen-time budget; the outcome is the budget the editor refills from
  the nest.

tier_3: a real nest and a real app, nothing stubbed. tui is the lead app; the
other apps run it through the background tester.
"""

from __future__ import annotations

import secrets

import pytest

from helpers import budgets
from helpers.admin_wire import admit_adult, invite_code_age_band
from helpers.family_wire import admit_ward
from helpers.nav_tab_click import click_nav_tab
from helpers.use_case_walk import assert_use_case_walked
from helpers.waiting import wait_until
from tests.test_family import _contact_status

pytestmark = [pytest.mark.tier_3]

_ALL_APPS = (
    pytest.mark.tui,
    pytest.mark.web,
    pytest.mark.linux,
    pytest.mark.windows,
    pytest.mark.macos,
    pytest.mark.ios,
    pytest.mark.android,
)


def _on_all_apps(fn):
    for mark in _ALL_APPS:
        fn = mark(fn)
    return fn


def _fresh(stem: str) -> str:
    # The session nest is shared by every app parametrization and refuses a
    # handle already taken, so every handle is fresh per run.
    return f"{stem}{secrets.token_hex(3)}"


def _guardian_picks_the_ward(app, request, nest_instance, guardian_identity, ward_handle):
    """Sign in as the guardian (arranging the world), then walk the first two
    acts: the Family tab, and the ward's row, which loads its policy into the
    editor."""
    from conftest import _login_app_as

    app.driver.reset()
    _login_app_as(app, request, nest_instance, guardian_identity)
    click_nav_tab(app.driver, "family-tab", canary="family-heading")
    wait_until(
        lambda: ward_handle in app.family.ward_handles(),
        budgets.RPC_ROUNDTRIP_S + budgets.UI_SETTLE_S,
        diagnose=lambda: (
            f"ward {ward_handle!r} is not in the guardian's list "
            f"{app.family.ward_handles()!r}; error={app.error_text()!r}"
        ),
    )
    app.family.select_ward(app.family.ward_handles().index(ward_handle))
    assert app.family.policy_editor_visible(), (
        f"the policy editor did not load for {ward_handle!r}; error={app.error_text()!r}"
    )


@pytest.mark.use_case("create-a-supervised-account-for-my-child")
@_on_all_apps
def test_a_parent_mints_a_supervised_code_for_their_child(admin_main_app, nest_instance):
    app = admin_main_app
    parent_handle = _fresh("parent")
    admit_adult(nest_instance, parent_handle)

    app.admin.open_page_by_click("admin-users", "admin-users-invite-section")
    app.driver.click("create-invite-code-btn")
    app.driver.wait_for("admin-users-invite-guardian-select", timeout=budgets.UI_SETTLE_S)
    before = set(app.admin._invite_code_values())
    app.driver.select("admin-users-invite-guardian-select", parent_handle)
    app.driver.select("admin-users-invite-age-band-select", "u13")
    app.driver.click("create-invite-confirm-btn")

    # The outcome where the parent sees it: a new code row, echoing the band.
    fresh = wait_until(
        lambda: [c for c in app.admin._invite_code_values() if c not in before] or None,
        budgets.RPC_ROUNDTRIP_S,
        diagnose=lambda: f"no new invite code was listed; error={app.error_text()!r}",
    )
    code = fresh[0]
    row = app.admin.invite_code_item_text(code)
    assert "Under 13" in row, f"the code row should echo the child's band: {row!r}"
    assert invite_code_age_band(nest_instance, code) == "u13", (
        "the nest must hold the picked band on the minted code"
    )
    assert_use_case_walked(app.driver, "create-a-supervised-account-for-my-child")


@pytest.mark.use_case("decide-who-can-reach-my-child")
@_on_all_apps
def test_a_parent_approves_who_may_reach_their_child(admin_app, request, nest_instance):
    app = admin_app
    url = nest_instance["url"]
    guardian_identity = admit_adult(nest_instance, _fresh("guardian"))
    ward_handle = _fresh("ward")
    ward_identity = admit_ward(nest_instance, guardian_identity, ward_handle)
    friend = admit_adult(nest_instance, _fresh("friend"))

    _guardian_picks_the_ward(app, request, nest_instance, guardian_identity, ward_handle)
    app.family.add_contact(friend["actor_id_hex"])
    assert not app.has_error(), f"approving the friend raised: {app.error_text()!r}"

    # The outcome: the friend is the child's contact, with no request sent.
    wait_until(
        lambda: _contact_status(url, ward_identity, friend["actor_id_hex"])
        in ("accepted", "confirmed"),
        budgets.RPC_ROUNDTRIP_S + budgets.UI_SETTLE_S,
        diagnose=lambda: (
            "the parent's approval must make the friend the child's contact; status="
            f"{_contact_status(url, ward_identity, friend['actor_id_hex'])!r} "
            f"error={app.error_text()!r}"
        ),
    )
    assert_use_case_walked(app.driver, "decide-who-can-reach-my-child")


@pytest.mark.use_case("see-and-change-my-childs-limits")
@_on_all_apps
def test_a_parent_sets_their_childs_daily_screen_time(admin_app, request, nest_instance):
    app = admin_app
    guardian_identity = admit_adult(nest_instance, _fresh("guardian"))
    ward_handle = _fresh("ward")
    admit_ward(nest_instance, guardian_identity, ward_handle)
    minutes = "90"

    _guardian_picks_the_ward(app, request, nest_instance, guardian_identity, ward_handle)
    app.family.set_screen_daily_minutes(minutes)
    app.family.save_policy()
    assert not app.has_error(), f"saving the limit raised: {app.error_text()!r}"

    # The outcome: the editor, refilled from the nest, reads the new budget.
    def _stored() -> bool:
        app.family.reload()
        app.family.select_ward_by_handle(ward_handle)
        return app.family.screen_daily_minutes() == minutes

    wait_until(
        _stored,
        budgets.RPC_ROUNDTRIP_S + budgets.UI_SETTLE_S,
        diagnose=lambda: (
            f"the daily budget did not persist: the editor reads "
            f"{app.family.screen_daily_minutes()!r}, expected {minutes!r}; "
            f"error={app.error_text()!r}"
        ),
    )
    assert_use_case_walked(app.driver, "see-and-change-my-childs-limits")
