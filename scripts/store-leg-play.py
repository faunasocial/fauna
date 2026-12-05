#!/usr/bin/env python3
"""The Google Play store leg: sign the release's `storeNoPayments` bundle with
the upload key and release it on Play's internal testing track, by itself.

Owner: docs/goal/architecture/installers/store-review.md § The store legs
(where the leg runs, its credential, how far it goes, the texts, the record);
the bundle, its signing and its version code: installers/android.md.

It runs in the public repository's release workflow:

  check  --version V --aab A
      In the bundle job, which holds no credential (and again in the approved
      job): the bundle is the unsigned AAB of this tree's version, and Play's
      *What's new* text for V is present and approved for V — with
      `furthest = "public"`, the listing's three texts within Play's limits
      and its required images (icon, feature graphic, two phone screenshots)
      too. A dry run stops
      here — it performs no store act.

  sign   --aab A --out S
      A step of the approved `release` job: sign with the upload key
      (FAUNA_PLAY_UPLOAD_KEYSTORE, base64; FAUNA_PLAY_UPLOAD_KEYSTORE_PASSWORD;
      alias `fauna-upload`) by the JDK's own `jarsigner`, then read the signed
      bundle's certificate back and refuse unless its SHA-256 is the upload
      key's, recorded in installers/android.md.

  upload --version V --aab S --result store-legs.json
      A step of the approved `release` job: with the service account
      (FAUNA_PLAY_SERVICE_ACCOUNT_JSON) read the store first and converge —
      a version code the internal track already serves is success and uploads
      nothing; one Play holds anywhere else is a red (Play never takes a version
      code twice); otherwise one edit uploads the bundle, releases it on
      `internal` with the text, and commits. The track is read back, and the
      state reached — with the store's identifiers, never a secret — is added
      to the run artifact store-legs.json, which the release attempt's `stores`
      step writes into installer/store-review.toml. With `furthest = "public"`
      (installer/store-legs.toml) the public arm follows (store-review.md
      § The store legs, *Google Play's public arm*): a `production` that
      already carries the version code is recorded as Play reads it, nothing
      held or sent; otherwise, before any production edit, the two holds
      shared with the Microsoft Store leg (scripts/_store_legs.py) — the
      acceptance nest's one bounded request, then the public registry's
      `:latest` — and either failing records `production` `uploaded` with a
      note naming the wait and writes nothing to Play, green. Both passing, one
      edit writes the main store listing where it differs from Play's (the
      en-US title, short and full description, and each image type under
      installer/store-texts/play/images/<type>/, replaced whole when its
      ordered SHA-256 list differs), releases the version code on `production`
      at full rollout — which submits it, listing and build, to Google's
      review — and commits once. Every commit, the internal one included,
      asks Play for an error rather than cancelling a review in flight
      (`changesInReviewBehavior=ERROR_IF_IN_REVIEW`); an open review is a red.
      A refused production commit is a red with Play's bounded answer, and
      the internal-testing leg it reached is still written to store-legs.json;
      the re-run releases the same version code. `check` reads the listing
      only at `public`: a `testing` tree needs none of it. Google's "the caller does not have permission" answer — what the
      service account gets until Play applies the release permissions it was
      granted, which Google says may take up to 48 hours — is waited out: the
      leg tries again every PERMISSION_WAIT_S for up to PERMISSION_BUDGET_S,
      printing each try, and goes red after that naming the stores-only run
      that finishes it; any other failure is red at once. Every try is added
      to store-legs.json's `tries`, red or not (store-review.md § The store
      legs, *A refusal of permission is waited out*). Once released, the leg
      reads back with the same credential the certificates Play serves the
      version code under (`generatedapks.list`) and reports them on the
      internal-testing leg as `served_certs` — or why they stayed unread,
      which never reds the leg. At `furthest = "testing"` the proof of the
      public arm follows the internal-testing release (store-review.md § The
      store legs, *The proof of Play's public arm*): when the tree holds the
      listing and `production` does not carry the version code, a second edit
      gets the listing and the same version code on `production`, is
      validated (`edits.validate`) and deleted, never committed — through a
      view of the client that has no commit; its reading is the
      internal-testing leg's `public_arm`, a note that never reds the leg.

No third-party client: the Play Developer API over HTTPS with the token code of
scripts/_play_api.py. Stdlib, `openssl`, and the JDK's `jarsigner`/`keytool`.
"""
from __future__ import annotations

import argparse
import base64
import datetime as _dt
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import tomllib
import urllib.parse
import zipfile
from pathlib import Path

import _play_api as api
import _store_legs as legs

REPO = Path(__file__).resolve().parent.parent
CARGO = REPO / "Cargo.toml"

STORE = "play"
TEXT_KIND, = legs.LEG_TEXTS[STORE]["testing"]  # one text on every track
#: Play's release notes: one language, at most 500 characters. The text file
#: carries no language (scripts/_store_legs.py's grammar), so the leg names it.
TEXT_LANGUAGE = "en-US"
TEXT_MAX = 500
KEY_ALIAS = "fauna-upload"

ENV_ACCOUNT = "FAUNA_PLAY_SERVICE_ACCOUNT_JSON"
ENV_KEYSTORE = "FAUNA_PLAY_UPLOAD_KEYSTORE"
ENV_KEYSTORE_PASSWORD = "FAUNA_PLAY_UPLOAD_KEYSTORE_PASSWORD"

#: The upload key's certificate SHA-256, as installers/android.md § Implementation
#: status today records it (the Signing bullet and the Play signing keys bullet);
#: a pin test holds the two equal.
UPLOAD_CERT_SHA256 = ("59:E2:E7:F0:56:EE:DA:BA:79:49:3A:9C:E6:26:5E:D1:"
                      "4C:93:08:52:D8:DA:66:33:B5:C4:61:E8:84:25:85:12")

#: The main store listing the public arm sends (store-review.md § The store legs, *Google
#: Play's public arm*): the text file → Play's `Listing` field and its limit, and Play's
#: image types (`edits.images`), each with the counts Play takes — at least, at most.
LISTING_LANGUAGE = "en-US"
LISTING_FIELDS = {
    "listing-title": ("title", 30),
    "listing-short-description": ("shortDescription", 80),
    "listing-full-description": ("fullDescription", 4000),
}
assert tuple(LISTING_FIELDS) == legs.PLAY_LISTING_TEXTS
IMAGE_TYPES = ("icon", "featureGraphic", "phoneScreenshots", "sevenInchScreenshots",
               "tenInchScreenshots")
IMAGE_COUNTS = {"icon": (1, 1), "featureGraphic": (1, 1), "phoneScreenshots": (2, 8),
                "sevenInchScreenshots": (0, 8), "tenInchScreenshots": (0, 8)}
IMAGE_CONTENT_TYPES = {".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg"}
#: Every commit asks Play for an error, never the default cancel-and-resubmit, when changes
#: are already in review (`edits.commit`'s `changesInReviewBehavior`).
COMMIT_QUERY = "changesInReviewBehavior=ERROR_IF_IN_REVIEW"
IN_REVIEW_REASON = b"CHANGES_ALREADY_IN_REVIEW"
#: The app permission the listing calls need (Play Console Help, the permission table).
LISTING_PERMISSION = "Manage store presence"

#: Play's track names → the store-review record's.
TRACKS = {"internal": "internal-testing", "production": "production"}

UPLOAD_TIMEOUT_S = 900

#: The wait on Play's permission answer (store-review.md § The store legs, *A refusal
#: of permission is waited out*): a try every 5 minutes for 20 minutes. The `release`
#: job's whole limit is 60 minutes (release.yml), shared with the download publishing
#: before the Play steps and the Microsoft Store leg after them, so the wait stays
#: well inside it; a longer wait — Google allows itself up to 48 hours — is finished
#: by the stores-only run, at one approval per run.
PERMISSION_WAIT_S = 300
PERMISSION_BUDGET_S = 20 * 60
ERROR_EXCERPT = api.ERROR_EXCERPT

#: The wait on Play's generated-APK listing after the commit (it answers once Play has
#: processed the bundle): a try every 30 s for 5 minutes, inside the job's limit beside
#: the permission wait above. A list still unread is reported, never a red.
CERT_WAIT_S = 30
CERT_BUDGET_S = 5 * 60


def check_version(version: str) -> str:
    if not re.fullmatch(r"\d+\.\d+\.\d+", version or ""):
        raise legs.LegError(f"version {version!r} is not MAJOR.MINOR.PATCH")
    return version


def version_code(version: str) -> int:
    """installers/android.md § Versioning: major * 10000 + minor * 100 + patch."""
    major, minor, patch = (int(x) for x in check_version(version).split("."))
    return major * 10000 + minor * 100 + patch


def tree_version(cargo: Path = CARGO) -> str:
    data = tomllib.loads(cargo.read_text(encoding="utf-8"))
    return data["workspace"]["package"]["version"]


def _signed(aab: Path) -> bool:
    with zipfile.ZipFile(aab) as z:
        return any(re.fullmatch(r"META-INF/[^/]+\.(RSA|DSA|EC)", n) for n in z.namelist())


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


# ---- check: the inputs, no credential ----

def _image_files(kind_dir: Path) -> list[Path]:
    if not kind_dir.is_dir():
        return []
    return sorted((p for p in kind_dir.iterdir() if p.is_file() and not p.name.startswith(".")),
                  key=lambda p: p.name)


def read_listing(texts: Path, version: str) -> dict:
    """The main store listing the public arm sends (store-review.md § The store legs,
    *Google Play's public arm*): the en-US texts and each image type's files, in file-name
    order, from `<texts>/play/` — each checked against Play's limits before the store is
    touched. A LegError names what Play would not take."""
    out: dict = {"language": LISTING_LANGUAGE}
    for name, (field, limit) in LISTING_FIELDS.items():
        body = legs.read_text(STORE, name, version, texts)
        if len(body) > limit:
            raise legs.LegError(f"Play's listing {name} is {len(body)} characters, over Play's "
                                f"{limit}; the leg never shortens a text")
        out[field] = body
    images: dict[str, list[Path]] = {}
    for kind in IMAGE_TYPES:
        files = _image_files(texts / STORE / "images" / kind)
        for f in files:
            if f.suffix.lower() not in IMAGE_CONTENT_TYPES:
                raise legs.LegError(f"{STORE}/images/{kind}/{f.name}: not a PNG or JPEG image")
        least, most = IMAGE_COUNTS[kind]
        if not least <= len(files) <= most:
            raise legs.LegError(f"Play's {kind} needs at least {least} and at most {most} "
                                f"image(s) under {STORE}/images/{kind}/; the tree holds {len(files)}")
        images[kind] = files
    out["images"] = images
    return out


def check(version: str, aab: Path, *, texts: Path = legs.TEXTS, cargo: Path | None = CARGO,
          want_signed: bool = False, settings: Path = legs.SETTINGS) -> dict:
    """`cargo` None skips the tree's version (the approved job, which checks the
    version code Play reads from the bundle instead). With `furthest = "public"` the
    listing is an input too (`listing`); a `testing` run reads none of it."""
    check_version(version)
    found = version if cargo is None else tree_version(cargo)
    if found != version:
        raise legs.LegError(f"this tree's version is {found}, not {version}: the bundle "
                            "is built from the version's own commit")
    if not aab.is_file():
        raise legs.LegError(f"no bundle at {aab}")
    try:
        with zipfile.ZipFile(aab) as z:
            if "base/manifest/AndroidManifest.xml" not in z.namelist():
                raise legs.LegError(f"{aab} is not an Android App Bundle (no base manifest)")
    except zipfile.BadZipFile:
        raise legs.LegError(f"{aab} is not a zip archive") from None
    if _signed(aab) != want_signed:
        raise legs.LegError(f"{aab} is {'signed' if not want_signed else 'unsigned'}: the "
                            "bundle job builds it unsigned and only the approved job signs it")
    text = legs.read_text(STORE, TEXT_KIND, version, texts)
    if len(text) > TEXT_MAX:
        raise legs.LegError(f"Play's {TEXT_KIND} text is {len(text)} characters, over Play's "
                            f"{TEXT_MAX}; the leg never shortens a text")
    out = {"language": TEXT_LANGUAGE, "text": text}
    if legs.furthest(STORE, settings) == "public":
        out["listing"] = read_listing(texts, version)
    return out


# ---- sign: the upload key, in the approved job ----

def _need_env(name: str) -> str:
    value = os.environ.get(name, "")
    if not value.strip():
        raise legs.LegError(f"no credential: {name} is not set — it rests only in the "
                            "public repository's `release` Environment")
    return value


def cert_sha256(signed: Path) -> str:
    """The signer certificate's SHA-256, read back by `keytool -printcert -jarfile`."""
    proc = subprocess.run(["keytool", "-printcert", "-jarfile", str(signed)],
                          capture_output=True, text=True)
    found = set(re.findall(r"SHA256:\s*([0-9A-F:]{95})", proc.stdout))
    if proc.returncode != 0 or len(found) != 1:
        raise legs.LegError(f"could not read one signer certificate back from {signed}")
    return found.pop()


def sign(aab: Path, out: Path) -> str:
    keystore_b64 = _need_env(ENV_KEYSTORE)
    _need_env(ENV_KEYSTORE_PASSWORD)
    if _signed(aab):
        raise legs.LegError(f"{aab} is already signed: the bundle job builds it unsigned")
    try:
        keystore = base64.b64decode("".join(keystore_b64.split()), validate=True)
    except ValueError:
        raise legs.LegError(f"{ENV_KEYSTORE} is not base64") from None
    with tempfile.TemporaryDirectory(prefix="store-leg-play-") as d:
        ks = Path(d) / "upload.jks"
        fd = os.open(ks, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "wb") as f:
            f.write(keystore)
        # The password reaches jarsigner through the environment, never argv.
        proc = subprocess.run(
            ["jarsigner", "-keystore", str(ks), "-storetype", "PKCS12",
             "-storepass:env", ENV_KEYSTORE_PASSWORD,
             "-sigalg", "SHA256withRSA", "-digestalg", "SHA-256",
             "-signedjar", str(out), str(aab), KEY_ALIAS],
            capture_output=True, text=True)
    if proc.returncode != 0:
        raise legs.LegError("jarsigner refused to sign the bundle with the upload key "
                            "(wrong keystore, password or alias)")
    got = cert_sha256(out)
    if got != UPLOAD_CERT_SHA256:
        out.unlink(missing_ok=True)
        raise legs.LegError(f"the signed bundle's certificate is {got}, not the upload "
                            f"key's {UPLOAD_CERT_SHA256}: refused before any upload")
    return got


# ---- upload: the Play Developer API, converging ----

class Play:
    """The handful of edit calls the leg makes; every reply's text is data."""

    def __init__(self, token: str, package: str):
        self.auth = {"Authorization": f"Bearer {token}"}
        self.base = f"{api.API}/applications/{urllib.parse.quote(package)}"
        self.upload_base = f"{api.UPLOAD_API}/applications/{urllib.parse.quote(package)}"

    def _json(self, method: str, url: str, what: str, body: dict | None = None) -> dict:
        headers = dict(self.auth)
        data = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(body).encode()
        status, reply = api.http(method, url, headers, data)
        raw = api._check(status, reply, what)
        return json.loads(raw) if raw.strip() else {}

    def insert_edit(self) -> str:
        edit = self._json("POST", f"{self.base}/edits", "edits.insert", {})
        if not edit.get("id"):
            raise legs.LegError("edits.insert: the reply carried no edit id")
        return edit["id"]

    def delete_edit(self, edit: str) -> None:
        self._json("DELETE", f"{self.base}/edits/{edit}", "edits.delete")

    def track(self, edit: str, track: str) -> dict:
        return self._json("GET", f"{self.base}/edits/{edit}/tracks/{track}", f"tracks.get {track}")

    def bundles(self, edit: str) -> list[dict]:
        return self._json("GET", f"{self.base}/edits/{edit}/bundles", "bundles.list").get("bundles") or []

    def upload_bundle(self, edit: str, aab: Path) -> dict:
        headers = dict(self.auth)
        headers["Content-Type"] = "application/octet-stream"
        status, reply = api.http("POST", f"{self.upload_base}/edits/{edit}/bundles?uploadType=media",
                                 headers, aab.read_bytes(), timeout=UPLOAD_TIMEOUT_S)
        return json.loads(api._check(status, reply, "bundles.upload"))

    def update_track(self, edit: str, track: str, release: dict) -> dict:
        return self._json("PUT", f"{self.base}/edits/{edit}/tracks/{track}", f"tracks.update {track}",
                          {"track": track, "releases": [release]})

    def _listing_url(self, edit: str, kind: str = "", upload: bool = False) -> str:
        base = self.upload_base if upload else self.base
        return f"{base}/edits/{edit}/listings/{LISTING_LANGUAGE}" + (f"/{kind}" if kind else "")

    def listing(self, edit: str) -> dict:
        return self._json("GET", self._listing_url(edit), "listings.get")

    def update_listing(self, edit: str, listing: dict) -> dict:
        return self._json("PUT", self._listing_url(edit), "listings.update", listing)

    def images(self, edit: str, kind: str) -> list[dict]:
        return self._json("GET", self._listing_url(edit, kind), f"images.list {kind}").get("images") or []

    def delete_images(self, edit: str, kind: str) -> None:
        self._json("DELETE", self._listing_url(edit, kind), f"images.deleteall {kind}")

    def upload_image(self, edit: str, kind: str, path: Path) -> dict:
        headers = dict(self.auth)
        headers["Content-Type"] = IMAGE_CONTENT_TYPES[path.suffix.lower()]
        status, reply = api.http("POST", self._listing_url(edit, kind, upload=True) + "?uploadType=media",
                                 headers, path.read_bytes(), timeout=UPLOAD_TIMEOUT_S)
        return json.loads(api._check(status, reply, f"images.upload {kind}")).get("image") or {}

    def commit(self, edit: str) -> dict:
        """Commit, asking Play for an error rather than cancelling a review in flight;
        Play's in-review answer is a red naming that review."""
        status, reply = api.http("POST", f"{self.base}/edits/{edit}:commit?{COMMIT_QUERY}",
                                 dict(self.auth), None)
        if not 200 <= status < 300 and IN_REVIEW_REASON in reply:
            raise legs.LegError(
                "edits.commit: Play holds changes of this app in review, and the leg never "
                "cancels a review: nothing was committed. Re-run the store legs once Google has "
                "answered that review (store-review.md § The store legs, *Google Play's public arm*)")
        raw = api._check(status, reply, "edits.commit")
        return json.loads(raw) if raw.strip() else {}

    def validate(self, edit: str) -> dict:
        """`edits.validate`: whether the edit could be committed, nothing applied; an empty
        body and no parameter."""
        return self._json("POST", f"{self.base}/edits/{edit}:validate", "edits.validate", {})


class NoCommitPlay:
    """The proof's view of the client (store-review.md § The store legs, *The proof of
    Play's public arm*): the edit's insert and delete, the track read and update, the
    listing and image calls and the validation — and no commit, so the proof's path
    cannot apply anything."""

    def __init__(self, play: Play):
        for name in ("insert_edit", "delete_edit", "track", "update_track", "listing",
                     "update_listing", "images", "delete_images", "upload_image", "validate"):
            setattr(self, name, getattr(play, name))


def serving(track: dict, code: int) -> bool:
    """Whether a completed (fully rolled out) release of the track carries `code`."""
    return any(r.get("status") == "completed" and str(code) in (r.get("versionCodes") or [])
               for r in track.get("releases") or [])


def anywhere(track: dict, code: int) -> bool:
    return any(str(code) in (r.get("versionCodes") or []) for r in track.get("releases") or [])


def _release(version: str, code: int, text: dict) -> dict:
    return {"name": version, "versionCodes": [str(code)], "status": "completed",
            "releaseNotes": [{"language": text["language"], "text": text["text"]}]}


def _leg(version: str, code: int, track: str, state: str, read: _dt.datetime,
         ids: dict[str, str], note: str = "") -> dict:
    """One leg in store-legs.json's grammar (scripts/_store_legs.py)."""
    stamp = read.astimezone(_dt.timezone.utc).strftime("%Y-%m-%dT%H:%MZ")
    leg = {"store": STORE, "version": version, "build": str(code), "track": TRACKS[track],
           "state": state, "read": stamp, "ids": dict(ids), "note": note}
    bad = legs.leg_problems(leg)
    if bad:
        raise legs.LegError("the leg is refused: " + "; ".join(bad))
    return leg


def _printable(value: str, limit: int = 40) -> str:
    """A value the registry sent, as data: its version characters alone, bounded."""
    return re.sub(r"[^0-9A-Za-z.+-]", "?", str(value))[:limit] or "nothing"


def converge(play: Play, *, version: str, aab: Path, text: dict, furthest: str,
             now=lambda: _dt.datetime.now(_dt.timezone.utc), nest_answers=None,
             latest_serves=None) -> list[dict]:
    """Bring Play to the state `furthest` asks for; return the results reached.

    `nest_answers()` (whether the acceptance nest answers) and `latest_serves()` (the
    version the public registry's `:latest` serves) are the two holds of the public arm,
    read only when it would open a production edit. A failure of the public arm leaves
    the internal-testing leg on the exception as `.legs`, so it still reaches the record."""
    code = version_code(version)
    internal_leg, production = _internal(play, version=version, code=code, aab=aab, text=text,
                                         furthest=furthest, now=now)
    results = [internal_leg]
    if furthest != "public":
        reading = prove_public_arm(NoCommitPlay(play), version=version, code=code, text=text,
                                   production=production)
        print(f"store-leg-play: the proof of the public arm — {_reading_line(reading)}")
        internal_leg["public_arm"] = reading
        bad = legs.public_arm_problems(reading)
        if bad:  # a note the grammar would refuse is replaced, never a red
            internal_leg["public_arm"] = {"unread": "the reading broke the grammar: "
                                          + "; ".join(bad)[:legs.NOTE_MAX - 40]}
        return results
    try:
        results.append(_public(play, version=version, code=code, text=text,
                               production=production, now=now, nest_answers=nest_answers,
                               latest_serves=latest_serves))
    except (legs.LegError, api.PlayError) as e:
        e.legs = list(results)  # type: ignore[attr-defined]
        raise
    return results


def _internal(play: Play, *, version: str, code: int, aab: Path, text: dict, furthest: str,
              now) -> tuple[dict, dict]:
    """The internal-testing release, converging, and its read-back; returns the leg and
    the `production` track as the read-back edit read it (None below `public`)."""
    edit = play.insert_edit()
    committed = False
    ids: dict[str, str] = {}
    try:
        internal = play.track(edit, "internal")
        if serving(internal, code):
            print(f"store-leg-play: internal testing already serves {code}; nothing uploaded")
        else:
            held = [b for b in play.bundles(edit) if b.get("versionCode") == code]
            if held or anywhere(internal, code):
                raise legs.LegError(
                    f"Play already holds version code {code} outside a serving internal "
                    "release: an upload spends its code, so this version ships at the next "
                    "patch (product-version.md § Reships)")
            uploaded = play.upload_bundle(edit, aab)
            if uploaded.get("versionCode") != code:
                raise legs.LegError(f"Play read version code {uploaded.get('versionCode')} "
                                    f"from the bundle, not {code}: the edit is abandoned")
            if uploaded.get("sha256") and uploaded["sha256"].lower() != sha256_file(aab):
                raise legs.LegError("Play's SHA-256 of the uploaded bundle is not the "
                                    "signed bundle's: the edit is abandoned")
            play.update_track(edit, "internal", _release(version, code, text))
            play.commit(edit)
            committed = True
            ids["edit"] = edit
            print(f"store-leg-play: uploaded {code} and released it on internal testing")
    finally:
        if not committed:
            play.delete_edit(edit)

    # Read the track back from the store: the state recorded is the store's reading.
    edit = play.insert_edit()
    try:
        internal = play.track(edit, "internal")
        read_at = now()
        if not serving(internal, code):
            raise legs.LegError(f"internal testing does not serve {code} after the commit")
        leg = _leg(version, code, "internal", "serving", read_at, ids)
        wants_production = furthest == "public" or bool(text.get("listing"))
        production = play.track(edit, "production") if wants_production else None
    finally:
        play.delete_edit(edit)
    return leg, production


def _public(play: Play, *, version: str, code: int, text: dict, production: dict, now,
            nest_answers, latest_serves) -> dict:
    """furthest = "public": the same version code on production, which Google reviews —
    after the two holds, with the main store listing in the same edit and one commit."""
    if anywhere(production, code):
        # Already released there: recorded as the store reads it; nothing held or sent.
        return _leg(version, code, "production",
                    "serving" if serving(production, code) else "in-review", now(), {})
    if nest_answers is None or latest_serves is None:
        raise legs.LegError("the public arm was given no reading of its two holds")
    if not nest_answers():
        print("store-leg-play: WAITING — the acceptance nest does not answer from here; "
              "nothing was sent to production; re-run this job once it answers")
        return _leg(version, code, "production", "uploaded", now(), {},
                    "Not released on production: the acceptance nest a reviewer signs in to does "
                    "not answer from here, so nothing was sent to Play. Re-run this job once it "
                    "answers (its firewall lifted).")
    served = latest_serves()
    if served != version:
        print(f"store-leg-play: WAITING — :latest serves {_printable(served)}, not {version}; "
              "nothing was sent to production; the stores-only dispatch after the promote sends it")
        return _leg(version, code, "production", "uploaded", now(), {},
                    f"Not released on production: :latest serves {_printable(served)}, not this "
                    "version yet. The stores-only re-run after the promote releases it.")
    listing = text.get("listing")
    if not listing:
        raise legs.LegError("the public arm was given no listing: check reads it at furthest = public")
    edit = play.insert_edit()
    committed = False
    try:
        _write_listing(play, edit, listing)
        play.update_track(edit, "production", _release(version, code, text))
        play.commit(edit)
        committed = True
        print(f"store-leg-play: released {code} on production with the listing; Google reviews it")
        return _leg(version, code, "production", "in-review", now(), {"edit": edit})
    finally:
        if not committed:
            play.delete_edit(edit)


def _write_listing(play, edit: str, listing: dict) -> bool:
    """The main store listing into `edit`, read first and written only where it differs:
    the texts by equality, each image type by its ordered SHA-256 list (else cleared and
    uploaded whole, each upload's SHA-256 checked). Returns whether anything differed."""
    wrote = False
    held = play.listing(edit)
    fields = [field for field, _ in LISTING_FIELDS.values()]
    if any(held.get(f) != listing[f] for f in fields):
        body = {"language": LISTING_LANGUAGE, **{f: listing[f] for f in fields}}
        if held.get("video"):
            body["video"] = held["video"]
        play.update_listing(edit, body)
        wrote = True
        print("store-leg-play: the listing's texts differ from Play's; written")
    for kind in IMAGE_TYPES:
        files = listing["images"].get(kind, [])
        want = [sha256_file(f) for f in files]
        have = [str(i.get("sha256", "")).lower() for i in play.images(edit, kind)]
        if have == want:
            continue
        if have:
            play.delete_images(edit, kind)
        for f, digest in zip(files, want):
            got = play.upload_image(edit, kind, f)
            if str(got.get("sha256", "")).lower() != digest:
                raise legs.LegError(f"Play's SHA-256 of the uploaded {kind} image {f.name} is not "
                                    "the file's: the edit is abandoned")
        wrote = True
        print(f"store-leg-play: {kind} differs from Play's; replaced with {len(files)} image(s)")
    return wrote


# ---- the proof of the public arm: a production edit validated, never committed ----

class _Unread(Exception):
    """The proof could not finish its reading (a transport failure, an edit not opened)."""


def _bounded(e: object) -> str:
    """An answer as a reading carries it: one line, no address, at most NOTE_MAX."""
    text = legs._ADDRESS.sub("[an address]", " ".join(str(e).split()))
    return text[:legs.NOTE_MAX] or "no answer text"


def _reading_line(reading: dict) -> str:
    if "unread" in reading:
        return f"unread: {reading['unread']}"
    return "; ".join(f"{part} " + (v if isinstance(v, str) else f"refused: {v['refused']}")
                     for part, v in reading.items())


def prove_public_arm(play: NoCommitPlay, *, version: str, code: int, text: dict,
                     production: dict | None) -> dict:
    """The proof of Play's public arm at a `testing` run (store-review.md § The store
    legs, *The proof of Play's public arm*), handed a client view with no commit: a second
    edit gets the listing (read first, written only on a difference) and the version code
    on `production`, is validated, and is deleted on every path. Returns the reading —
    `{"unread": why}` or `{"listing": …, "validation": …}`; never raises."""
    listing = text.get("listing")
    if not listing:
        why = text.get("listing_unread") or "the leg was given no listing"
        return {"unread": _bounded(f"no proof: the tree holds no listing the public arm "
                                   f"requires ({why})")}
    if production is None:
        return {"unread": "no proof: the production track was not read"}
    if anywhere(production, code):
        return {"unread": f"no proof: production already carries version code {code}"}
    try:
        edit = play.insert_edit()
    except (legs.LegError, api.PlayError, OSError) as e:
        return {"unread": _bounded(f"no proof: the edit was not opened ({e})")}
    try:
        try:
            listing_reading = "passed" if _write_listing(play, edit, listing) else "equal"
        except (legs.LegError, api.PlayError) as e:
            # A permission refusal included: recorded, never waited out; the listing is
            # left out and the track and the validation still go on.
            listing_reading = {"refused": _bounded(e)}
        except OSError as e:
            raise _Unread(f"the listing calls failed in transport ({e})") from None
        try:
            play.update_track(edit, "production", _release(version, code, text))
            play.validate(edit)
            validation = "passed"
        except (legs.LegError, api.PlayError) as e:
            validation = {"refused": _bounded(e)}
        except OSError as e:
            raise _Unread(f"the validation failed in transport ({e})") from None
        return {"listing": listing_reading, "validation": validation}
    except _Unread as e:
        return {"unread": _bounded(f"no proof: {e}")}
    finally:
        try:
            play.delete_edit(edit)
        except (legs.LegError, api.PlayError, OSError) as e:
            # Never committed, so nothing applied; Play drops the edit at its expiry.
            print(f"store-leg-play: the proof's edit {edit} was not deleted ({_bounded(e)}); "
                  "never committed, it expires by itself")


def _minute(at: _dt.datetime) -> str:
    return at.astimezone(_dt.timezone.utc).strftime("%Y-%m-%dT%H:%MZ")


# The clock, the sleep and the wall clock of the wait — module names, so a test moves them.
_clock = time.monotonic
_sleep = time.sleep


def _now() -> _dt.datetime:
    return _dt.datetime.now(_dt.timezone.utc)


def converge_patiently(play: Play, *, version: str, aab: Path, text: dict, furthest: str,
                       tries: list[dict], clock=None, sleep=None, now=None, nest_answers=None,
                       latest_serves=None) -> list[dict]:
    """`converge`, with Play's permission answer waited out: each try is appended to
    `tries` in store-legs.json's grammar, and printed. `converge` reads the store first
    and leaves no edit open, so a try after a refusal is safe. A red carries the legs
    reached before it (`.legs`), as `converge`'s does."""
    clock, sleep, now = clock or _clock, sleep or _sleep, now or _now
    start = clock()
    while True:
        at = _minute(now())
        try:
            results = converge(play, version=version, aab=aab, text=text, furthest=furthest,
                               now=now, nest_answers=nest_answers, latest_serves=latest_serves)
        except api.PlayPermissionError as e:
            n = len(tries) + 1
            waited = clock() - start
            tries.append({"store": STORE, "at": at, "outcome": "refused-permission",
                          "note": str(e)[:legs.NOTE_MAX]})
            if waited + PERMISSION_WAIT_S > PERMISSION_BUDGET_S:
                which = ""
                if str(e).startswith(("listings.", "images.")):
                    which = (f" The listing calls need the app permission {LISTING_PERMISSION}, "
                             "ticked once for the leg's service account on the Fauna app "
                             "(store-review.md § The store legs, *Google Play's public arm*).")
                red = legs.LegError(
                    f"Play still refuses the service account permission after {n} tries over "
                    f"{int(waited // 60)} minutes ({e}).{which} Google may take up to 48 hours to "
                    "apply a permission granted in the Play Console: once it has, finish the "
                    "store legs with a stores-only run — release.yml dispatched at this tag "
                    "with stores_commit set to the commit the version records "
                    "(installers/store-review.md § The store legs)")
                red.legs = getattr(e, "legs", [])  # type: ignore[attr-defined]
                raise red from None
            print(f"store-leg-play: try {n}: Play refused permission ({e}); "
                  f"trying again in {PERMISSION_WAIT_S // 60} minutes")
            sleep(PERMISSION_WAIT_S)
            continue
        except (legs.LegError, api.PlayError) as e:
            tries.append({"store": STORE, "at": at, "outcome": "red",
                          "note": str(e)[:legs.NOTE_MAX]})
            raise
        tries.append({"store": STORE, "at": at, "outcome": "done", "note": ""})
        if len(tries) > 1:
            print(f"store-leg-play: try {len(tries)}: done")
        return results


def read_served_certs(token: str, package: str, code: int, *, clock=None,
                      sleep=None) -> dict:
    """The certificates Play serves the version code's APKs under, read back with the
    release credential (`generatedapks.list`) → the leg's `served_certs`: `{"sha256":
    [...]}`, or `{"unread": "<why>"}`. Play may need minutes after the commit before the
    listing answers, so a failed read is tried again every CERT_WAIT_S for up to
    CERT_BUDGET_S; a refusal of permission is not waited on (the release account may
    lack the one permission this read needs — found at the first live run). Never
    raises: the upload's verdict stays what it was (store-review.md § The store legs,
    *The record*)."""
    clock, sleep = clock or _clock, sleep or _sleep
    start = clock()
    while True:
        try:
            certs = api.served_certificates(api.list_generated(token, package, code))
        except api.PlayPermissionError as e:
            return {"unread": f"refused permission: {e}"[:legs.NOTE_MAX]}
        except (api.PlayError, ValueError) as e:
            if clock() - start + CERT_WAIT_S > CERT_BUDGET_S:
                return {"unread": f"no answer after {int((clock() - start) // 60)} "
                                  f"minutes: {e}"[:legs.NOTE_MAX]}
            print(f"store-leg-play: Play's served certificates not readable yet ({e}); "
                  f"trying again in {CERT_WAIT_S} s")
            sleep(CERT_WAIT_S)
            continue
        bad = [c for c in certs if legs.served_certs_problems({"sha256": [c]})]
        if bad:
            return {"unread": f"Play listed a certificate hash in an unknown form: "
                              f"{bad[0]}"[:legs.NOTE_MAX]}
        return {"sha256": certs}


def upload(version: str, aab: Path, result_path: Path, *, texts: Path = legs.TEXTS,
           settings: Path = legs.SETTINGS) -> list[dict]:
    # Every input is checked before the store is touched.
    text = check(version, aab, texts=texts, cargo=None, want_signed=True, settings=settings)
    how_far = legs.furthest(STORE, settings)
    if how_far != "public":
        # The proof of the public arm reads the listing at a `testing` run too; a tree
        # without it, or with one Play would not take, is the reading's `unread`, never a red.
        try:
            text["listing"] = read_listing(texts, version)
        except legs.LegError as e:
            text["listing_unread"] = str(e)
    cred = api.parse_credential(_need_env(ENV_ACCOUNT), ENV_ACCOUNT)
    token, _ = api.access_token(cred)
    tries: list[dict] = []
    package = api.package_name()

    def transport(method, url, headers, body):
        # The holds' HTTP seam: Play's own, the acceptance nest's request bounded tighter.
        return api.http(method, url, headers, body,
                        timeout=legs.PROBE_TIMEOUT_S if url == legs.ACCEPTANCE_PROBE else 120)

    red: Exception | None = None
    try:
        results = converge_patiently(
            Play(token, package), version=version, aab=aab, text=text, furthest=how_far,
            tries=tries, nest_answers=lambda: legs.acceptance_nest_answers(transport),
            latest_serves=lambda: legs.latest_version(transport))
    except (legs.LegError, api.PlayError) as e:
        # A red of the public arm keeps the internal-testing leg it reached: recorded below,
        # then the red stands (store-review.md § The store legs, *Google Play's public arm*).
        results = getattr(e, "legs", None) or []
        if not results:
            raise
        red = e
    finally:
        legs.add_tries(result_path, tries)
    # The certificates Play serves the bundle under, on the internal-testing leg: the
    # source of the official-apps list's Play signing pin (release-integrity.md).
    served = read_served_certs(token, package, version_code(version))
    if "sha256" in served:
        print(f"store-leg-play: Play serves {version_code(version)} under "
              + ", ".join(served["sha256"]))
    else:
        print(f"store-leg-play: served certificates unread — {served['unread']}")
    for r in results:
        if r["track"] == TRACKS["internal"]:
            r["served_certs"] = served
    for r in results:
        legs.add_leg(result_path, r)
    if red is not None:
        raise red
    return results


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="store-leg-play", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("check", help="the inputs, no credential (a dry run stops here)")
    c.add_argument("--version", required=True)
    c.add_argument("--aab", type=Path, required=True)
    c.add_argument("--tree", type=Path, default=REPO,
                   help="the checkout the bundle was built from (a stores-only run builds "
                        "the recorded commit beside the workflow's own tree)")
    s = sub.add_parser("sign", help="sign with the upload key and verify its certificate")
    s.add_argument("--aab", type=Path, required=True)
    s.add_argument("--out", type=Path, required=True)
    u = sub.add_parser("upload", help="release on internal testing, converging")
    u.add_argument("--version", required=True)
    u.add_argument("--aab", type=Path, required=True)
    u.add_argument("--result", type=Path, required=True)
    args = ap.parse_args(argv)
    try:
        if args.cmd == "check":
            check(args.version, args.aab, cargo=args.tree / "Cargo.toml")
            print(f"store-leg-play: inputs for {args.version} pass "
                  f"(unsigned bundle, version code {version_code(args.version)}, text approved)")
        elif args.cmd == "sign":
            got = sign(args.aab, args.out)
            print(f"store-leg-play: signed with the upload key {got}")
        else:
            for r in upload(args.version, args.aab, args.result):
                print(f"store-leg-play: {r['track']} {r['state']} {r['version']} ({r['build']})")
        return 0
    except (legs.LegError, api.PlayError) as e:
        print(f"store-leg-play: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
