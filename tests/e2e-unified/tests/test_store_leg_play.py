"""tier_1: the Google Play store leg (scripts/store-leg-play.py) with the Play
Developer API faked — every refusal it owes, the converging edit, the result it
hands the release attempt, and the upload key's pin.

Owner: docs/goal/architecture/installers/store-review.md § The store legs.
No network: the one HTTP seam (scripts/_play_api.py `http`) is replaced.
"""
from __future__ import annotations

import datetime as _dt
import importlib.util
import json
import re
import sys
import zipfile
from pathlib import Path

import pytest

pytestmark = pytest.mark.tier_1

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "scripts"))

import _play_api as api  # noqa: E402
import _store_legs as legs  # noqa: E402

_spec = importlib.util.spec_from_file_location("store_leg_play", REPO / "scripts" / "store-leg-play.py")
leg = importlib.util.module_from_spec(_spec)
sys.modules["store_leg_play"] = leg
_spec.loader.exec_module(leg)

VERSION = "0.1.6"
CODE = 106
NOW = _dt.datetime(2026, 11, 12, 9, 0, tzinfo=_dt.timezone.utc)

#: Two signing keys, as Play may serve them (its classic and its quantum-safe
#: certificate), in the listing's two hash forms: bare lower-case hex and base64.
CERT_A = ":".join(["0A"] * 32)
CERT_B = ":".join(["F1"] * 32)
_TWO_KEYS = {"generatedApks": [
    {"certificateSha256Hash": CERT_B.replace(":", "").lower(),
     "generatedUniversalApk": {"downloadId": "u-b"}},
    {"certificateSha256Hash": __import__("base64").b64encode(
        bytes.fromhex(CERT_A.replace(":", ""))).decode(),
     "generatedUniversalApk": {"downloadId": "u-a"}},
]}


def _aab(path: Path, signed: bool) -> Path:
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("base/manifest/AndroidManifest.xml", b"\x0a\x00")
        z.writestr("base/dex/classes.dex", b"dex")
        if signed:
            z.writestr("META-INF/FAUNA-UP.RSA", b"sig")
    return path


def _texts(root: Path, version: str = VERSION, text: str = "Fixes and polish.") -> Path:
    """installer/store-texts in scripts/_store_legs.py's grammar."""
    d = root / "play"
    d.mkdir(parents=True)
    (d / "whats-new.txt").write_text(f"Version: {version}\n\n{text}\n", encoding="utf-8")
    return root


def _cargo(path: Path, version: str = VERSION) -> Path:
    path.write_text(f'[workspace.package]\nversion = "{version}"\n', encoding="utf-8")
    return path


def _settings(path: Path, play: str = "testing") -> Path:
    # `public` carries the word its one writer records beside it (store-review.md § The
    # store legs, A store's first public release).
    word = 'word = "2026-12-03"\n' if play == "public" else ""
    path.write_text(f'[play]\nfurthest = "{play}"\n{word}[app-store]\nfurthest = "testing"\n'
                    '[microsoft-store]\nfurthest = "testing"\n', encoding="utf-8")
    return path


# ---- the fake store ----

class FakePlay:
    """An in-memory Play: tracks, bundles, edits; records every call."""

    def __init__(self, internal=None, bundles=None, production=None, read_code=CODE,
                 store_listing=None, images=None, nest=200, latest=VERSION, commit_answer=None,
                 validate_answer=None):
        self.tracks = {"internal": internal or [], "production": production or []}
        self.bundles = list(bundles or [])
        self.calls: list[tuple[str, str]] = []
        self.pending: dict[str, dict] = {}
        self.read_code = read_code
        self.n = 0
        #: The main store listing's en-US texts and the images of each type, as Play holds them.
        self.store_listing = dict(store_listing or {"language": "en-US", "title": "Old",
                                                    "shortDescription": "old", "fullDescription": "old"})
        self.images = {t: list(v) for t, v in (images or {}).items()}
        #: The acceptance nest's answer (a status, or an exception), and the version :latest serves.
        self.nest, self.latest = nest, latest
        #: Each commit's query string, in order; `commit_answer(eid, edit)` may refuse one.
        self.commit_queries: list[str] = []
        self.commit_answer = commit_answer
        #: Each validated edit, in order; `validate_answer(eid, edit)` may refuse one
        #: (a (status, body) pair) or raise (a transport failure).
        self.validated: list[dict] = []
        self.validate_answer = validate_answer
        #: What `generatedapks.list` answers: each entry is consumed per call, the last
        #: one repeats — a (status, body) pair. Default: the two keys, at once.
        self.listing = [(200, json.dumps(_TWO_KEYS).encode())]

    def __call__(self, method, url, headers, data=None, timeout=120):
        if url == legs.ACCEPTANCE_PROBE:
            self.calls.append((method, "probe"))
            assert "Authorization" not in headers, "the probe is unauthenticated"
            if isinstance(self.nest, Exception):
                raise self.nest
            return self.nest, b"{}"
        if url.startswith("https://ghcr.io/"):
            self.calls.append((method, "registry"))
            p = url.split("?")[0]
            if p.endswith("/token"):
                return 200, b'{"token":"anon"}'
            if p.endswith("/manifests/latest"):
                return 200, b'{"config":{"digest":"sha256:cfg"}}'
            if p.endswith("/blobs/sha256:cfg"):
                return 200, json.dumps({"config": {"Labels": {
                    "org.opencontainers.image.version": self.latest}}}).encode()
            return 404, b"{}"
        path = url.split("/applications/social.fauna.fauna", 1)[1]
        self.calls.append((method, path))
        assert headers["Authorization"] == "Bearer tok"
        if method == "GET" and path == f"/generatedApks/{CODE}":
            return self.listing.pop(0) if len(self.listing) > 1 else self.listing[0]
        if method == "POST" and path == "/edits":
            self.n += 1
            eid = f"e{self.n}"
            self.pending[eid] = {"tracks": {}, "bundles": []}
            return 200, json.dumps({"id": eid}).encode()
        m = re.fullmatch(r"/edits/(e\d+)(.*)", path)
        eid, rest = m.group(1), m.group(2)
        if method == "DELETE" and rest == "":
            self.pending.pop(eid)
            return 204, b""
        if method == "GET" and rest.startswith("/tracks/"):
            t = rest.split("/")[-1]
            return 200, json.dumps({"track": t, "releases": self.tracks[t]}).encode()
        if method == "GET" and rest == "/bundles":
            return 200, json.dumps({"bundles": self.bundles}).encode()
        if method == "POST" and rest.startswith("/bundles?uploadType=media"):
            assert "/upload/androidpublisher/v3/" in url
            b = {"versionCode": self.read_code, "sha256": __import__("hashlib").sha256(data).hexdigest()}
            self.pending[eid]["bundles"].append(b)
            return 200, json.dumps(b).encode()
        if method == "PUT" and rest.startswith("/tracks/"):
            body = json.loads(data)
            self.pending[eid]["tracks"][body["track"]] = body["releases"]
            return 200, json.dumps(body).encode()
        if rest.startswith("/listings/en-US"):
            return self._listing_call(method, eid, rest, url, headers, data)
        if method == "POST" and rest == ":validate":
            assert json.loads(data) == {}, "edits.validate takes an empty body"
            self.validated.append({"edit": eid, **self.pending[eid]})
            if self.validate_answer is not None:
                refused = self.validate_answer(eid, self.pending[eid])
                if refused is not None:
                    return refused
            return 200, json.dumps({"id": eid}).encode()
        if method == "POST" and rest.startswith(":commit"):
            self.commit_queries.append(rest.partition("?")[2])
            if self.commit_answer is not None:
                refused = self.commit_answer(eid, self.pending[eid])
                if refused is not None:
                    return refused
            e = self.pending.pop(eid)
            self.bundles += e["bundles"]
            self.tracks.update(e["tracks"])
            if "listing" in e:
                self.store_listing = e["listing"]
            self.images.update(e.get("images", {}))
            return 200, json.dumps({"id": eid}).encode()
        raise AssertionError(f"unexpected call {method} {path}")

    def _listing_call(self, method, eid, rest, url, headers, data):
        e = self.pending[eid]
        kind = rest.split("?")[0][len("/listings/en-US"):].strip("/")
        if not kind:
            if method == "GET":
                return 200, json.dumps(e.get("listing", self.store_listing)).encode()
            if method == "PUT":
                e["listing"] = json.loads(data)
                return 200, data
        else:
            held = e.setdefault("images", {}).get(kind, self.images.get(kind, []))
            if method == "GET":
                return 200, json.dumps({"images": held} if held else {}).encode()
            if method == "DELETE":
                e["images"][kind] = []
                return 200, json.dumps({"deleted": held}).encode()
            if method == "POST" and "uploadType=media" in rest:
                assert "/upload/androidpublisher/v3/" in url
                assert headers["Content-Type"].startswith("image/")
                img = {"id": f"i{len(held) + 1}",
                       "sha256": __import__("hashlib").sha256(data).hexdigest()}
                e["images"][kind] = held + [img]
                return 200, json.dumps({"image": img}).encode()
        raise AssertionError(f"unexpected listing call {method} {rest}")

    def acts(self):
        return [c for c in self.calls if c[0] in ("PUT",) or "uploadType" in c[1] or ":commit" in c[1]
                or (c[0] == "DELETE" and "/listings/" in c[1])]

    def listing_acts(self):
        return [c for c in self.calls if "/listings/" in c[1] and c[0] != "GET"]


@pytest.fixture
def fake(monkeypatch):
    def install(**kw):
        f = FakePlay(**kw)
        monkeypatch.setattr(api, "http", f)
        return f
    return install


def _converge(tmp_path, furthest="testing", listing=None, nest_answers=lambda: True,
              latest_serves=lambda: VERSION):
    aab = _aab(tmp_path / "signed.aab", signed=True)
    text = {"language": "en-US", "text": "Fixes and polish."}
    if furthest == "public" and listing is None:
        listing = leg.read_listing(_listing_tree(tmp_path / "listing-texts"), VERSION)
    if listing is not None:
        text["listing"] = listing
    return leg.converge(leg.Play("tok", "social.fauna.fauna"), version=VERSION, aab=aab,
                        text=text, furthest=furthest, now=lambda: NOW,
                        nest_answers=nest_answers, latest_serves=latest_serves)


#: The images of a listing tree, by Play's image type: file name → bytes.
LISTING_IMAGES = {
    "icon": {"01-icon.png": b"icon"},
    "featureGraphic": {"01-feature.png": b"feature"},
    "phoneScreenshots": {"01-feed.png": b"phone-1", "02-post.png": b"phone-2"},
    "sevenInchScreenshots": {},
    "tenInchScreenshots": {"01-feed.jpg": b"ten-1"},
}


def _listing_tree(root: Path, title="Fauna", short="Your own social nest.",
                  full="Fauna is social software you run.", images=None, skip=()) -> Path:
    """installer/store-texts/play's listing files: the three texts and images/<type>/."""
    d = root / "play"
    d.mkdir(parents=True, exist_ok=True)
    for name, body in (("listing-title", title), ("listing-short-description", short),
                       ("listing-full-description", full)):
        if name not in skip:
            (d / f"{name}.txt").write_text(f"Version: any\n\n{body}\n", encoding="utf-8")
    for kind, files in (LISTING_IMAGES if images is None else images).items():
        (d / "images" / kind).mkdir(parents=True, exist_ok=True)
        for fname, data in files.items():
            (d / "images" / kind / fname).write_bytes(data)
    return root


def _sha(data: bytes) -> str:
    return __import__("hashlib").sha256(data).hexdigest()


def _held_images():
    """Play already holding exactly the tree's images, in order."""
    return {kind: [{"id": f"x{i}", "sha256": _sha(b)} for i, b in enumerate(files.values())]
            for kind, files in LISTING_IMAGES.items() if files}


# ---- version code ----

def test_version_code_is_the_android_doc_arithmetic():
    assert leg.version_code("0.1.6") == 106
    assert leg.version_code("1.0.0") == 10000
    with pytest.raises(legs.LegError):
        leg.version_code("0.1")


def test_upload_writes_its_legs_into_store_legs_json(monkeypatch, fake, tmp_path):
    fake()
    monkeypatch.setenv(leg.ENV_ACCOUNT, "{}")
    monkeypatch.setattr(api, "parse_credential", lambda text, where: {})
    monkeypatch.setattr(api, "access_token", lambda cred: ("tok", 3599))
    monkeypatch.setattr(api, "package_name", lambda: "social.fauna.fauna")
    out = tmp_path / "store-legs.json"
    leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
               texts=_texts(tmp_path / "texts"), settings=_settings(tmp_path / "s.toml"))
    data = legs.load_artifact(out)
    assert [(l["store"], l["track"], l["state"]) for l in data["legs"]] == [
        ("play", "internal-testing", "serving")]
    assert data["legs"][0]["served_certs"] == {"sha256": [CERT_A, CERT_B]}


# ---- the served certificates, read back after the release (store-review.md
# § The store legs, *The record*; the pin: release-integrity.md) ----

def _upload(monkeypatch, tmp_path, clock=None):
    monkeypatch.setenv(leg.ENV_ACCOUNT, "{}")
    monkeypatch.setattr(api, "parse_credential", lambda text, where: {})
    monkeypatch.setattr(api, "access_token", lambda cred: ("tok", 3599))
    monkeypatch.setattr(api, "package_name", lambda: "social.fauna.fauna")
    if clock is not None:
        monkeypatch.setattr(leg, "_clock", clock)
        monkeypatch.setattr(leg, "_sleep", clock.sleep)
    out = tmp_path / "store-legs.json"
    leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
               texts=_texts(tmp_path / "texts"), settings=_settings(tmp_path / "s.toml"))
    return legs.load_artifact(out)


def test_the_listing_parses_into_sorted_normalised_certificates():
    assert api.served_certificates(_TWO_KEYS) == [CERT_A, CERT_B]
    one = {"generatedApks": [_TWO_KEYS["generatedApks"][0]] * 2}
    assert api.served_certificates(one) == [CERT_B], "one key in two groups is one certificate"
    for bad in ({}, {"generatedApks": [{"generatedUniversalApk": {}}]}):
        with pytest.raises(api.PlayError):
            api.served_certificates(bad)


def test_a_listing_not_ready_yet_is_waited_for(monkeypatch, fake, tmp_path):
    play = fake()
    play.listing = [(404, b'{"error": {"message": "Not found"}}'),
                    (200, b'{"generatedApks": []}'),
                    (200, json.dumps(_TWO_KEYS).encode())]
    clock = _Clock()
    data = _upload(monkeypatch, tmp_path, clock)
    assert data["legs"][0]["served_certs"] == {"sha256": [CERT_A, CERT_B]}
    assert clock.slept == [leg.CERT_WAIT_S] * 2


def test_a_listing_that_never_answers_is_reported_unread_and_the_leg_stays_green(monkeypatch, fake, tmp_path):
    play = fake()
    play.listing = [(404, b'{"error": {"message": "Not found"}}')]
    clock = _Clock()
    data = _upload(monkeypatch, tmp_path, clock)
    entry = data["legs"][0]
    assert entry["state"] == "serving", "the upload's verdict stays what it was"
    assert "unread" in entry["served_certs"] and "HTTP 404" in entry["served_certs"]["unread"]
    assert sum(clock.slept) <= leg.CERT_BUDGET_S


def test_a_permission_refusal_of_the_read_is_reported_unread_at_once(monkeypatch, fake, tmp_path):
    play = fake()
    play.listing = [(403, _DENIED)]
    clock = _Clock()
    data = _upload(monkeypatch, tmp_path, clock)
    served = data["legs"][0]["served_certs"]
    assert served["unread"].startswith("refused permission:") and "does not have permission" in served["unread"]
    assert clock.slept == [], "a refusal of this one read is not waited on"


def test_only_the_internal_testing_leg_carries_the_certificates(monkeypatch, fake, tmp_path):
    fake()
    monkeypatch.setenv(leg.ENV_ACCOUNT, "{}")
    monkeypatch.setattr(api, "parse_credential", lambda text, where: {})
    monkeypatch.setattr(api, "access_token", lambda cred: ("tok", 3599))
    monkeypatch.setattr(api, "package_name", lambda: "social.fauna.fauna")
    out = tmp_path / "store-legs.json"
    leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
               texts=_listing_tree(_texts(tmp_path / "texts")),
               settings=_settings(tmp_path / "s.toml", play="public"))
    data = legs.load_artifact(out)
    assert [("served_certs" in l, l["track"]) for l in data["legs"]] == [
        (True, "internal-testing"), (False, "production")]


# ---- converging upload ----

def test_a_fresh_version_is_uploaded_released_on_internal_and_read_back(fake, tmp_path):
    play = fake()
    results = _converge(tmp_path)
    assert play.tracks["internal"] == [{
        "name": VERSION, "versionCodes": ["106"], "status": "completed",
        "releaseNotes": [{"language": "en-US", "text": "Fixes and polish."}]}]
    arm = results[0].pop("public_arm")
    assert set(arm) == {"unread"} and "no listing" in arm["unread"], \
        "a tree without the listing takes no proof and says why"
    assert results == [{"store": "play", "version": VERSION, "build": "106",
                        "track": "internal-testing", "state": "serving",
                        "read": "2026-11-12T09:00Z", "ids": {"edit": "e1"}, "note": ""}]
    assert not legs.leg_problems(results[0]), "the leg is in the shared grammar"
    assert not play.pending, "every edit is committed or deleted"
    assert play.tracks["production"] == [], "0.1.x stops at internal testing"


def test_a_version_the_track_already_serves_uploads_nothing(fake, tmp_path):
    play = fake(internal=[{"versionCodes": ["106"], "status": "completed"}],
                bundles=[{"versionCode": CODE}])
    results = _converge(tmp_path)
    assert play.acts() == [], "a re-run converges: no upload, no track write, no commit"
    assert results[0]["state"] == "serving" and results[0]["ids"] == {}
    assert not play.pending


def test_a_version_code_play_holds_elsewhere_is_refused_before_any_upload(fake, tmp_path):
    play = fake(bundles=[{"versionCode": CODE}])
    with pytest.raises(legs.LegError, match="already holds version code 106"):
        _converge(tmp_path)
    assert play.acts() == []
    assert not play.pending, "the read edit is deleted"


def test_a_draft_on_internal_is_refused_too(fake, tmp_path):
    play = fake(internal=[{"versionCodes": ["106"], "status": "draft"}])
    with pytest.raises(legs.LegError, match="already holds"):
        _converge(tmp_path)
    assert play.acts() == []


def test_a_bundle_play_reads_as_another_version_is_never_committed(fake, tmp_path):
    play = fake(read_code=105)
    with pytest.raises(legs.LegError, match="version code 105"):
        _converge(tmp_path)
    assert play.tracks["internal"] == [] and play.bundles == []
    assert not play.pending, "the edit is abandoned, never committed"


def test_furthest_public_releases_on_production_which_is_review(fake, tmp_path):
    play = fake()
    results = _converge(tmp_path, furthest="public")
    assert [r["track"] for r in results] == ["internal-testing", "production"]
    assert results[1]["state"] == "in-review"
    assert play.tracks["production"][0]["versionCodes"] == ["106"]
    assert not play.pending


def test_an_http_error_is_one_bounded_line_and_leaves_no_edit_open(monkeypatch, fake, tmp_path):
    play = fake()
    real = play.__call__

    def failing(method, url, headers, data=None, timeout=120):
        if "uploadType" in url:
            play.calls.append((method, "upload"))
            return 403, json.dumps({"error": {"message": "The caller does not have permission " * 40}}).encode()
        return real(method, url, headers, data, timeout)

    monkeypatch.setattr(api, "http", failing)
    with pytest.raises(api.PlayError) as e:
        _converge(tmp_path)
    assert "HTTP 403" in str(e.value) and len(str(e.value)) < api.ERROR_EXCERPT + 60
    assert not play.pending


# ---- refusals before the store is touched ----

def test_upload_refuses_without_the_credential(monkeypatch, fake, tmp_path):
    play = fake()
    monkeypatch.delenv(leg.ENV_ACCOUNT, raising=False)
    monkeypatch.setattr(leg, "CARGO", _cargo(tmp_path / "Cargo.toml"))
    aab = _aab(tmp_path / "s.aab", signed=True)
    with pytest.raises(legs.LegError, match="no credential: FAUNA_PLAY_SERVICE_ACCOUNT_JSON"):
        leg.upload(VERSION, aab, tmp_path / "store-legs.json",
                   texts=_texts(tmp_path / "texts"), settings=_settings(tmp_path / "s.toml"))
    assert play.calls == []


def _check(tmp_path, **kw):
    aab = kw.pop("aab", None) or _aab(tmp_path / "b.aab", signed=kw.pop("signed", False))
    return leg.check(VERSION, aab, texts=kw.pop("texts", None) or _texts(tmp_path / "texts"),
                     cargo=kw.pop("cargo", None) or _cargo(tmp_path / "Cargo.toml"), **kw)


def test_check_passes_an_unsigned_bundle_of_this_version_with_its_text(tmp_path):
    assert _check(tmp_path) == {"language": "en-US", "text": "Fixes and polish."}


def test_check_refuses_a_missing_text(tmp_path):
    (tmp_path / "empty").mkdir()
    with pytest.raises(legs.LegError, match="whats-new.txt: missing"):
        _check(tmp_path, texts=tmp_path / "empty")


def test_check_refuses_a_text_approved_for_another_version(tmp_path):
    with pytest.raises(legs.LegError, match="approved for 0.1.5, not 0.1.6"):
        _check(tmp_path, texts=_texts(tmp_path / "t", version="0.1.5"))


def test_a_version_neutral_text_passes(tmp_path):
    assert _check(tmp_path, texts=_texts(tmp_path / "t", version="any"))["language"] == "en-US"


def test_check_refuses_a_text_over_plays_limit_and_never_shortens(tmp_path):
    with pytest.raises(legs.LegError, match="over Play's 500"):
        _check(tmp_path, texts=_texts(tmp_path / "t", text="x" * 501))


def test_check_refuses_another_trees_version(tmp_path):
    with pytest.raises(legs.LegError, match="this tree's version is 0.1.5"):
        _check(tmp_path, cargo=_cargo(tmp_path / "C.toml", "0.1.5"))


def test_check_refuses_a_signed_bundle_in_the_bundle_job(tmp_path):
    with pytest.raises(legs.LegError, match="is signed"):
        _check(tmp_path, signed=True)


def test_sign_refuses_without_the_keystore(monkeypatch, tmp_path):
    monkeypatch.delenv(leg.ENV_KEYSTORE, raising=False)
    with pytest.raises(legs.LegError, match="no credential: FAUNA_PLAY_UPLOAD_KEYSTORE"):
        leg.sign(_aab(tmp_path / "u.aab", signed=False), tmp_path / "s.aab")


def test_sign_refuses_a_certificate_that_is_not_the_upload_keys(monkeypatch, tmp_path):
    """A keystore whose key is not the upload key never yields an upload."""
    import subprocess
    try:
        jdk = subprocess.run(["keytool", "-help"], capture_output=True).returncode == 0
    except FileNotFoundError:
        jdk = False
    if not jdk:
        # mac ships a `keytool` stub that answers "Unable to locate a Java
        # Runtime"; the leg's JDK steps run only on a box with one
        from helpers.app_surface import skip_environment
        skip_environment("no Java runtime here: keytool cannot make the throwaway keystore")
    ks = tmp_path / "other.jks"
    monkeypatch.setenv(leg.ENV_KEYSTORE_PASSWORD, "pw-for-a-throwaway-key")
    subprocess.run(["keytool", "-genkeypair", "-keystore", str(ks), "-storetype", "PKCS12",
                    "-storepass:env", leg.ENV_KEYSTORE_PASSWORD, "-alias", leg.KEY_ALIAS,
                    "-keyalg", "RSA", "-keysize", "2048", "-validity", "2",
                    "-dname", "CN=not the upload key"], check=True, capture_output=True)
    import base64
    monkeypatch.setenv(leg.ENV_KEYSTORE, base64.b64encode(ks.read_bytes()).decode())
    out = tmp_path / "signed.aab"
    with pytest.raises(legs.LegError, match="not the upload key's"):
        leg.sign(_aab(tmp_path / "u.aab", signed=False), out)
    assert not out.exists(), "a wrongly signed bundle is not left behind"


def test_the_upload_key_pin_is_the_android_docs():
    doc = (REPO / "docs/goal/architecture/installers/android.md").read_text(encoding="utf-8")
    assert f"**Upload key** (registered by the first upload): SHA-256 `{leg.UPLOAD_CERT_SHA256}`" in doc


# ---- a permission refusal is waited out, inside the job (installers/android.md
# § Signing model: Google may take up to 48 hours to apply the service account's
# release permissions; store-review.md § The store legs) ----

_DENIED = json.dumps({"error": {"code": 403, "status": "PERMISSION_DENIED",
                                "message": "The caller does not have permission"}}).encode()
_USED = b'{"error": {"message": "APK specifies a version code that has already been used."}}'


def test_only_googles_permission_answer_is_a_permission_refusal():
    with pytest.raises(api.PlayPermissionError):
        api._check(403, _DENIED, "edits.insert")
    with pytest.raises(api.PlayPermissionError):
        api._check(403, b'{"error": {"message": "The caller does not have permission"}}', "x")
    unauth = b'{"error": {"status": "UNAUTHENTICATED", "message": "Request had invalid credentials."}}'
    for status, body in ((403, _USED), (401, unauth), (500, b"oops"), (404, b"{}")):
        with pytest.raises(api.PlayError) as e:
            api._check(status, body, "x")
        assert not isinstance(e.value, api.PlayPermissionError), (status, body)


class _Clock:
    """A fake clock the fake sleep moves: no real wait in a test."""

    def __init__(self):
        self.t = 0.0
        self.slept: list[float] = []

    def __call__(self):
        return self.t

    def sleep(self, s):
        self.slept.append(s)
        self.t += s

    def now(self):
        return NOW + _dt.timedelta(seconds=self.t)


def _denying(monkeypatch, play, refusals):
    """Play refuses permission on the first `refusals` edits.insert calls."""
    real = play.__call__
    left = [refusals]

    def http(method, url, headers, data=None, timeout=120):
        if method == "POST" and url.endswith("/edits") and left[0] > 0:
            left[0] -= 1
            play.calls.append((method, "denied"))
            return 403, _DENIED
        return real(method, url, headers, data, timeout)

    monkeypatch.setattr(api, "http", http)


def _patient(tmp_path, clock, tries):
    aab = _aab(tmp_path / "signed.aab", signed=True)
    text = {"language": "en-US", "text": "Fixes and polish."}
    return leg.converge_patiently(leg.Play("tok", "social.fauna.fauna"), version=VERSION,
                                  aab=aab, text=text, furthest="testing", tries=tries,
                                  clock=clock, sleep=clock.sleep, now=clock.now)


def test_a_permission_refusal_is_waited_out_and_each_try_is_recorded(monkeypatch, fake, tmp_path, capsys):
    play = fake()
    _denying(monkeypatch, play, 2)
    clock, tries = _Clock(), []
    results = _patient(tmp_path, clock, tries)
    assert results[0]["state"] == "serving" and play.tracks["internal"]
    assert clock.slept == [leg.PERMISSION_WAIT_S] * 2
    assert [t["outcome"] for t in tries] == ["refused-permission", "refused-permission", "done"]
    assert [t["at"] for t in tries] == ["2026-11-12T09:00Z", "2026-11-12T09:05Z", "2026-11-12T09:10Z"]
    assert all(not legs.try_problems(t) for t in tries)
    assert capsys.readouterr().out.count("Play refused permission") == 2, "every try is printed"


def test_the_wait_stops_inside_the_jobs_time_limit_with_the_stores_only_run_named(monkeypatch, fake, tmp_path):
    play = fake()
    _denying(monkeypatch, play, 10_000)
    clock, tries = _Clock(), []
    with pytest.raises(legs.LegError, match="stores_commit") as e:
        _patient(tmp_path, clock, tries)
    assert "48 hours" in str(e.value)
    assert sum(clock.slept) <= leg.PERMISSION_BUDGET_S
    assert leg.PERMISSION_BUDGET_S <= 25 * 60, "the release job's limit is 60 minutes in all"
    assert all(t["outcome"] == "refused-permission" for t in tries)
    assert len(tries) == leg.PERMISSION_BUDGET_S // leg.PERMISSION_WAIT_S + 1
    assert play.acts() == [] and not play.pending


def test_any_other_failure_is_red_at_once(monkeypatch, fake, tmp_path):
    play = fake()
    real = play.__call__

    def http(method, url, headers, data=None, timeout=120):
        if "uploadType" in url:
            return 403, _USED
        return real(method, url, headers, data, timeout)

    monkeypatch.setattr(api, "http", http)
    clock, tries = _Clock(), []
    with pytest.raises(api.PlayError):
        _patient(tmp_path, clock, tries)
    assert clock.slept == [], "no wait on anything but the permission answer"
    assert [t["outcome"] for t in tries] == ["red"]
    assert not play.pending


def test_upload_writes_its_tries_even_when_it_goes_red(monkeypatch, fake, tmp_path):
    play = fake()
    _denying(monkeypatch, play, 10_000)
    clock = _Clock()
    monkeypatch.setattr(leg, "_clock", clock)
    monkeypatch.setattr(leg, "_sleep", clock.sleep)
    monkeypatch.setattr(leg, "_now", clock.now)
    monkeypatch.setenv(leg.ENV_ACCOUNT, "{}")
    monkeypatch.setattr(api, "parse_credential", lambda text, where: {})
    monkeypatch.setattr(api, "access_token", lambda cred: ("tok", 3599))
    monkeypatch.setattr(api, "package_name", lambda: "social.fauna.fauna")
    out = tmp_path / "store-legs.json"
    with pytest.raises(legs.LegError):
        leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
                   texts=_texts(tmp_path / "texts"), settings=_settings(tmp_path / "s.toml"))
    data = legs.load_artifact(out)
    assert data["legs"] == []
    assert {t["store"] for t in data["tries"]} == {"play"} and len(data["tries"]) > 1


# ---- the public arm (store-review.md § The store legs, *Google Play's public arm*
# and *A store's first public release*) ----

def _never():
    raise AssertionError("a hold was read where none is owed")


def _production_acts(play):
    """The store acts made after the internal release's edit (e1 uploads, e2 reads back)."""
    return [c for c in play.acts() if not c[1].startswith("/edits/e1")]


@pytest.mark.parametrize("hold", ["nest", "latest"])
def test_a_failing_hold_writes_nothing_to_play_and_records_production_uploaded(fake, tmp_path, hold):
    play = fake()
    results = _converge(tmp_path, furthest="public",
                        nest_answers=(lambda: hold != "nest"),
                        latest_serves=(lambda: "0.1.5" if hold == "latest" else VERSION))
    assert [(r["track"], r["state"]) for r in results] == [
        ("internal-testing", "serving"), ("production", "uploaded")]
    note = results[1]["note"]
    assert ("acceptance nest" if hold == "nest" else ":latest") in note and "re-run" in note.lower()
    assert legs.ACCEPTANCE_NEST not in note
    assert not legs.leg_problems(results[1])
    assert _production_acts(play) == [], "nothing is written to Play while a hold fails"
    assert play.tracks["production"] == [] and not play.pending


def test_the_nest_is_read_before_latest(fake, tmp_path):
    fake()
    results = _converge(tmp_path, furthest="public", nest_answers=lambda: False, latest_serves=_never)
    assert results[1]["state"] == "uploaded"


def test_a_production_that_already_carries_the_code_holds_nothing_and_writes_nothing(fake, tmp_path):
    play = fake(internal=[{"versionCodes": ["106"], "status": "completed"}], bundles=[{"versionCode": CODE}],
                production=[{"versionCodes": ["106"], "status": "inProgress"}])
    results = _converge(tmp_path, furthest="public", nest_answers=_never, latest_serves=_never)
    assert [(r["track"], r["state"]) for r in results] == [
        ("internal-testing", "serving"), ("production", "in-review")]
    assert play.acts() == [] and not play.pending


def test_the_listing_rides_the_production_edit_and_is_written_only_on_a_difference(fake, tmp_path):
    play = fake()
    _converge(tmp_path, furthest="public")
    assert play.store_listing["title"] == "Fauna"
    assert play.store_listing["shortDescription"] == "Your own social nest."
    puts = [c for c in play.calls if c[0] == "PUT" and c[1].endswith("/listings/en-US")]
    assert len(puts) == 1
    edit = puts[0][1].split("/")[2]
    assert ("PUT", f"/edits/{edit}/tracks/production") in play.calls, "one edit: the listing and the release"
    assert [c for c in play.calls if ":commit" in c[1] and f"/edits/{edit}" in c[1]], "and one commit"


def test_an_equal_listing_is_not_written(fake, tmp_path):
    play = fake(store_listing={"language": "en-US", "title": "Fauna", "shortDescription": "Your own social nest.",
                               "fullDescription": "Fauna is social software you run."},
                images=_held_images())
    _converge(tmp_path, furthest="public")
    assert play.listing_acts() == [], "equal texts and equal image lists are left alone"
    assert play.tracks["production"][0]["versionCodes"] == ["106"]


def test_a_changed_image_list_is_replaced_whole_and_an_equal_one_is_untouched(fake, tmp_path):
    held = _held_images()
    held["phoneScreenshots"] = list(reversed(held["phoneScreenshots"]))  # same images, another order
    play = fake(images=held)
    _converge(tmp_path, furthest="public")
    acts = [c for c in play.listing_acts() if "/listings/en-US/" in c[1]]
    kinds = {c[1].split("?")[0].rsplit("/", 1)[1] for c in acts}
    assert kinds == {"phoneScreenshots"}
    deletes = [c for c in acts if c[0] == "DELETE"]
    assert len(deletes) == 1, "cleared once, then uploaded whole"
    assert [i["sha256"] for i in play.images["phoneScreenshots"]] == [
        _sha(b) for b in LISTING_IMAGES["phoneScreenshots"].values()]


def test_an_image_type_play_holds_and_the_tree_lacks_is_cleared(fake, tmp_path):
    held = _held_images()
    held["sevenInchScreenshots"] = [{"id": "z", "sha256": _sha(b"stale")}]
    play = fake(images=held)
    _converge(tmp_path, furthest="public")
    assert play.images["sevenInchScreenshots"] == []


def test_every_commit_asks_for_an_error_instead_of_cancelling_a_review(fake, tmp_path):
    play = fake()
    _converge(tmp_path, furthest="public")
    assert len(play.commit_queries) == 2, "the internal release's commit and the production one"
    assert all(q == "changesInReviewBehavior=ERROR_IF_IN_REVIEW" for q in play.commit_queries)


def test_a_commit_that_meets_an_open_review_is_a_red_naming_it(fake, tmp_path):
    in_review = json.dumps({"error": {"code": 400, "status": "FAILED_PRECONDITION",
                                      "message": "Changes are sent for review automatically.",
                                      "details": [{"reason": "CHANGES_ALREADY_IN_REVIEW"}]}}).encode()
    play = fake(commit_answer=lambda eid, e: (400, in_review) if eid == "e1" else None)
    with pytest.raises(legs.LegError, match="in review") as e:
        _converge(tmp_path)
    assert "re-run" in str(e.value).lower()
    assert play.tracks["internal"] == [] and not play.pending


_APP_CONTENT = json.dumps({"error": {"code": 400, "message":
                                     "Complete the App content declarations before releasing."}}).encode()


def _refusing_production(eid, e):
    return (400, _APP_CONTENT) if "production" in e["tracks"] else None


def _credential(monkeypatch):
    monkeypatch.setenv(leg.ENV_ACCOUNT, "{}")
    monkeypatch.setattr(api, "parse_credential", lambda text, where: {})
    monkeypatch.setattr(api, "access_token", lambda cred: ("tok", 3599))
    monkeypatch.setattr(api, "package_name", lambda: "social.fauna.fauna")


def test_a_refused_production_commit_is_red_and_still_reports_the_internal_leg(monkeypatch, fake, tmp_path):
    play = fake(commit_answer=_refusing_production)
    _credential(monkeypatch)
    out = tmp_path / "store-legs.json"
    texts = _listing_tree(_texts(tmp_path / "texts"))
    with pytest.raises(api.PlayError, match="App content"):
        leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
                   texts=texts, settings=_settings(tmp_path / "s.toml", play="public"))
    data = legs.load_artifact(out)
    assert [(l["track"], l["state"]) for l in data["legs"]] == [("internal-testing", "serving")]
    assert data["legs"][0]["served_certs"] == {"sha256": [CERT_A, CERT_B]}
    assert data["tries"][-1]["outcome"] == "red"
    assert play.tracks["production"] == [] and not play.pending
    # The re-run, once the cause is cleared, releases the same version code on production.
    play.commit_answer = None
    leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
               texts=texts, settings=_settings(tmp_path / "s.toml", play="public"))
    assert play.tracks["production"][0]["versionCodes"] == ["106"]


def test_upload_reads_the_shared_holds(monkeypatch, fake, tmp_path):
    play = fake(nest=503)
    _credential(monkeypatch)
    out = tmp_path / "store-legs.json"
    leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
               texts=_listing_tree(_texts(tmp_path / "texts")),
               settings=_settings(tmp_path / "s.toml", play="public"))
    assert [(l["track"], l["state"]) for l in legs.load_artifact(out)["legs"]] == [
        ("internal-testing", "serving"), ("production", "uploaded")]
    assert ("GET", "probe") in play.calls and ("GET", "registry") not in play.calls


def test_upload_reads_latest_from_the_public_registry(monkeypatch, fake, tmp_path):
    play = fake(latest="0.1.5")
    _credential(monkeypatch)
    out = tmp_path / "store-legs.json"
    leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
               texts=_listing_tree(_texts(tmp_path / "texts")),
               settings=_settings(tmp_path / "s.toml", play="public"))
    assert legs.load_artifact(out)["legs"][-1]["state"] == "uploaded"
    assert ("GET", "registry") in play.calls and play.tracks["production"] == []


def test_the_holds_are_one_implementation_with_the_microsoft_store_leg():
    import _cloud_project
    spec = importlib.util.spec_from_file_location("msstore_submit_for_play", REPO / "scripts" / "msstore-submit.py")
    ms = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = ms  # its dataclasses resolve their module by name
    spec.loader.exec_module(ms)
    assert legs.ACCEPTANCE_NEST == _cloud_project.ORG_ZONE
    assert ms.ACCEPTANCE_PROBE == legs.ACCEPTANCE_PROBE
    assert ms.acceptance_nest_answers is legs.acceptance_nest_answers


def test_a_listing_permission_refusal_waited_out_names_manage_store_presence(monkeypatch, fake, tmp_path):
    play = fake()
    real = play.__call__

    def denying(method, url, headers, data=None, timeout=120):
        if "/listings/en-US" in url and method == "PUT":
            play.calls.append((method, "listing"))
            return 403, _DENIED
        return real(method, url, headers, data, timeout)

    monkeypatch.setattr(api, "http", denying)
    clock = _Clock()
    tries: list[dict] = []
    aab = _aab(tmp_path / "signed.aab", signed=True)
    text = {"language": "en-US", "text": "Fixes and polish.",
            "listing": leg.read_listing(_listing_tree(tmp_path / "t"), VERSION)}
    with pytest.raises(legs.LegError, match="Manage store presence") as e:
        leg.converge_patiently(leg.Play("tok", "social.fauna.fauna"), version=VERSION, aab=aab,
                               text=text, furthest="public", tries=tries, clock=clock,
                               sleep=clock.sleep, now=clock.now,
                               nest_answers=lambda: True, latest_serves=lambda: VERSION)
    assert [l["track"] for l in e.value.legs] == ["internal-testing"]
    assert not play.pending


# ---- check: the listing is the public arm's input alone ----

def test_check_on_a_testing_tree_needs_no_listing(tmp_path):
    assert "listing" not in _check(tmp_path, settings=_settings(tmp_path / "s.toml"))


def test_check_on_a_public_tree_reads_the_listing(tmp_path):
    texts = _listing_tree(_texts(tmp_path / "texts"))
    got = _check(tmp_path, texts=texts, settings=_settings(tmp_path / "s.toml", play="public"))
    assert got["listing"]["title"] == "Fauna"
    assert [p.name for p in got["listing"]["images"]["phoneScreenshots"]] == ["01-feed.png", "02-post.png"]
    assert got["listing"]["images"]["sevenInchScreenshots"] == []


@pytest.mark.parametrize("kw,match", [
    ({"skip": ("listing-title",)}, "listing-title.txt: missing"),
    ({"title": "x" * 31}, "over Play's 30"),
    ({"short": "x" * 81}, "over Play's 80"),
    ({"full": "x" * 4001}, "over Play's 4000"),
    ({"images": {**LISTING_IMAGES, "phoneScreenshots": {"01.png": b"one"}}}, "at least 2"),
    ({"images": {**LISTING_IMAGES, "icon": {}}}, "icon"),
    ({"images": {**LISTING_IMAGES, "featureGraphic": {"a.gif": b"g"}}}, "a.gif"),
])
def test_check_on_a_public_tree_refuses_a_listing_play_would_not_take(tmp_path, kw, match):
    texts = _listing_tree(_texts(tmp_path / "texts"), **kw)
    with pytest.raises(legs.LegError, match=match):
        _check(tmp_path, texts=texts, settings=_settings(tmp_path / "s.toml", play="public"))


# ---- the proof of the public arm: a production edit validated, never committed
# (store-review.md § The store legs, *The proof of Play's public arm*) ----

def _proof(fake, tmp_path, **kw):
    play = fake(**kw)
    listing = leg.read_listing(_listing_tree(tmp_path / "listing-texts"), VERSION)
    results = _converge(tmp_path, listing=listing)
    assert len(results) == 1, "a testing run adds no production leg"
    assert results[0]["state"] == "serving", "the proof never fails a testing release"
    assert not legs.leg_problems(results[0]), "the reading is in the shared grammar"
    assert not play.pending, "the proof's edit is deleted"
    assert play.tracks["production"] == [], "nothing reached production"
    return play, results[0]["public_arm"]


def test_the_proof_validates_a_production_edit_and_deletes_it(fake, tmp_path):
    play, arm = _proof(fake, tmp_path)
    assert arm == {"listing": "passed", "validation": "passed"}
    assert len(play.commit_queries) == 1, "exactly one commit: the internal-testing one"
    (checked,) = play.validated
    assert checked["tracks"]["production"][0]["versionCodes"] == ["106"]
    assert checked["listing"]["title"] == "Fauna", "the listing rides the validated edit"
    assert ("DELETE", f"/edits/{checked['edit']}") in play.calls
    assert play.store_listing["title"] == "Old", "the listing Play holds is untouched"


def test_an_equal_listing_reads_equal(fake, tmp_path):
    play, arm = _proof(fake, tmp_path, images=_held_images(), store_listing={
        "language": "en-US", "title": "Fauna", "shortDescription": "Your own social nest.",
        "fullDescription": "Fauna is social software you run."})
    assert arm == {"listing": "equal", "validation": "passed"}
    assert play.listing_acts() == [], "nothing differed, nothing written"


def test_a_listing_permission_refusal_is_recorded_and_the_validation_still_runs(monkeypatch, fake, tmp_path):
    play = fake()
    real = play.__call__

    def denied(method, url, headers, data=None, timeout=120):
        if "/listings/" in url:
            play.calls.append((method, "listing"))
            return 403, _DENIED
        return real(method, url, headers, data, timeout)

    monkeypatch.setattr(api, "http", denied)
    listing = leg.read_listing(_listing_tree(tmp_path / "listing-texts"), VERSION)
    results = _converge(tmp_path, listing=listing)
    arm = results[0]["public_arm"]
    assert "does not have permission" in arm["listing"]["refused"]
    assert arm["validation"] == "passed", "the track update and the validation still go on"
    assert play.validated[0]["tracks"]["production"][0]["versionCodes"] == ["106"]
    assert len(play.commit_queries) == 1 and not play.pending
    assert results[0]["state"] == "serving"


def test_a_refused_validation_is_recorded_bounded_and_never_red(fake, tmp_path):
    answer = json.dumps({"error": {"code": 400, "message": "App content: the Data safety form "
                                   "is incomplete. Contact owner@example.org " + "x" * 600}}).encode()
    play, arm = _proof(fake, tmp_path, validate_answer=lambda eid, e: (400, answer))
    assert arm["listing"] == "passed"
    refused = arm["validation"]["refused"]
    assert refused.startswith("edits.validate: HTTP 400: App content")
    assert len(refused) <= legs.NOTE_MAX and "@" not in refused
    assert len(play.commit_queries) == 1


def test_a_transport_failure_leaves_the_reading_unread_and_the_edit_deleted(fake, tmp_path):
    def broken(eid, e):
        raise TimeoutError("timed out")
    play, arm = _proof(fake, tmp_path, validate_answer=broken)
    assert set(arm) == {"unread"} and "transport" in arm["unread"]
    assert len(play.commit_queries) == 1


def test_no_proof_when_production_already_carries_the_code(fake, tmp_path):
    play = fake(production=[{"versionCodes": ["106"], "status": "inProgress"}])
    listing = leg.read_listing(_listing_tree(tmp_path / "listing-texts"), VERSION)
    results = _converge(tmp_path, listing=listing)
    assert "production already carries" in results[0]["public_arm"]["unread"]
    assert play.validated == [] and play.listing_acts() == []


def test_no_proof_at_furthest_public(fake, tmp_path):
    play = fake()
    results = _converge(tmp_path, furthest="public")
    assert all("public_arm" not in r for r in results), "at public the arm is the act itself"
    assert play.validated == []


def test_the_proofs_view_of_the_client_has_no_commit():
    view = leg.NoCommitPlay(leg.Play("tok", "social.fauna.fauna"))
    assert not hasattr(view, "commit")
    assert callable(view.validate) and callable(view.update_track)


def test_upload_at_testing_without_listing_files_records_why(monkeypatch, fake, tmp_path):
    play = fake()
    data = _upload(monkeypatch, tmp_path)
    arm = data["legs"][0]["public_arm"]
    assert "listing-title.txt" in arm["unread"], "unread names the missing file"
    assert play.validated == [] and len(play.commit_queries) == 1


def test_upload_at_testing_with_the_listing_writes_the_reading(monkeypatch, fake, tmp_path):
    play = fake()
    monkeypatch.setenv(leg.ENV_ACCOUNT, "{}")
    monkeypatch.setattr(api, "parse_credential", lambda text, where: {})
    monkeypatch.setattr(api, "access_token", lambda cred: ("tok", 3599))
    monkeypatch.setattr(api, "package_name", lambda: "social.fauna.fauna")
    out = tmp_path / "store-legs.json"
    leg.upload(VERSION, _aab(tmp_path / "s.aab", signed=True), out,
               texts=_listing_tree(_texts(tmp_path / "texts")), settings=_settings(tmp_path / "s.toml"))
    (entry,) = legs.load_artifact(out)["legs"]
    assert entry["public_arm"] == {"listing": "passed", "validation": "passed"}
    assert entry["served_certs"] == {"sha256": [CERT_A, CERT_B]}
    assert len(play.commit_queries) == 1 and not play.pending
