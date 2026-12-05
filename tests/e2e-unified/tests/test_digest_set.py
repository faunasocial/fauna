"""The digest set's selection (release-table.md § Release-candidate run, part (b)).

`--digest-set` keeps only the tests marked `release_digest` or `release_gate`, and is
refused without `--release-candidate`: the set's records mean the byte-identical artifact
only under the candidate's re-verified preconditions. The marker is registered, and the
set holds one journey per nest surface the goal doc names.
"""
from __future__ import annotations

import ast
from pathlib import Path

import pytest

import conftest  # noqa: E402

pytestmark = pytest.mark.tier_1

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


class _Mark:
    def __init__(self, name):
        self.name = name


class _Item:
    def __init__(self, name, *marks):
        self.nodeid, self._marks = name, [_Mark(m) for m in marks]

    def iter_markers(self):
        return iter(self._marks)


class _Hook:
    def __init__(self):
        self.deselected = []

    def pytest_deselected(self, items):
        self.deselected.extend(items)


class _Config:
    def __init__(self, **options):
        self.options, self.hook = options, _Hook()

    def getoption(self, name, default=None):
        return self.options.get(name, default)


def test_the_digest_set_keeps_only_its_marked_tests_and_every_release_gate_test():
    items = [_Item("a", "release_digest", "tier_3"), _Item("b", "tier_3"),
             _Item("c", "release_gate", "tier_3"), _Item("d", "tier_1")]
    config = _Config(digest_set=True, release_candidate=True)
    conftest._select_digest_set(config, items)
    assert [i.nodeid for i in items] == ["a", "c"]
    assert [i.nodeid for i in config.hook.deselected] == ["b", "d"]


def test_without_the_option_nothing_is_deselected():
    items = [_Item("a", "release_digest"), _Item("b")]
    config = _Config(digest_set=False, release_candidate=True)
    conftest._select_digest_set(config, items)
    assert [i.nodeid for i in items] == ["a", "b"] and not config.hook.deselected


def test_the_digest_set_is_refused_without_the_release_candidate_flag():
    with pytest.raises(pytest.UsageError, match="needs --release-candidate"):
        conftest._select_digest_set(_Config(digest_set=True, release_candidate=False),
                                    [_Item("a", "release_digest")])


def test_the_marker_is_registered():
    text = (ROOT / "tests" / "e2e-unified" / "pytest.ini").read_text(encoding="utf-8")
    assert "\n    release_digest: " in text


#: One journey per nest surface release-table.md § Release-candidate run, part (b) names.
SURFACES = {
    "a first sign-in on a fresh nest": ("test_onboarding.py", "test_login_and_see_feed"),
    "a post written and read back": ("test_feed.py", "test_create_post"),
    "a mail sent and received": ("test_mail_client_full_roundtrip.py",
                                 "test_full_client_ui_mail_roundtrip"),
    "a file synced": ("test_filesync_seats.py", "test_seats_converge"),
    "two nests federated": (
        "test_federated_follow_cross_nest.py",
        "test_a_reader_follows_an_author_on_another_nest_and_their_posts_reach_the_readers_feed"),
}


def _marked(path: Path) -> set:
    tree = ast.parse(path.read_text(encoding="utf-8"))
    out = set()
    for node in tree.body:
        if isinstance(node, ast.FunctionDef):
            for dec in node.decorator_list:
                target = dec.func if isinstance(dec, ast.Call) else dec
                if isinstance(target, ast.Attribute) and target.attr == "release_digest":
                    out.add(node.name)
    return out


@pytest.mark.parametrize("surface", sorted(SURFACES))
def test_the_set_holds_a_journey_through_each_surface(surface):
    module, test = SURFACES[surface]
    assert test in _marked(HERE / module), f"{surface}: {module}::{test} is not marked"
