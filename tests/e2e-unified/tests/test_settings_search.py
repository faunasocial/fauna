"""tier_3 e2e: Settings search — type a word, get the setting, and go to it.

Goal doc: ``docs/goal/ui/README.md`` § Placement, cost and explanation, rule 9
(Settings search is the home of the long tail: it finds every settings-tier
element by label and by the words of its explanation); its place on the page,
``docs/goal/ui/settings.md`` § Layout & flow item 0. Ids ``settings-search-*``
declared 2026-11-21 under rule A's additive carve-out. The index and the match
are shared Rust (``libs/fauna-client-settings-search``); this journey witnesses
the app's half: the field, the result rows, and that opening one lands on the
setting itself.

Every gesture goes through the app (convention 8). Latency-independent
(convention 14): each step waits on state, never a clock.

tui is the lead app. The target is a setting every app paints on a sub-page
every rail shows — Personalization's share-signals toggle — so the journey is
one for all apps, with no per-app target. The focus read is the driver's
``focused_element()`` (tui, macos, ios, android: the additive ``focused_element``
state field — on the Apple apps and android ``SettingsSearchFocus``'s, published
by the settings that carry ``settingsSearchTarget``; linux: the GTK focus widget's
test id; web: ``document.activeElement``'s test id); each app joins this file with its own
trickle-down, adding its mark and, where the default read does not fit, its
driver's override.
"""

from __future__ import annotations

import pytest

from helpers.waiting import wait_until

pytestmark = [
    pytest.mark.tier_3,
    pytest.mark.tui,
    pytest.mark.web,
    pytest.mark.macos,
    pytest.mark.ios,
    pytest.mark.android,
    pytest.mark.linux,
]

_SETTINGS = {"nav": {"stack": [{"view": "settings"}]}}
INPUT = "settings-search-input"
RESULT = "settings-search-result"
EMPTY = "settings-search-empty"
TARGET = "personalization-share-signals-toggle"


def _open_landing(d):
    d.set_state(_SETTINGS)
    d.wait_for(INPUT, timeout=10)


def test_typing_a_settings_name_and_opening_the_result_lands_on_it(logged_in_app):
    d = logged_in_app.driver
    _open_landing(d)
    # The label is "Share anonymous engagement signals".
    d.type_text(INPUT, "engagement signals")
    d.wait_for(RESULT, timeout=10)
    target = d.get_attr(RESULT, "target")
    assert target == TARGET, (
        "the best match for the setting's own label words is that setting: "
        f"{d.diagnose(RESULT, attrs=('nav', 'target'))}"
    )
    d.click(RESULT)
    d.wait_for(target, timeout=10)
    wait_until(
        lambda: d.focused_element() == target,
        10,
        diagnose=lambda: (
            "opening the result should put the focus on the setting; "
            f"focused: {d.focused_element()!r}"
        ),
    )
    assert d.is_absent(INPUT), "the result opened the sub-page, leaving the landing"


def test_a_word_of_the_explanation_finds_the_setting(logged_in_app):
    d = logged_in_app.driver
    _open_landing(d)
    # "anonymized" is not in the label ("Share anonymous engagement signals")
    # but is in its explanation.
    d.type_text(INPUT, "anonymized")
    wait_until(
        lambda: any(
            d.get_attr(RESULT, "target", index=i) == TARGET
            for i in range(d.count(RESULT))
        ),
        10,
        diagnose=lambda: f"a word of the explanation should find the setting; results: {d.get_texts(RESULT)!r}",
    )


def test_a_query_matching_nothing_says_so(logged_in_app):
    d = logged_in_app.driver
    _open_landing(d)
    d.type_text(INPUT, "zzqqxxnothing")
    d.wait_for(EMPTY, timeout=10)
    assert d.count(RESULT) == 0
