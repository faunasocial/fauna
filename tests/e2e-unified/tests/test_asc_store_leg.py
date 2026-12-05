"""The App Store leg converges a build through App Store Connect and refuses what it must.

`installers/store-review.md` § The store legs: after the upload, the App Store
leg waits for processing (bounded: a build still processing at the bound is a
red and the re-run resumes), gives the build the version's *What to Test*,
attaches it to the internal and the external TestFlight groups and submits it
to Beta App Review — each step reading the store first and acting only on what
is not there yet, so a re-run uploads nothing twice and writes nothing twice.
The Beta App Review submission waits on the acceptance nest: the leg reads
whether that nest answers from where the leg runs, outside its firewall, and
while it does not the leg submits nothing, reports the external track
`uploaded` with a note naming the wait and ends green, so the job's re-run
after the owner's lift submits (`org-nests.md` § fauna.build — the acceptance
nest, *Exposure*). A dry run writes nothing; the leg reports each state reached in the
`store-legs.json` grammar and never writes the record.

With `furthest = "public"` the leg goes on to the App Store's public arm (§ The
store legs, *The App Store's public arm*): a first half that is never held —
the App Store version with the TestFlight build, the listing's texts and
screenshots written only on a difference (*What's New* withheld on a first
version), the four standing answers set when absent and checked at every run
(France available or a price other than free is red before anything is
submitted), the review information without its secret — and a second half
that submits to App Review only when the acceptance nest answers, `:latest`
serves the version and the review information holds a password and a contact,
else reports the `app-store` track `uploaded` with a note naming the wait.

`scripts/asc/store-leg.swift`'s `--fixture` mode replays App Store Connect's
replies and prints every write it would send, so each step is held here with no
key and no network. The replies are shaped from App Store Connect's documented
resources; every identifier is made up.

tier_1 in spirit — no nest, no app, no network — but it runs the Swift
interpreter, which only a macOS box with Xcode has.
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from helpers.app_surface import skip_environment

pytestmark = [pytest.mark.tier_1, pytest.mark.host_platform("macos"), pytest.mark.timeout(900)]

ROOT = Path(__file__).resolve().parents[3]
ASC = ROOT / "scripts" / "asc"
sys.path.insert(0, str(ROOT / "scripts"))

from _cloud_project import ORG_ZONE  # noqa: E402
import _store_legs as sl  # noqa: E402

APP = "6700000000"
BUILD = "b0000000-0000-4000-8000-000000000001"
INTERNAL = "g-internal"
EXTERNAL = "g-external"
TEXT = "Sign in with the review account and post to the feed."
# The fixture's reading of the acceptance nest: the leg's one request outside
# App Store Connect, keyed like a reply.
PROBE = f"PROBE https://{ORG_ZONE}/api/v1/health"
UNREACHABLE = {"_status": 0, "_body": "the request timed out"}


def _builds(state: str) -> dict:
    return {"data": [{"type": "builds", "id": BUILD, "attributes": {"version": "1", "processingState": state}}]}


def _replies(**over) -> dict:
    replies = {
        "/v1/apps": {"data": [{"type": "apps", "id": APP, "attributes": {"bundleId": "social.fauna.fauna"}}]},
        "/v1/builds": _builds("VALID"),
        f"/v1/builds/{BUILD}/betaBuildLocalizations": {"data": []},
        "/v1/betaGroups": {"data": [
            {"type": "betaGroups", "id": INTERNAL, "attributes": {"name": "Fauna internal", "isInternalGroup": True}},
            {"type": "betaGroups", "id": EXTERNAL, "attributes": {"name": "Fauna testers", "isInternalGroup": False}},
        ]},
        f"/v1/betaGroups/{INTERNAL}/relationships/builds": {"data": []},
        f"/v1/betaGroups/{EXTERNAL}/relationships/builds": {"data": []},
        f"/v1/builds/{BUILD}/buildBetaDetail": {"data": {"attributes": {
            "internalBuildState": "IN_BETA_TESTING", "externalBuildState": "WAITING_FOR_BETA_REVIEW"}}},
        "/v1/betaAppReviewSubmissions": {"data": []},
        "POST /v1/betaAppReviewSubmissions": {"data": {
            "type": "betaAppReviewSubmissions", "id": "s-1", "attributes": {"betaReviewState": "WAITING_FOR_REVIEW"}}},
        PROBE: {"status": "ok"},
    }
    replies.update(over)
    return replies


def _public_inputs(tmp_path: Path, listing: dict | None = None) -> list[str]:
    """The public arm's inputs as the workflow hands them over: the texts `store-legs.py
    texts` wrote, one file per field, and the screenshot directories."""
    texts = tmp_path / "listing"
    texts.mkdir(exist_ok=True)
    for name, body in (LISTING if listing is None else listing).items():
        (texts / f"{name}.txt").write_text(body + "\n")
    images = tmp_path / "images"
    for display, content in SHOTS.items():
        (images / display).mkdir(parents=True, exist_ok=True)
        (images / display / "01-feed.png").write_bytes(content)
    return ["--furthest", "public", "--listing", str(texts), "--images", str(images)]


def _run(tmp_path: Path, replies: dict | None, *extra: str, text: str = TEXT,
         public: bool = False, listing: dict | None = None) -> tuple[subprocess.CompletedProcess, list[str], list[dict]]:
    if shutil.which("xcrun") is None:
        skip_environment("no xcrun on this box (the App Store leg runs on the Swift interpreter, macOS with Xcode only)")
    fixture = tmp_path / "replies.json"
    fixture.write_text(json.dumps(replies or {}))
    wtt = tmp_path / "what-to-test.txt"
    wtt.write_text(text)
    legs = tmp_path / "legs.jsonl"
    source = (ASC / "common.swift").read_text() + (ASC / "store-leg.swift").read_text()
    replay = ["--fixture", str(fixture)] if replies is not None else []
    arm = _public_inputs(tmp_path, listing) if public else []
    env = {k: v for k, v in os.environ.items() if not k.startswith("FAUNA_ASC_STORE")}
    proc = subprocess.run(
        ["xcrun", "swift", "-", "--version", "0.1.6", "--what-to-test", str(wtt), "--legs", str(legs),
         "--poll", "0", *replay, *arm, *extra],
        input=source, capture_output=True, text=True, timeout=840, cwd=ROOT, env=env,
    )
    writes = [line.removeprefix("fixture-write: ") for line in proc.stderr.splitlines() if line.startswith("fixture-write: ")]
    reported = [json.loads(line) for line in legs.read_text().splitlines()] if legs.exists() else []
    return proc, writes, reported


def test_a_fresh_build_is_given_its_text_groups_and_review(tmp_path):
    proc, writes, legs = _run(tmp_path, _replies())
    assert proc.returncode == 0, proc.stderr
    methods = [w.split(" ", 2)[:2] for w in writes]
    assert methods == [
        ["POST", "/v1/betaBuildLocalizations"],
        ["POST", f"/v1/betaGroups/{INTERNAL}/relationships/builds"],
        ["POST", f"/v1/betaGroups/{EXTERNAL}/relationships/builds"],
        ["POST", "/v1/betaAppReviewSubmissions"],
    ]
    body = json.loads(writes[0].split(" ", 2)[2])
    assert body["data"]["attributes"] == {"locale": "en-US", "whatsNew": TEXT}
    # One leg per store per run — the attempt refuses a store reported twice —
    # carrying the furthest state the store read.
    assert [(leg["track"], leg["state"]) for leg in legs] == [("testflight-external", "in-review")]
    assert sl.leg_problems(legs[0]) == [], legs[0]
    assert legs[0]["ids"]["betaAppReviewSubmission"] == "s-1"


def test_a_red_after_a_state_was_reached_leaves_that_state(tmp_path):
    # Beta App Review refuses the submission (the review details are the
    # console's): the leg is red, and the report holds the internal group's state.
    replies = _replies(**{"POST /v1/betaAppReviewSubmissions": {"_status": 409, "_body": "missing beta review details"}})
    proc, _, legs = _run(tmp_path, replies)
    assert proc.returncode == 2 and "missing beta review details" in proc.stderr
    assert [(leg["track"], leg["state"]) for leg in legs] == [("testflight-internal", "serving")]


def test_a_re_run_over_a_converged_build_writes_nothing(tmp_path):
    replies = _replies(**{
        f"/v1/builds/{BUILD}/betaBuildLocalizations": {"data": [
            {"type": "betaBuildLocalizations", "id": "l-1", "attributes": {"locale": "en-US", "whatsNew": TEXT}}]},
        f"/v1/betaGroups/{INTERNAL}/relationships/builds": {"data": [{"type": "builds", "id": BUILD}]},
        f"/v1/betaGroups/{EXTERNAL}/relationships/builds": {"data": [{"type": "builds", "id": BUILD}]},
        "/v1/betaAppReviewSubmissions": {"data": [
            {"type": "betaAppReviewSubmissions", "id": "s-1", "attributes": {"betaReviewState": "IN_REVIEW"}}]},
    })
    proc, writes, legs = _run(tmp_path, replies)
    assert proc.returncode == 0, proc.stderr
    assert writes == []
    assert legs[-1]["state"] == "in-review"


def _review_writes(writes: list[str]) -> list[str]:
    return [w for w in writes if w.startswith("POST /v1/betaAppReviewSubmissions")]


def test_an_unreachable_acceptance_nest_holds_the_review_and_the_leg_stays_green(tmp_path):
    # A reviewer who cannot reach the acceptance nest rejects the build and the
    # version string is spent: the leg attaches the groups, submits nothing,
    # and reports the wait in the grammar the attempt reads as not submitted.
    proc, writes, legs = _run(tmp_path, _replies(**{PROBE: UNREACHABLE}))
    assert proc.returncode == 0, proc.stderr
    assert _review_writes(writes) == []
    assert [w.split(" ", 2)[:2] for w in writes][-1] == ["POST", f"/v1/betaGroups/{EXTERNAL}/relationships/builds"]
    assert [(leg["track"], leg["state"]) for leg in legs] == [("testflight-external", "uploaded")]
    assert sl.leg_problems(legs[0]) == [], legs[0]
    assert "acceptance nest" in legs[0]["note"] and "re-run" in legs[0]["note"]
    assert ORG_ZONE not in legs[0]["note"]  # the record carries no address
    assert "review WAITING" in proc.stderr


def test_a_fixture_with_no_reading_of_the_nest_submits_nothing(tmp_path):
    # No reading is never read as an open nest.
    replies = _replies()
    del replies[PROBE]
    proc, writes, legs = _run(tmp_path, replies)
    assert proc.returncode == 0, proc.stderr
    assert _review_writes(writes) == []
    assert legs[-1]["state"] == "uploaded"


def test_a_refusing_acceptance_nest_is_not_open(tmp_path):
    # An answer that is not a 2xx (a proxy's 502, a closed door's 403) is no
    # nest a reviewer can sign in to; the reply's body is never read.
    proc, writes, legs = _run(tmp_path, _replies(**{PROBE: {"_status": 502, "_body": "bad gateway"}}))
    assert proc.returncode == 0, proc.stderr
    assert _review_writes(writes) == [] and legs[-1]["state"] == "uploaded"


def test_an_existing_submission_is_read_whatever_the_nest(tmp_path):
    # The guard is on the write alone: a review already open is reported as before.
    replies = _replies(**{PROBE: UNREACHABLE, "/v1/betaAppReviewSubmissions": {"data": [
        {"type": "betaAppReviewSubmissions", "id": "s-1", "attributes": {"betaReviewState": "WAITING_FOR_REVIEW"}}]}})
    proc, writes, legs = _run(tmp_path, replies)
    assert proc.returncode == 0, proc.stderr
    assert _review_writes(writes) == [] and legs[-1]["state"] == "in-review"


def test_a_dry_run_says_it_would_wait_while_the_nest_is_closed(tmp_path):
    proc, writes, legs = _run(tmp_path, _replies(**{PROBE: UNREACHABLE}), "--dry-run")
    assert proc.returncode == 0, proc.stderr
    assert writes == [] and legs == []
    assert "would wait" in proc.stderr and "would submit the build to Beta App Review" not in proc.stderr


def test_the_leg_reads_the_acceptance_nest_named_by_the_tree():
    # One home for the address: the cloud-project map's zone, whose apex is the
    # acceptance nest; the leg spells it once, and this pin holds the two equal.
    source = (ASC / "store-leg.swift").read_text()
    assert f'let acceptanceNest = "{ORG_ZONE}"' in source


def test_a_changed_text_replaces_the_old_one(tmp_path):
    replies = _replies(**{f"/v1/builds/{BUILD}/betaBuildLocalizations": {"data": [
        {"type": "betaBuildLocalizations", "id": "l-1", "attributes": {"locale": "en-US", "whatsNew": "old"}}]}})
    proc, writes, _ = _run(tmp_path, replies)
    assert proc.returncode == 0, proc.stderr
    assert writes[0].startswith("PATCH /v1/betaBuildLocalizations/l-1 ")


def test_absent_groups_are_created_without_testers(tmp_path):
    proc, writes, _ = _run(tmp_path, _replies(**{"/v1/betaGroups": {"data": []}}))
    assert proc.returncode == 0, proc.stderr
    created = [json.loads(w.split(" ", 2)[2]) for w in writes if w.startswith("POST /v1/betaGroups ")]
    assert [(c["data"]["attributes"]["name"], c["data"]["attributes"]["isInternalGroup"]) for c in created] == [
        ("Fauna internal", True), ("Fauna testers", False)]
    assert all("betaTesters" not in json.dumps(c) for c in created)


def test_an_all_builds_group_is_never_posted_a_build(tmp_path):
    # The owner makes the internal group by hand with automatic distribution on
    # (hasAccessToAllBuilds true): it holds every build by definition, so the
    # leg writes nothing to it, whatever its builds relationship reads, and the
    # external group is attached as before.
    replies = _replies(**{"/v1/betaGroups": {"data": [
        {"type": "betaGroups", "id": INTERNAL,
         "attributes": {"name": "Fauna internal", "isInternalGroup": True, "hasAccessToAllBuilds": True}},
        {"type": "betaGroups", "id": EXTERNAL,
         "attributes": {"name": "Fauna testers", "isInternalGroup": False, "hasAccessToAllBuilds": False}},
    ]}})
    proc, writes, _ = _run(tmp_path, replies)
    assert proc.returncode == 0, proc.stderr
    assert not [w for w in writes if f"/v1/betaGroups/{INTERNAL}" in w], writes
    assert any(w.startswith(f"POST /v1/betaGroups/{EXTERNAL}/relationships/builds") for w in writes), writes
    assert "has access to all builds" in proc.stdout + proc.stderr


def test_processing_is_waited_for_then_the_leg_goes_on(tmp_path):
    replies = _replies(**{"/v1/builds": [_builds("PROCESSING"), _builds("PROCESSING"), _builds("VALID")]})
    proc, _, legs = _run(tmp_path, replies)
    assert proc.returncode == 0, proc.stderr
    assert [leg["state"] for leg in legs] == ["in-review"]


def test_a_build_still_processing_at_the_bound_is_red_and_writes_nothing(tmp_path):
    proc, writes, legs = _run(tmp_path, _replies(**{"/v1/builds": _builds("PROCESSING")}), "--processing-wait", "0")
    assert proc.returncode == 6
    assert "still PROCESSING" in proc.stderr and "re-run" in proc.stderr
    assert writes == [] and legs == []


def test_a_build_app_store_connect_refused_is_red(tmp_path):
    proc, writes, _ = _run(tmp_path, _replies(**{"/v1/builds": _builds("INVALID")}))
    assert proc.returncode == 6 and writes == []


def test_no_build_for_the_version_is_red_before_any_write(tmp_path):
    proc, writes, _ = _run(tmp_path, _replies(**{"/v1/builds": {"data": []}}))
    assert proc.returncode == 5
    assert "the upload step comes first" in proc.stderr
    assert writes == []


def test_status_tells_the_upload_step_whether_to_upload(tmp_path):
    held, _, _ = _run(tmp_path, _replies(), "--status")
    assert held.returncode == 0 and "no upload" in held.stderr
    absent, writes, _ = _run(tmp_path, _replies(**{"/v1/builds": {"data": []}}), "--status")
    assert absent.returncode == 5 and writes == []


def test_a_dry_run_writes_nothing_and_reports_nothing(tmp_path):
    proc, writes, legs = _run(tmp_path, _replies(), "--dry-run")
    assert proc.returncode == 0, proc.stderr
    assert writes == [] and legs == []
    assert "would submit the build to Beta App Review" in proc.stderr


def test_an_empty_text_is_refused_before_the_store_is_asked(tmp_path):
    proc, writes, _ = _run(tmp_path, {}, text="  \n")
    assert proc.returncode == 7 and "empty" in proc.stderr and writes == []


def test_furthest_public_without_its_texts_is_refused_before_the_store_is_asked(tmp_path):
    proc, writes, _ = _run(tmp_path, {}, "--furthest", "public")
    assert proc.returncode == 7 and "--listing" in proc.stderr and writes == []
    listing = dict(LISTING)
    del listing["review-notes"]
    proc, writes, _ = _run(tmp_path, {}, public=True, listing=listing)
    assert proc.returncode == 7 and "review-notes" in proc.stderr and writes == []
    proc, writes, _ = _run(tmp_path, {}, public=True, listing=dict(LISTING, **{"listing-name": "x" * 31}))
    assert proc.returncode == 7 and "listing-name" in proc.stderr and writes == []


def test_a_rejected_review_is_reported_and_red(tmp_path):
    replies = _replies(**{"/v1/betaAppReviewSubmissions": {"data": [
        {"type": "betaAppReviewSubmissions", "id": "s-1", "attributes": {"betaReviewState": "REJECTED"}}]}})
    proc, _, legs = _run(tmp_path, replies)
    assert proc.returncode == 6
    assert legs[-1]["state"] == "rejected"


def test_the_store_key_is_read_from_the_environment_only():
    source = (ASC / "store-leg.swift").read_text()
    assert 'loadCredential(prefix: "FAUNA_ASC_STORE", localStore: false)' in source
    # The record has one writer, and it is not the leg.
    assert "store-review.toml\")" not in source and "store-review.py" not in source


LINK = "join/SECRETLINK"


def _group_writes(writes: list[str]) -> list[dict]:
    return [json.loads(w.split(" ", 2)[2]) for w in writes if w.startswith("POST /v1/betaGroups ")]


def test_the_created_external_group_gets_its_public_link_and_the_internal_none(tmp_path):
    proc, writes, _ = _run(tmp_path, _replies(**{"/v1/betaGroups": {"data": []}}))
    assert proc.returncode == 0, proc.stderr
    internal, external = _group_writes(writes)
    assert internal["data"]["attributes"]["isInternalGroup"] is True
    assert not [k for k in internal["data"]["attributes"] if k.startswith("publicLink")]
    attributes = external["data"]["attributes"]
    assert attributes["publicLinkEnabled"] is True
    assert attributes["publicLinkLimitEnabled"] is True
    assert attributes["publicLinkLimit"] == 100


@pytest.mark.parametrize("on", [True, False])
def test_an_existing_external_group_is_never_written_and_reads_link_on_or_off(tmp_path, on):
    replies = _replies(**{"/v1/betaGroups": {"data": [
        {"type": "betaGroups", "id": INTERNAL, "attributes": {"name": "Fauna internal", "isInternalGroup": True}},
        {"type": "betaGroups", "id": EXTERNAL, "attributes": {
            "name": "Fauna testers", "isInternalGroup": False, "publicLinkEnabled": on, "publicLink": LINK}},
    ]}})
    proc, writes, legs = _run(tmp_path, replies)
    assert proc.returncode == 0, proc.stderr
    assert not [w for w in writes if w.startswith(("PATCH /v1/betaGroups", "PUT", "DELETE"))], writes
    assert not _group_writes(writes)
    assert f"public link {'on' if on else 'off'}" in legs[0]["note"]


def test_the_public_link_is_in_no_output_and_no_report(tmp_path):
    replies = _replies(**{"/v1/betaGroups": {"data": [
        {"type": "betaGroups", "id": INTERNAL, "attributes": {"name": "Fauna internal", "isInternalGroup": True}},
        {"type": "betaGroups", "id": EXTERNAL, "attributes": {
            "name": "Fauna testers", "isInternalGroup": False, "publicLinkEnabled": True,
            "publicLink": LINK, "publicLinkId": "SECRETLINK"}},
    ]}})
    proc, writes, legs = _run(tmp_path, replies)
    assert proc.returncode == 0, proc.stderr
    everything = proc.stdout + proc.stderr + json.dumps(legs) + "\n".join(writes)
    assert "SECRETLINK" not in everything and LINK not in everything


def test_the_leg_source_never_patches_a_group_nor_reads_the_link():
    source = (ASC / "store-leg.swift").read_text()
    patched = [line for line in source.splitlines() if '"PATCH"' in line and "betaGroups" in line]
    assert not patched and "PATCH /v1/betaGroups" not in source
    assert "publicLinkId" not in source and '"publicLink"' not in source and "publicLink," not in source


# --- the App Store's public arm (installers/store-review.md § The store legs, *The App
# Store's public arm*) ---------------------------------------------------------------------

LISTING = {
    "whats-new": "Replies now thread under the post they answer.",
    "listing-name": "Fauna",
    "listing-subtitle": "Your social feed, your rules",
    "listing-promotional-text": "One feed for the networks you follow.",
    "listing-description": "Fauna gathers the people you follow into one feed.",
    "listing-keywords": "social,feed,fediverse",
    "listing-support-url": "https://fauna.social/support",
    "listing-marketing-url": "https://fauna.social",
    "listing-privacy-url": "https://fauna.social/privacy",
    "review-notes": "Sign in with the review account: choose Import existing, paste the key.",
}
SHOTS = {"APP_IPHONE_67": b"png-iphone-feed", "APP_IPAD_PRO_3GEN_129": b"png-ipad-feed"}
VERSION_ID = "v-1"
VLOC = "vl-1"
INFO = "ai-1"
INFOLOC = "il-1"
SECRET = "Hunter2-Sekret-Pa55word"
CONTACT = "contact-person@example.org"
LATEST = "PROBE latest ghcr.io/faunasocial/nest"
VERSION_FIELDS = {
    "description": LISTING["listing-description"], "keywords": LISTING["listing-keywords"],
    "promotionalText": LISTING["listing-promotional-text"], "supportUrl": LISTING["listing-support-url"],
    "marketingUrl": LISTING["listing-marketing-url"],
}
INFO_FIELDS = {"name": LISTING["listing-name"], "subtitle": LISTING["listing-subtitle"],
               "privacyPolicyUrl": LISTING["listing-privacy-url"]}


def _md5(content: bytes) -> str:
    return hashlib.md5(content).hexdigest()


def _version(state="PREPARE_FOR_SUBMISSION", vid=VERSION_ID, string="0.1.6"):
    return {"type": "appStoreVersions", "id": vid,
            "attributes": {"versionString": string, "platform": "IOS", "appVersionState": state}}


def _territories(france: bool):
    return {"data": [
        {"type": "territoryAvailabilities", "id": f"ta-{t}", "attributes": {"available": t != "FRA" or france},
         "relationships": {"territory": {"data": {"type": "territories", "id": t}}}}
        for t in ("USA", "NOR", "FRA")]}


def _converged_shots():
    replies = {f"/v1/appStoreVersionLocalizations/{VLOC}/appScreenshotSets": {"data": [
        {"type": "appScreenshotSets", "id": f"set-{d}", "attributes": {"screenshotDisplayType": d}} for d in SHOTS]}}
    for d, content in SHOTS.items():
        replies[f"/v1/appScreenshotSets/set-{d}/appScreenshots"] = {"data": [
            {"type": "appScreenshots", "id": f"sc-{d}", "attributes": {
                "fileName": "01-feed.png", "sourceFileChecksum": _md5(content),
                "assetDeliveryState": {"state": "COMPLETE"}}}]}
    return replies


def _public(**over) -> dict:
    """A store whose public arm is converged except where `over` says: the version exists
    with the build, the texts and screenshots equal the tree's, the standing answers hold,
    the review information carries the reviewer's secret and a contact, and the nest
    answers and `:latest` serves the version — so the run only submits."""
    replies = _replies()
    replies.update({
        f"/v1/apps/{APP}/appStoreVersions": {"data": [_version()]},
        f"/v1/appStoreVersions/{VERSION_ID}/build": {"data": {"type": "builds", "id": BUILD}},
        f"/v1/appStoreVersions/{VERSION_ID}/appStoreVersionLocalizations": {"data": [
            {"type": "appStoreVersionLocalizations", "id": VLOC, "attributes": dict(VERSION_FIELDS, locale="en-US")}]},
        f"/v1/apps/{APP}/appInfos": {"data": [{"type": "appInfos", "id": INFO, "attributes": {"state": "PREPARE_FOR_SUBMISSION"}}]},
        f"/v1/appInfos/{INFO}/appInfoLocalizations": {"data": [
            {"type": "appInfoLocalizations", "id": INFOLOC, "attributes": dict(INFO_FIELDS, locale="en-US")}]},
        f"/v1/appInfos/{INFO}/primaryCategory": {"data": {"type": "appCategories", "id": "SOCIAL_NETWORKING"}},
        f"/v1/apps/{APP}": {"data": {"type": "apps", "id": APP, "attributes": {"contentRightsDeclaration": "USES_THIRD_PARTY_CONTENT"}}},
        f"/v1/apps/{APP}/appPriceSchedule": {"data": {"type": "appPriceSchedules", "id": "ps-1"}},
        "/v1/appPriceSchedules/ps-1/manualPrices": {
            "data": [{"type": "appPrices", "id": "mp-1", "relationships": {"appPricePoint": {"data": {"type": "appPricePoints", "id": "pp-0"}}}}],
            "included": [{"type": "appPricePoints", "id": "pp-0", "attributes": {"customerPrice": "0.0"}}]},
        f"/v1/apps/{APP}/appAvailabilityV2": {"data": {"type": "appAvailabilities", "id": "av-1"}},
        "/v2/appAvailabilities/av-1/territoryAvailabilities": _territories(france=False),
        f"/v1/appStoreVersions/{VERSION_ID}/appStoreReviewDetail": {"data": {"type": "appStoreReviewDetails", "id": "rd-1", "attributes": {
            "demoAccountRequired": True, "demoAccountName": "apple-reviewer", "demoAccountPassword": SECRET,
            "notes": LISTING["review-notes"], "contactFirstName": "Pat", "contactLastName": "Doe",
            "contactPhone": "+4700000000", "contactEmail": CONTACT}}},
        "/v1/reviewSubmissions": {"data": []},
        "POST /v1/reviewSubmissions": {"data": {"type": "reviewSubmissions", "id": "rs-1", "attributes": {"state": "READY_FOR_REVIEW"}}},
        "PATCH /v1/reviewSubmissions/rs-1": {"data": {"type": "reviewSubmissions", "id": "rs-1", "attributes": {"state": "WAITING_FOR_REVIEW"}}},
        LATEST: {"version": "0.1.6"},
    })
    replies.update(_converged_shots())
    replies.update(over)
    return replies


PUBLIC_PATHS = ("appStoreVersion", "appInfo", "appScreenshot", "reviewSubmission", "appPrice",
                "appAvailabilit", "appStoreReviewDetail", f"/v1/apps/{APP} ")


def _public_writes(writes: list[str]) -> list[str]:
    return [w for w in writes if any(p in w.split(" ", 2)[1] + " " for p in PUBLIC_PATHS) or w.startswith("UPLOAD")]


def _submission_writes(writes: list[str]) -> list[str]:
    return [w for w in writes if "reviewSubmission" in w.split(" ", 2)[1]]


def _body(writes: list[str], method_path: str) -> dict:
    found = [w for w in writes if w.startswith(method_path + " ")]
    assert len(found) == 1, (method_path, writes)
    return json.loads(found[0].split(" ", 2)[2])


def _track(legs: list[dict], track: str) -> dict:
    found = [leg for leg in legs if leg["track"] == track]
    assert len(found) == 1, legs
    return found[0]


def test_a_testing_run_never_touches_the_app_store_version(tmp_path):
    proc, writes, legs = _run(tmp_path, _public())
    assert proc.returncode == 0, proc.stderr
    assert _public_writes(writes) == []
    assert [leg["track"] for leg in legs] == ["testflight-external"]


def test_a_converged_public_arm_only_submits_in_order(tmp_path):
    proc, writes, legs = _run(tmp_path, _public(), public=True)
    assert proc.returncode == 0, proc.stderr
    public = _public_writes(writes)
    assert [w.split(" ", 2)[:2] for w in public] == [
        ["POST", "/v1/reviewSubmissions"], ["POST", "/v1/reviewSubmissionItems"], ["PATCH", "/v1/reviewSubmissions/rs-1"]]
    assert _body(writes, "POST /v1/reviewSubmissions")["data"]["attributes"] == {"platform": "IOS"}
    item = _body(writes, "POST /v1/reviewSubmissionItems")["data"]["relationships"]
    assert item["reviewSubmission"]["data"]["id"] == "rs-1" and item["appStoreVersion"]["data"]["id"] == VERSION_ID
    assert _body(writes, "PATCH /v1/reviewSubmissions/rs-1")["data"]["attributes"] == {"submitted": True}
    # The App Store track beside the TestFlight one, both in the legs' grammar.
    assert [(leg["track"], leg["state"]) for leg in legs] == [("testflight-external", "in-review"), ("app-store", "in-review")]
    assert all(sl.leg_problems(leg) == [] for leg in legs), legs
    assert _track(legs, "app-store")["ids"]["reviewSubmission"] == "rs-1"


def test_the_version_is_created_once_with_its_build_and_reused(tmp_path):
    replies = _public(**{f"/v1/apps/{APP}/appStoreVersions": {"data": []},
                         "POST /v1/appStoreVersions": {"data": _version()}})
    proc, writes, _ = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    body = _body(writes, "POST /v1/appStoreVersions")["data"]
    assert body["attributes"] == {"platform": "IOS", "versionString": "0.1.6", "releaseType": "AFTER_APPROVAL"}
    assert body["relationships"]["app"]["data"]["id"] == APP
    assert body["relationships"]["build"]["data"] == {"type": "builds", "id": BUILD}
    assert not [w for w in writes if w.split(" ", 2)[1].endswith("/relationships/build")]
    again, writes, _ = _run(tmp_path, _public(), public=True)
    assert again.returncode == 0, again.stderr
    assert not [w for w in writes if "appStoreVersions" in w.split(" ", 2)[1]], writes


def test_a_version_without_the_build_is_given_it(tmp_path):
    proc, writes, _ = _run(tmp_path, _public(**{f"/v1/appStoreVersions/{VERSION_ID}/build": {"data": None}}), public=True)
    assert proc.returncode == 0, proc.stderr
    assert _body(writes, f"PATCH /v1/appStoreVersions/{VERSION_ID}/relationships/build") == {
        "data": {"type": "builds", "id": BUILD}}


def test_texts_are_written_only_where_they_differ_and_whats_new_is_withheld_on_a_first_version(tmp_path):
    replies = _public(**{
        f"/v1/appStoreVersions/{VERSION_ID}/appStoreVersionLocalizations": {"data": [
            {"type": "appStoreVersionLocalizations", "id": VLOC, "attributes": dict(VERSION_FIELDS, locale="en-US", keywords="old")}]},
        f"/v1/appInfos/{INFO}/appInfoLocalizations": {"data": [
            {"type": "appInfoLocalizations", "id": INFOLOC, "attributes": dict(INFO_FIELDS, locale="en-US", subtitle="old")}]},
    })
    proc, writes, _ = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    assert _body(writes, f"PATCH /v1/appStoreVersionLocalizations/{VLOC}")["data"]["attributes"] == {
        "keywords": LISTING["listing-keywords"]}
    assert _body(writes, f"PATCH /v1/appInfoLocalizations/{INFOLOC}")["data"]["attributes"] == {
        "subtitle": LISTING["listing-subtitle"]}
    assert "whatsNew" not in json.dumps(_public_writes(writes))


def test_whats_new_is_sent_once_the_app_has_a_version_on_sale(tmp_path):
    replies = _public(**{f"/v1/apps/{APP}/appStoreVersions": {"data": [
        _version(), _version("READY_FOR_DISTRIBUTION", vid="v-0", string="0.1.5")]}})
    proc, writes, _ = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    assert _body(writes, f"PATCH /v1/appStoreVersionLocalizations/{VLOC}")["data"]["attributes"] == {
        "whatsNew": LISTING["whats-new"]}


def test_absent_screenshots_are_reserved_uploaded_and_committed_and_equal_ones_untouched(tmp_path):
    replies = _public(**{
        f"/v1/appStoreVersionLocalizations/{VLOC}/appScreenshotSets": {"data": [
            {"type": "appScreenshotSets", "id": "set-APP_IPHONE_67", "attributes": {"screenshotDisplayType": "APP_IPHONE_67"}}]},
        "/v1/appScreenshotSets/set-APP_IPHONE_67/appScreenshots": {"data": [
            {"type": "appScreenshots", "id": "sc-old", "attributes": {"fileName": "old.png", "sourceFileChecksum": "0" * 32,
                                                                     "assetDeliveryState": {"state": "COMPLETE"}}}]},
        "POST /v1/appScreenshots": {"data": {"type": "appScreenshots", "id": "sc-new", "attributes": {"uploadOperations": [
            {"method": "PUT", "url": "https://upload.example/part-1", "offset": 0, "length": 64, "requestHeaders": [
                {"name": "Content-Type", "value": "image/png"}]}]}}},
        "/v1/appScreenshots/sc-new": {"data": {"type": "appScreenshots", "id": "sc-new", "attributes": {
            "assetDeliveryState": {"state": "COMPLETE"}}}},
    })
    proc, writes, _ = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    shots = [w for w in writes if "appScreenshot" in w.split(" ", 2)[1] or w.startswith("UPLOAD")]
    # The display types in name order: the iPad set is absent and made, the iPhone set's
    # old screenshot is cleared and the tree's uploaded whole.
    assert [w.split(" ", 2)[:2] for w in shots] == [
        ["POST", "/v1/appScreenshotSets"],
        ["POST", "/v1/appScreenshots"], ["UPLOAD", "https://upload.example/part-1"], ["PATCH", "/v1/appScreenshots/sc-new"],
        ["DELETE", "/v1/appScreenshots/sc-old"],
        ["POST", "/v1/appScreenshots"], ["UPLOAD", "https://upload.example/part-1"], ["PATCH", "/v1/appScreenshots/sc-new"],
    ]
    commits = [json.loads(w.split(" ", 2)[2]) for w in shots if w.startswith("PATCH")]
    assert [c["data"]["attributes"] for c in commits] == [
        {"uploaded": True, "sourceFileChecksum": _md5(SHOTS["APP_IPAD_PRO_3GEN_129"])},
        {"uploaded": True, "sourceFileChecksum": _md5(SHOTS["APP_IPHONE_67"])}]
    created = json.loads([w for w in shots if w.startswith("POST /v1/appScreenshotSets")][0].split(" ", 2)[2])
    assert created["data"]["attributes"] == {"screenshotDisplayType": "APP_IPAD_PRO_3GEN_129"}
    assert created["data"]["relationships"]["appStoreVersionLocalization"]["data"]["id"] == VLOC
    reserve = json.loads([w for w in shots if w.startswith("POST /v1/appScreenshots ")][-1].split(" ", 2)[2])
    assert reserve["data"]["attributes"] == {"fileName": "01-feed.png", "fileSize": len(SHOTS["APP_IPHONE_67"])}
    assert reserve["data"]["relationships"]["appScreenshotSet"]["data"]["id"] == "set-APP_IPHONE_67"


def test_absent_standing_answers_are_set_france_left_out(tmp_path):
    replies = _public(**{
        f"/v1/appInfos/{INFO}/primaryCategory": {"data": None},
        f"/v1/apps/{APP}": {"data": {"type": "apps", "id": APP, "attributes": {}}},
        f"/v1/apps/{APP}/appPriceSchedule": {"_status": 404, "_body": "not found"},
        f"/v1/apps/{APP}/appPricePoints": {"data": [
            {"type": "appPricePoints", "id": "pp-1", "attributes": {"customerPrice": "0.99"}},
            {"type": "appPricePoints", "id": "pp-0", "attributes": {"customerPrice": "0.0"}}]},
        f"/v1/apps/{APP}/appAvailabilityV2": {"_status": 404, "_body": "not found"},
        "/v1/territories": {"data": [{"type": "territories", "id": t} for t in ("USA", "NOR", "FRA")]},
    })
    proc, writes, _ = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    category = _body(writes, f"PATCH /v1/appInfos/{INFO}")["data"]["relationships"]["primaryCategory"]["data"]
    assert category == {"type": "appCategories", "id": "SOCIAL_NETWORKING"}
    assert _body(writes, f"PATCH /v1/apps/{APP}")["data"]["attributes"] == {"contentRightsDeclaration": "USES_THIRD_PARTY_CONTENT"}
    price = _body(writes, "POST /v1/appPriceSchedules")
    assert [i["relationships"]["appPricePoint"]["data"]["id"] for i in price["included"]] == ["pp-0"]
    assert price["data"]["relationships"]["baseTerritory"]["data"]["id"] == "USA"
    availability = _body(writes, "POST /v2/appAvailabilities")
    available = {i["relationships"]["territory"]["data"]["id"]: i["attributes"]["available"] for i in availability["included"]}
    assert available == {"USA": True, "NOR": True, "FRA": False}
    assert availability["data"]["attributes"] == {"availableInNewTerritories": False}


@pytest.mark.parametrize("over, why", [
    ({"/v2/appAvailabilities/av-1/territoryAvailabilities": _territories(france=True)}, "France"),
    ({"/v1/appPriceSchedules/ps-1/manualPrices": {
        "data": [{"type": "appPrices", "id": "mp-1", "relationships": {"appPricePoint": {"data": {"type": "appPricePoints", "id": "pp-1"}}}}],
        "included": [{"type": "appPricePoints", "id": "pp-1", "attributes": {"customerPrice": "0.99"}}]}}, "free"),
    ({f"/v1/appInfos/{INFO}/primaryCategory": {"data": {"type": "appCategories", "id": "GAMES"}}}, "category"),
])
def test_a_standing_answer_read_wrong_is_red_before_any_submission(tmp_path, over, why):
    proc, writes, legs = _run(tmp_path, _public(**over), public=True)
    assert proc.returncode == 8, proc.stderr
    assert why in proc.stderr
    assert _submission_writes(writes) == []
    assert "app-store" not in [leg["track"] for leg in legs]


@pytest.mark.parametrize("over, words", [
    ({PROBE: UNREACHABLE}, "acceptance nest"),
    ({LATEST: {"version": "0.1.5"}}, "latest"),
    ({}, "latest"),  # no reading of `:latest` is never a pass
    ({f"/v1/appStoreVersions/{VERSION_ID}/appStoreReviewDetail": {"data": {"type": "appStoreReviewDetails", "id": "rd-1", "attributes": {
        "demoAccountRequired": True, "demoAccountName": "apple-reviewer", "notes": LISTING["review-notes"]}}}}, "reviewer's secret"),
])
def test_each_hold_reports_the_app_store_uploaded_with_its_own_note_and_submits_nothing(tmp_path, over, words):
    replies = _public(**over)
    if not over:
        del replies[LATEST]
    proc, writes, legs = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    assert _submission_writes(writes) == []
    leg = _track(legs, "app-store")
    assert leg["state"] == "uploaded" and words in leg["note"], leg
    assert sl.leg_problems(leg) == [], leg


def test_absent_review_information_is_written_without_its_secret(tmp_path):
    replies = _public(**{f"/v1/appStoreVersions/{VERSION_ID}/appStoreReviewDetail": {"data": None}})
    proc, writes, legs = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    detail = _body(writes, "POST /v1/appStoreReviewDetails")["data"]
    assert detail["attributes"] == {"demoAccountRequired": True, "demoAccountName": "apple-reviewer",
                                    "notes": LISTING["review-notes"]}
    assert detail["relationships"]["appStoreVersion"]["data"]["id"] == VERSION_ID
    assert _track(legs, "app-store")["state"] == "uploaded"


def test_no_secret_reaches_any_output_or_the_legs(tmp_path):
    replies = _public()
    detail = replies[f"/v1/appStoreVersions/{VERSION_ID}/appStoreReviewDetail"]["data"]["attributes"]
    detail["notes"] = "stale notes"  # a write of the review information follows
    proc, writes, legs = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    assert any("appStoreReviewDetails" in w for w in writes)
    everything = proc.stdout + proc.stderr + json.dumps(legs) + (tmp_path / "legs.jsonl").read_text()
    assert SECRET not in everything and CONTACT not in everything


def test_an_unresolved_review_is_a_rejection_and_red(tmp_path):
    replies = _public(**{"/v1/reviewSubmissions": {"data": [
        {"type": "reviewSubmissions", "id": "rs-1", "attributes": {"state": "UNRESOLVED_ISSUES", "platform": "IOS"}}]}})
    proc, writes, legs = _run(tmp_path, replies, public=True)
    assert proc.returncode == 6, proc.stderr
    assert _submission_writes(writes) == []
    assert _track(legs, "app-store")["state"] == "rejected"


def test_a_version_already_in_review_is_read_and_nothing_is_written(tmp_path):
    replies = _public(**{f"/v1/apps/{APP}/appStoreVersions": {"data": [_version("WAITING_FOR_REVIEW")]},
                         PROBE: UNREACHABLE})
    proc, writes, legs = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    assert _public_writes(writes) == []
    assert _track(legs, "app-store")["state"] == "in-review"


def test_an_open_review_submission_is_reused(tmp_path):
    replies = _public(**{"/v1/reviewSubmissions": {"data": [
        {"type": "reviewSubmissions", "id": "rs-1", "attributes": {"state": "READY_FOR_REVIEW", "platform": "IOS"}}]},
        "/v1/reviewSubmissions/rs-1/items": {"data": []}})
    proc, writes, _ = _run(tmp_path, replies, public=True)
    assert proc.returncode == 0, proc.stderr
    assert [w.split(" ", 2)[:2] for w in _submission_writes(writes)] == [
        ["POST", "/v1/reviewSubmissionItems"], ["PATCH", "/v1/reviewSubmissions/rs-1"]]


def test_a_public_dry_run_with_no_key_passes_on_the_inputs_alone(tmp_path):
    proc, writes, legs = _run(tmp_path, None, "--dry-run", public=True)
    assert proc.returncode == 0, proc.stderr
    assert "App Store Connect was not asked" in proc.stderr
    assert writes == [] and legs == []


def test_the_public_arm_reads_the_texts_the_grammar_names():
    source = (ASC / "store-leg.swift").read_text()
    names = ", ".join(f'"{n}"' for n in ("whats-new", *sl.APP_STORE_LISTING))
    assert f"let listingNames = [{names}]" in source


def test_the_standing_answers_are_the_approved_listings():
    # The four constants of the leg, each naming its owner, equal to the approved listing.
    # Its source:
    source = (ASC / "store-leg.swift").read_text()
    approved = ROOT / "docs" / "organization" / "store-listing-fauna.md"
    if not approved.is_file():
        skip_environment("the approved listing is a private source this tree does not carry")
    listing = approved.read_text()
    section = listing.split("### App information and pricing", 1)[1].split("\n### ", 1)[0]
    assert "**Primary category:** Social Networking" in section
    assert 'let primaryCategory = "SOCIAL_NETWORKING"' in source
    assert "the app shows third-party content" in section
    assert 'let contentRights = "USES_THIRD_PARTY_CONTENT"' in source
    assert "**Price:** free" in section
    assert "let freePrice = 0.0" in source
    assert "every territory **except France**" in section
    assert 'let withheldTerritories: Set<String> = ["FRA"]' in source


def test_the_latest_reading_is_the_other_legs():
    # One registry reading for every leg's public arm: the image and label the Play and
    # Microsoft Store legs share in `_store_legs.py`, spelled once more in the Swift port.
    source = (ASC / "store-leg.swift").read_text()
    assert f'let imageRepo = "{sl.IMAGE_REPO}"' in source
    assert f'let versionLabel = "{sl.VERSION_LABEL}"' in source
