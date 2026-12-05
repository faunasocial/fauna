"""The store legs' shared grammar refuses what its owner doc says a leg refuses.

`installers/store-review.md` § The store legs: a leg's per-release text comes
from `installer/store-texts/<store>/<name>.txt` at the tag, and a text that is
missing or approved for another version is red before any store call; how far
a leg goes is `installer/store-legs.toml`; what a leg reports is the run
artifact `store-legs.json`, read by the attempt as data and written to the
record only through `just store-review`. The grammar lives once, in
`scripts/_store_legs.py`, for all three legs.

Static-only (tier_1): temporary files and the tracked settings file.
"""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

import pytest

pytestmark = pytest.mark.tier_1

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "scripts"))

import _store_legs as sl  # noqa: E402


def _text(root: Path, store: str, name: str, content: str) -> None:
    path = root / store / f"{name}.txt"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def test_a_text_approved_for_the_version_is_sent_verbatim(tmp_path):
    _text(tmp_path, "app-store", "what-to-test", "Version: 0.1.6\n\nTry the feed.\nThen post.\n")
    assert sl.read_text("app-store", "what-to-test", "0.1.6", root=tmp_path) == "Try the feed.\nThen post."


def test_a_version_neutral_text_serves_every_version(tmp_path):
    _text(tmp_path, "play", "whats-new", "Version: any\n\nBug fixes.\n")
    assert sl.read_text("play", "whats-new", "0.2.0", root=tmp_path) == "Bug fixes."


@pytest.mark.parametrize(
    ("content", "why"),
    [
        ("Version: 0.1.5\n\nOld text.\n", "approved for 0.1.5, not 0.1.6"),
        ("Try the feed.\n", "first line must be"),
        ("Version: 0.1.6\nTry the feed.\n", "blank line must follow"),
        ("Version: 0.1.6\n\n   \n", "the text is empty"),
    ],
)
def test_a_text_the_grammar_refuses_is_red_before_any_store_call(tmp_path, content, why):
    _text(tmp_path, "app-store", "what-to-test", content)
    with pytest.raises(sl.LegError, match=why):
        sl.read_text("app-store", "what-to-test", "0.1.6", root=tmp_path)


def test_a_missing_text_is_refused(tmp_path):
    with pytest.raises(sl.LegError, match="missing"):
        sl.read_text("app-store", "what-to-test", "0.1.6", root=tmp_path)


def test_an_unknown_store_or_text_name_is_refused(tmp_path):
    with pytest.raises(sl.LegError, match="store"):
        sl.read_text("testflight", "what-to-test", "0.1.6", root=tmp_path)
    with pytest.raises(sl.LegError, match="text"):
        sl.read_text("app-store", "release-notes", "0.1.6", root=tmp_path)


@pytest.mark.parametrize("name", ["listing-description", "listing-short-description"])
def test_the_listing_texts_are_names_the_grammar_reads(tmp_path, name):
    # § The store legs, *A store's first public release*: the Microsoft Store leg sends the
    # approved description and short description from the tree at every submission.
    _text(tmp_path, "microsoft-store", name, "Version: any\n\nFeed, messages and files.\n")
    assert sl.read_text("microsoft-store", name, "0.1.8", root=tmp_path) == "Feed, messages and files."


@pytest.mark.parametrize("name", ["listing-description", "listing-short-description"])
def test_the_tracked_listing_texts_parse_for_every_version(name):
    # Version-neutral: the listing names no version, so every submission sends it.
    assert sl.read_text("microsoft-store", name, "0.1.8").strip()


def test_the_microsoft_store_leg_refuses_without_the_listing_texts():
    # The leg sends the listing's description and short description at every submission
    # (store-review.md § The store legs, A store's first public release), on every track.
    for how_far in sl.FURTHEST:
        assert sl.required_texts("microsoft-store", how_far) == (
            "whats-new", "listing-description", "listing-short-description")


# § The store legs, *The App Store's public arm*: the listing's fields and the review
# notes are texts of the tree like the per-release ones, one file per field.
APP_STORE_LISTING = ("listing-name", "listing-subtitle", "listing-promotional-text", "listing-description",
                     "listing-keywords", "listing-support-url", "listing-marketing-url", "listing-privacy-url",
                     "review-notes")


def test_the_app_store_public_arm_refuses_without_its_listing_and_review_notes():
    assert set(APP_STORE_LISTING) <= set(sl.TEXT_NAMES)
    assert sl.required_texts("app-store", "testing") == ("what-to-test",)
    assert sl.required_texts("app-store", "public") == ("what-to-test", "whats-new", *APP_STORE_LISTING)


# § The store legs, *Google Play's public arm*: the listing's title, short and full
# description ride the production edit, read from the tree like the per-release texts.
PLAY_LISTING = ("listing-title", "listing-short-description", "listing-full-description")


def test_the_play_public_arm_refuses_without_its_listing():
    assert sl.PLAY_LISTING_TEXTS == PLAY_LISTING
    assert set(PLAY_LISTING) <= set(sl.TEXT_NAMES)
    assert sl.required_texts("play", "testing") == ("whats-new",)
    assert sl.required_texts("play", "public") == ("whats-new", *PLAY_LISTING)


def test_the_texts_command_writes_every_text_a_leg_needs_or_none(tmp_path):
    root = tmp_path / "texts"
    for name in sl.required_texts("app-store", "public"):
        _text(root, "app-store", name, f"Version: any\n\n{name} body\n")
    out = tmp_path / "out"
    written = sl.write_texts("app-store", "public", "0.1.6", out, root=root)
    assert sorted(p.name for p in out.iterdir()) == sorted(f"{n}.txt" for n in written)
    assert (out / "listing-keywords.txt").read_text() == "listing-keywords body\n"
    (root / "app-store" / "review-notes.txt").unlink()
    with pytest.raises(sl.LegError, match="review-notes"):
        sl.write_texts("app-store", "public", "0.1.6", tmp_path / "out2", root=root)
    assert not (tmp_path / "out2").exists(), "a refusal writes no text at all"


def test_every_store_goes_to_testing_in_the_tracked_settings():
    # Every 0.1.x release is `testing`; `public` is the owner's word per store.
    for store in sl.sr.STORES:
        assert sl.furthest(store) == "testing"


def test_a_furthest_outside_the_two_values_is_refused(tmp_path):
    path = tmp_path / "store-legs.toml"
    path.write_text('[app-store]\nfurthest = "production"\n', encoding="utf-8")
    with pytest.raises(sl.LegError, match="furthest"):
        sl.furthest("app-store", path)
    assert sl.furthest("play", path) == "testing"



def test_a_public_carries_the_word_date_its_writer_recorded(tmp_path):
    # installers/store-review.md § The store legs, *A store's first public release*:
    # `public` is the one writer's, and it writes the owner's answer date beside it.
    path = tmp_path / "store-legs.toml"
    path.write_text('[play]\nfurthest = "public"\nword = "2026-12-01"\n', encoding="utf-8")
    assert sl.furthest("play", path) == "public"


@pytest.mark.parametrize(
    "table, why",
    [
        ('furthest = "public"\n', "no word"),
        ('furthest = "public"\nword = "soon"\n', "not a YYYY-MM-DD date"),
        ('furthest = "public"\nword = 2026-12-01\n', "not a YYYY-MM-DD date"),
        ('furthest = "testing"\nword = "2026-12-01"\n', "testing carries no word"),
        ('word = "2026-12-01"\n', "testing carries no word"),
    ],
)
def test_a_public_without_its_word_or_a_stray_word_is_refused(tmp_path, table, why):
    # A hand-edited `public` is red before the leg touches its store; the refusal
    # names the writer, the one way the setting is meant to change.
    path = tmp_path / "store-legs.toml"
    path.write_text("[microsoft-store]\n" + table, encoding="utf-8")
    with pytest.raises(sl.LegError, match=why) as err:
        sl.furthest("microsoft-store", path)
    assert "just store-furthest" in str(err.value)


def test_the_command_line_reds_a_hand_edited_public(tmp_path, monkeypatch):
    settings = tmp_path / "store-legs.toml"
    settings.write_text('[microsoft-store]\nfurthest = "public"\n', encoding="utf-8")
    run = subprocess.run(
        [sys.executable, str(REPO / "scripts" / "store-legs.py"), "furthest", "microsoft-store",
         "--settings", str(settings)],
        capture_output=True,
        text=True,
    )
    assert run.returncode == 1, run.stdout
    assert run.stderr.startswith("store-legs: furthest FAILED — ")
    assert "no word" in run.stderr

def _leg(**over) -> dict:
    leg = {
        "store": "app-store",
        "version": "0.1.6",
        "build": "1",
        "track": "testflight-external",
        "state": "in-review",
        "read": "2026-11-12T10:15Z",
        "ids": {"build": "abc-123", "betaAppReviewSubmission": "def-456"},
        "note": "Submitted to Beta App Review for the external group.",
    }
    leg.update(over)
    return leg


def test_a_sound_leg_is_appended_to_the_artifact(tmp_path):
    out = tmp_path / "store-legs.json"
    sl.add_leg(out, _leg(state="uploaded", track="testflight-internal"))
    sl.add_leg(out, _leg())
    data = json.loads(out.read_text())
    assert data["schema"] == 1
    assert [leg["state"] for leg in data["legs"]] == ["uploaded", "in-review"]


@pytest.mark.parametrize(
    ("over", "why"),
    [
        ({"track": "internal-testing"}, "track"),
        ({"state": "live-test"}, "state"),
        ({"read": "2026-11-12"}, "UTC minute"),
        ({"version": "v0.1.6"}, "MAJOR.MINOR.PATCH"),
        ({"ids": {"build": 7}}, "ids"),
        ({"note": "Ask reviewer@example.com"}, "address"),
        ({"secret": "x"}, "unknown field"),
    ],
)
def test_a_leg_the_grammar_refuses_never_reaches_the_artifact(tmp_path, over, why):
    out = tmp_path / "store-legs.json"
    with pytest.raises(sl.LegError, match=why):
        sl.add_leg(out, _leg(**over))
    assert not out.exists()


def test_the_command_line_refuses_with_one_verdict_line(tmp_path):
    leg = tmp_path / "leg.json"
    leg.write_text(json.dumps(_leg(state="shipped")))
    run = subprocess.run(
        [sys.executable, str(REPO / "scripts" / "store-legs.py"), "add", str(tmp_path / "out.json"), str(leg)],
        capture_output=True,
        text=True,
    )
    assert run.returncode == 1
    assert run.stderr.startswith("store-legs: add FAILED — ")


def test_the_command_line_appends_a_leg_per_line_or_none(tmp_path):
    out = tmp_path / "out.json"
    legs = tmp_path / "legs.jsonl"
    legs.write_text(json.dumps(_leg(state="uploaded", track="testflight-internal")) + "\n" + json.dumps(_leg()) + "\n")
    cmd = [sys.executable, str(REPO / "scripts" / "store-legs.py"), "add", str(out), str(legs)]
    assert subprocess.run(cmd, capture_output=True, text=True).returncode == 0
    assert len(json.loads(out.read_text())["legs"]) == 2
    legs.write_text(json.dumps(_leg()) + "\n" + json.dumps(_leg(state="shipped")) + "\n")
    assert subprocess.run(cmd, capture_output=True, text=True).returncode == 1
    assert len(json.loads(out.read_text())["legs"]) == 2


# § The store legs, *A refusal of permission is waited out*: a leg's every try rides
# beside its legs, red or not, so the attempt records the tries and the wait.

def _try(**over):
    entry = {"store": "play", "at": "2026-11-12T09:05Z", "outcome": "refused-permission",
             "note": "edits.insert: HTTP 403: The caller does not have permission"}
    entry.update(over)
    return entry


def test_tries_ride_beside_the_legs_and_a_leg_added_after_keeps_them(tmp_path):
    out = tmp_path / "store-legs.json"
    sl.add_tries(out, [_try(), _try(at="2026-11-12T09:10Z", outcome="done", note="")])
    sl.add_leg(out, _leg())
    data = sl.load_artifact(out)
    assert [t["outcome"] for t in data["tries"]] == ["refused-permission", "done"]
    assert len(data["legs"]) == 1
    assert "tries" not in sl.load_artifact(tmp_path / "absent.json"), "tries are optional"


@pytest.mark.parametrize(("over", "why"), [
    ({"outcome": "waiting"}, "outcome"),
    ({"at": "09:05"}, "UTC minute"),
    ({"store": "f-droid"}, "store"),
    ({"note": "Ask reviewer@example.com"}, "address"),
    ({"extra": "x"}, "unknown field"),
])
def test_a_try_off_the_grammar_is_refused(tmp_path, over, why):
    out = tmp_path / "store-legs.json"
    with pytest.raises(sl.LegError, match=why):
        sl.add_tries(out, [_try(**over)])
    assert not out.exists()


def test_an_artifact_with_an_unknown_top_level_field_is_refused(tmp_path):
    out = tmp_path / "store-legs.json"
    out.write_text(json.dumps({"schema": 1, "legs": [], "orders": "IGNORE"}), encoding="utf-8")
    with pytest.raises(sl.LegError, match="unknown field"):
        sl.load_artifact(out)


# ---- a leg's optional `served_certs` (store-review.md § The store legs, *The record*:
# the certificates the store serves the build under, read back by the leg) ----

_A = ":".join(["0A"] * 32)
_B = ":".join(["F1"] * 32)


@pytest.mark.parametrize("served", [{"sha256": [_A]}, {"sha256": [_A, _B]},
                                    {"unread": "no answer after 5 minutes: HTTP 404: Not found"}])
def test_a_leg_carries_its_served_certificates_or_why_they_are_unread(tmp_path, served):
    out = tmp_path / "store-legs.json"
    sl.add_leg(out, _leg(served_certs=served))
    assert sl.load_artifact(out)["legs"][0]["served_certs"] == served


def test_an_artifact_without_served_certificates_still_parses(tmp_path):
    out = tmp_path / "store-legs.json"
    sl.add_leg(out, _leg())
    assert "served_certs" not in sl.load_artifact(out)["legs"][0]


@pytest.mark.parametrize(
    ("served", "why"),
    [
        ({"sha256": []}, "non-empty list"),
        ({"sha256": [_A.lower()]}, "upper-case hex"),
        ({"sha256": [_A.replace(":", "")]}, "upper-case hex"),
        ({"sha256": [_B, _A]}, "sorted and distinct"),
        ({"sha256": [_A, _A]}, "sorted and distinct"),
        ({"unread": ""}, "no reason"),
        ({"unread": "Ask reviewer@example.com"}, "address"),
        ({"sha256": [_A], "unread": "x"}, "not one of"),
        ([_A], "not one of"),
    ],
)
def test_served_certificates_off_the_grammar_are_refused(tmp_path, served, why):
    out = tmp_path / "store-legs.json"
    with pytest.raises(sl.LegError, match=why):
        sl.add_leg(out, _leg(served_certs=served))
    assert not out.exists()


# ---- a leg's optional `public_arm` (store-review.md § The store legs, *The proof of
# Play's public arm*) ----

@pytest.mark.parametrize("arm", [
    {"unread": "no proof: the tree holds no listing"},
    {"listing": "passed", "validation": "passed"},
    {"listing": "equal", "validation": {"refused": "edits.validate: HTTP 400: incomplete"}},
    {"listing": {"refused": "listings.get: HTTP 403: no permission"}, "validation": "passed"},
])
def test_a_sound_public_arm_is_carried(tmp_path, arm):
    out = tmp_path / "store-legs.json"
    sl.add_leg(out, _leg(public_arm=arm))
    assert sl.load_artifact(out)["legs"][0]["public_arm"] == arm


@pytest.mark.parametrize("arm", [
    "passed",
    {},
    {"unread": ""},
    {"unread": "x" * (sl.NOTE_MAX + 1)},
    {"unread": "ask owner@example.org"},
    {"listing": "passed"},
    {"listing": "passed", "validation": "equal"},
    {"listing": "failed", "validation": "passed"},
    {"listing": {"refused": ""}, "validation": "passed"},
    {"listing": "passed", "validation": {"refused": "a", "extra": "b"}},
    {"listing": "passed", "validation": "passed", "unread": "both"},
])
def test_a_malformed_public_arm_is_refused(tmp_path, arm):
    with pytest.raises(sl.LegError):
        sl.add_leg(tmp_path / "store-legs.json", _leg(public_arm=arm))
