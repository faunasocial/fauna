"""The store legs' shared grammar: the texts a leg sends, how far it goes, what it reports.

Owner: docs/goal/architecture/installers/store-review.md § The store legs.
The three legs (Google Play and the Microsoft Store in `release.yml`'s
`release` job, the App Store in `release-macos.yml`'s `sign` job) each reach
their store by their own means; what they share lives here, once:

- **The per-release texts** — `installer/store-texts/<store>/<name>.txt`, where
  `<name>` is `whats-new` (Play, the Microsoft Store, the App Store's public
  version) or `what-to-test` (TestFlight) — or, for a store's public arm, a
  listing field: Play's main store listing's `listing-title`,
  `listing-short-description` and `listing-full-description`, and the App Store's
  listing fields and review notes (`APP_STORE_LISTING`: one file per field the leg
  sends, § The store legs, *The App Store's public arm*), all version-neutral. The first line names the version the
  text was approved for — `Version: 0.1.6` — or says it is version-neutral —
  `Version: any` — a blank line follows, then the text itself, sent verbatim. A
  missing file, a malformed header, an empty text, or a text approved for
  another version is refused before any store call (§ The store legs, *The texts
  a store shows come from the tree at the tag*). No leg composes, shortens or
  translates a text.
- **How far each leg goes** — `installer/store-legs.toml`, one `[<store>]` table
  per store holding `furthest = "testing" | "public"`; a store with no table is
  `testing`. `public` is written only on the owner's word, by the setting's one
  writer, which puts `word = "<the answer's date>"` beside it: a `public` with
  no `word`, or a `testing` with one, is refused, so a hand edit is red before
  a leg touches its store.
- **What a leg reports** — the run artifact `store-legs.json`:
  `{"schema": 1, "legs": [<leg>, …]}`, each leg `store`, `version`, `build`,
  `track`, `state` (the store-review record's enumerations,
  `scripts/_store_review.py`), `read` (the UTC minute of the store's own
  reading, `YYYY-MM-DDTHH:MMZ`), `ids` (the store's identifiers for the upload,
  a flat string → string object) and `note`, and optionally `served_certs` — the
  certificates the store serves the build under, read back by the leg after its
  release (the Play leg: `{"sha256": [...]}`, or `{"unread": "<why>"}`), the
  source of the official-apps list's Play signing pin — and optionally `public_arm`,
  the Play leg's proof of its public arm at a `testing` run (`{"unread": "<why>"}`,
  or `{"listing": …, "validation": …}`, each `"passed"` — the listing also
  `"equal"` — or `{"refused": "<Play's answer>"}`). The attempt's `stores` step reads
  it as DATA and writes each state through `just store-review`, the record's
  only writer; a leg never writes the record. No secret, no address, no tester.
  An optional `tries` list beside `legs` holds a leg's every try at its store —
  `store`, `at` (the UTC minute, as `read`), `outcome` (`refused-permission`:
  the store refused the leg's credential permission, and the leg waited and
  tried again; `done`; `red`: any other failure) and `note` — written even when
  the leg ends red, so the attempt's `stores` step records the tries and the
  review reports the time spent waiting on a store's permission (§ The store
  legs, *A refusal of permission is waited out*).

Stdlib only, so a workflow step runs it with nothing but uv's interpreter.
"""
from __future__ import annotations

import json
import re
import tomllib
from pathlib import Path

import _store_review as sr

REPO = Path(__file__).resolve().parent.parent
TEXTS = REPO / "installer" / "store-texts"
SETTINGS = REPO / "installer" / "store-legs.toml"

SCHEMA = 1
#: The App Store public arm's texts beyond *What's New*: the version's and the app's en-US
#: listing fields and the review information's notes, one file per field the leg sends
#: (installers/store-review.md § The store legs, *The App Store's public arm*).
APP_STORE_LISTING = (
    "listing-name", "listing-subtitle", "listing-promotional-text", "listing-description",
    "listing-keywords", "listing-support-url", "listing-marketing-url", "listing-privacy-url",
    "review-notes",
)
PLAY_LISTING_TEXTS = ("listing-title", "listing-short-description", "listing-full-description")
#: The text names a store text file may carry: the per-release texts, the Microsoft
#: Store listing's description and short description, which its leg sends at every
#: submission (§ The store legs, *A store's first public release*), the App Store
#: listing's fields and review notes (`APP_STORE_LISTING`), and Google Play's main store
#: listing — title, short and full description — which its public arm sends (*Google
#: Play's public arm*). Which a leg refuses without is `LEG_TEXTS`, below.
TEXT_NAMES = tuple(dict.fromkeys((
    "whats-new", "what-to-test", "listing-description", "listing-short-description",
    *APP_STORE_LISTING, *PLAY_LISTING_TEXTS,
)))
FURTHEST = ("testing", "public")
LEG_FIELDS = ("store", "version", "build", "track", "state", "read", "ids", "note")
#: A leg's optional fields: `served_certs`, the certificates the store serves the build
#: under, read back by the leg after its release — `{"sha256": [<AA:BB:…>, …]}` (sorted,
#: colon-separated upper-case hex, at least one) or `{"unread": "<why>"}` when the read did
#: not answer; an unread list never reds a leg (§ The store legs, *The record*). And
#: `public_arm`, the Play leg's proof of its public arm on the internal-testing leg of a
#: `testing` run — a production edit validated and never committed (§ The store legs,
#: *The proof of Play's public arm*): `{"unread": "<why>"}`, or `{"listing": L,
#: "validation": V}` where L is `"passed"`, `"equal"` or `{"refused": "<answer>"}` and V
#: `"passed"` or `{"refused": "<answer>"}`; a note, never a red.
LEG_OPTIONAL = ("served_certs", "public_arm")
_CERT = re.compile(r"^[0-9A-F]{2}(:[0-9A-F]{2}){31}$")
TRY_FIELDS = ("store", "at", "outcome", "note")
TRY_OUTCOMES = ("refused-permission", "done", "red")
#: The texts each store's leg refuses to run without, by how far it goes (§ The store legs,
#: *The texts a store shows come from the tree at the tag*): Play and the Microsoft Store
#: send *What's new* on every track, the Microsoft Store its listing's description and short
#: description too (§ The store legs, *A store's first public release*); the App Store sends
#: TestFlight's *What to Test*, and its public version's *What's New*, listing and review
#: notes too once its `furthest` is `public`. The one list — the legs and the release's check
#: of the public texts read it.
LISTING_TEXTS = ("listing-description", "listing-short-description")
LEG_TEXTS = {
    "play": {"testing": ("whats-new",), "public": ("whats-new",) + PLAY_LISTING_TEXTS},
    "microsoft-store": {"testing": ("whats-new",) + LISTING_TEXTS, "public": ("whats-new",) + LISTING_TEXTS},
    "app-store": {"testing": ("what-to-test",), "public": ("what-to-test", "whats-new", *APP_STORE_LISTING)},
}


def required_texts(store: str, how_far: str) -> tuple[str, ...]:
    """The text names `store`'s leg refuses without when it goes `how_far`."""
    if store not in LEG_TEXTS:
        raise LegError(f"store {store!r} is not one of {', '.join(LEG_TEXTS)}")
    if how_far not in FURTHEST:
        raise LegError(f"furthest {how_far!r} is not one of {', '.join(FURTHEST)}")
    return LEG_TEXTS[store][how_far]

_VERSION = re.compile(r"^\d+\.\d+\.\d+$")
_HEADER = re.compile(r"^Version: (any|\d+\.\d+\.\d+)$")
_MINUTE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}Z$")
_DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
#: The setting's one writer, named in every refusal of a hand edit (§ The store legs,
#: *A store's first public release*); a fleet tool, so it is named, never imported.
WRITER = "just store-furthest"
_ADDRESS = re.compile(r"[^\s@]+@[^\s@]+\.[^\s@]+")
NOTE_MAX = 400


class LegError(ValueError):
    """An input or a report the store legs' grammar refuses."""


def text_path(store: str, name: str, root: Path = TEXTS) -> Path:
    if store not in sr.STORES:
        raise LegError(f"store {store!r} is not one of {', '.join(sr.STORES)}")
    if name not in TEXT_NAMES:
        raise LegError(f"text {name!r} is not one of {', '.join(TEXT_NAMES)}")
    return root / store / f"{name}.txt"


def parse_text(raw: str, *, where: str, version: str) -> str:
    """The text body of one store text file, or LegError naming why it is refused."""
    if not _VERSION.match(version):
        raise LegError(f"version {version!r} is not MAJOR.MINOR.PATCH")
    lines = raw.split("\n")
    head = _HEADER.match(lines[0].rstrip("\r")) if lines else None
    if head is None:
        raise LegError(f"{where}: the first line must be `Version: <x.y.z>` or `Version: any`")
    if len(lines) < 2 or lines[1].strip():
        raise LegError(f"{where}: a blank line must follow the Version line")
    approved = head.group(1)
    if approved not in ("any", version):
        raise LegError(f"{where}: approved for {approved}, not {version}")
    body = "\n".join(lines[2:]).strip("\n")
    if not body.strip():
        raise LegError(f"{where}: the text is empty")
    return body


def read_text(store: str, name: str, version: str, root: Path = TEXTS) -> str:
    path = text_path(store, name, root)
    where = str(path.relative_to(root.parent.parent)) if path.is_relative_to(root.parent.parent) else str(path)
    if not path.is_file():
        raise LegError(f"{where}: missing — the version's public-texts round lands it")
    return parse_text(path.read_text(encoding="utf-8"), where=where, version=version)


def write_texts(store: str, how_far: str, version: str, out: Path, root: Path = TEXTS) -> tuple[str, ...]:
    """Every text `store`'s leg needs going `how_far`, each body written to `out/<name>.txt`;
    every text is read before any is written, so a refusal writes none. → the names."""
    names = required_texts(store, how_far)
    bodies = {name: read_text(store, name, version, root) for name in names}
    out.mkdir(parents=True, exist_ok=True)
    for name, body in bodies.items():
        (out / f"{name}.txt").write_text(body + "\n", encoding="utf-8")
    return names


def furthest(store: str, path: Path = SETTINGS) -> str:
    """How far the store's leg goes: `testing` unless the settings say `public`."""
    if store not in sr.STORES:
        raise LegError(f"store {store!r} is not one of {', '.join(sr.STORES)}")
    if not path.is_file():
        return "testing"
    table = tomllib.loads(path.read_text(encoding="utf-8")).get(store, {})
    value = table.get("furthest", "testing")
    if value not in FURTHEST:
        raise LegError(f"{path.name}: [{store}] furthest {value!r} is not one of {', '.join(FURTHEST)}")
    word = table.get("word")
    if value == "public":
        if word is None:
            raise LegError(f"{path.name}: [{store}] furthest \"public\" carries no word — "
                           f"{WRITER} writes it, with the owner's answer date")
        if not isinstance(word, str) or not _DATE.match(word):
            raise LegError(f"{path.name}: [{store}] word {word!r} is not a YYYY-MM-DD date — "
                           f"{WRITER} writes it")
    elif word is not None:
        raise LegError(f"{path.name}: [{store}] testing carries no word — {WRITER} writes the setting")
    return value


def leg_problems(leg: object) -> list[str]:
    """Every way one reported leg breaks the grammar (empty when it is sound)."""
    if not isinstance(leg, dict):
        return ["a leg is not a JSON object"]
    out: list[str] = []
    missing = [f for f in LEG_FIELDS if f not in leg]
    extra = sorted(set(leg) - set(LEG_FIELDS) - set(LEG_OPTIONAL))
    if missing:
        out.append(f"missing {', '.join(missing)}")
    if extra:
        out.append(f"unknown field(s) {', '.join(extra)}")
    if missing:
        return out
    if "served_certs" in leg:
        out.extend(served_certs_problems(leg["served_certs"]))
    if "public_arm" in leg:
        out.extend(public_arm_problems(leg["public_arm"]))
    if leg["store"] not in sr.STORES:
        out.append(f"store {leg['store']!r} is not one of {', '.join(sr.STORES)}")
    elif leg["track"] not in sr.TRACKS[leg["store"]]:
        out.append(f"track {leg['track']!r} is not one of {', '.join(sr.TRACKS[leg['store']])}")
    if leg["state"] not in sr.STATES:
        out.append(f"state {leg['state']!r} is not one of {', '.join(sr.STATES)}")
    if not isinstance(leg["version"], str) or not _VERSION.match(leg["version"]):
        out.append(f"version {leg['version']!r} is not MAJOR.MINOR.PATCH")
    if not isinstance(leg["build"], str) or not leg["build"].strip():
        out.append("build is not a non-empty string")
    if not isinstance(leg["read"], str) or not _MINUTE.match(leg["read"]):
        out.append(f"read {leg['read']!r} is not a UTC minute YYYY-MM-DDTHH:MMZ")
    ids = leg["ids"]
    if not isinstance(ids, dict) or not all(isinstance(k, str) and isinstance(v, str) for k, v in ids.items()):
        out.append("ids is not a flat string-to-string object")
    note = leg["note"]
    if not isinstance(note, str):
        out.append("note is not a string")
    else:
        if len(note) > NOTE_MAX:
            out.append(f"note is longer than {NOTE_MAX} characters")
        if _ADDRESS.search(note) or (isinstance(ids, dict) and any(_ADDRESS.search(str(v)) for v in ids.values())):
            out.append("names an address")
    return out


def served_certs_problems(value: object) -> list[str]:
    """Every way a leg's `served_certs` breaks the grammar (empty when it is sound)."""
    if not isinstance(value, dict) or len(value) != 1 or not ({"sha256", "unread"} & set(value)):
        return ["served_certs is not one of {\"sha256\": [...]} or {\"unread\": \"<why>\"}"]
    if "unread" in value:
        why = value["unread"]
        if not isinstance(why, str) or not why.strip():
            return ["served_certs unread carries no reason"]
        if len(why) > NOTE_MAX:
            return [f"served_certs unread is longer than {NOTE_MAX} characters"]
        if _ADDRESS.search(why):
            return ["served_certs unread names an address"]
        return []
    certs = value["sha256"]
    if not isinstance(certs, list) or not certs:
        return ["served_certs sha256 is not a non-empty list"]
    if not all(isinstance(c, str) and _CERT.match(c) for c in certs):
        return ["served_certs sha256 holds a value that is not colon-separated upper-case hex of 32 bytes"]
    if certs != sorted(set(certs)):
        return ["served_certs sha256 is not sorted and distinct"]
    return []


def _reason_problems(where: str, why: object) -> list[str]:
    """A bounded reason a reading carries: a non-empty string, at most NOTE_MAX, no address."""
    if not isinstance(why, str) or not why.strip():
        return [f"{where} carries no reason"]
    if len(why) > NOTE_MAX:
        return [f"{where} is longer than {NOTE_MAX} characters"]
    if _ADDRESS.search(why):
        return [f"{where} names an address"]
    return []


def public_arm_problems(value: object) -> list[str]:
    """Every way a leg's `public_arm` breaks the grammar (empty when it is sound)."""
    shape = ('public_arm is not one of {"unread": "<why>"} or '
             '{"listing": ..., "validation": ...}')
    if not isinstance(value, dict):
        return [shape]
    if set(value) == {"unread"}:
        return _reason_problems("public_arm unread", value["unread"])
    if set(value) != {"listing", "validation"}:
        return [shape]
    out: list[str] = []
    for part, plain in (("listing", ("passed", "equal")), ("validation", ("passed",))):
        got = value[part]
        if isinstance(got, str) and got in plain:
            continue
        if isinstance(got, dict) and set(got) == {"refused"}:
            out.extend(_reason_problems(f"public_arm {part} refused", got["refused"]))
            continue
        out.append(f"public_arm {part} is not one of {', '.join(repr(p) for p in plain)} "
                   'or {"refused": "<answer>"}')
    return out


def try_problems(entry: object) -> list[str]:
    """Every way one reported try breaks the grammar (empty when it is sound)."""
    if not isinstance(entry, dict):
        return ["a try is not a JSON object"]
    out: list[str] = []
    missing = [f for f in TRY_FIELDS if f not in entry]
    extra = sorted(set(entry) - set(TRY_FIELDS))
    if missing:
        out.append(f"missing {', '.join(missing)}")
    if extra:
        out.append(f"unknown field(s) {', '.join(extra)}")
    if missing:
        return out
    if entry["store"] not in sr.STORES:
        out.append(f"store {entry['store']!r} is not one of {', '.join(sr.STORES)}")
    if not isinstance(entry["at"], str) or not _MINUTE.match(entry["at"]):
        out.append(f"at {entry['at']!r} is not a UTC minute YYYY-MM-DDTHH:MMZ")
    if entry["outcome"] not in TRY_OUTCOMES:
        out.append(f"outcome {entry['outcome']!r} is not one of {', '.join(TRY_OUTCOMES)}")
    note = entry["note"]
    if not isinstance(note, str):
        out.append("note is not a string")
    else:
        if len(note) > NOTE_MAX:
            out.append(f"note is longer than {NOTE_MAX} characters")
        if _ADDRESS.search(note):
            out.append("names an address")
    return out


# ---------------------------------------------------------------- the two holds
# What every reviewed submission holds for (store-review.md § The store legs, *A store's
# first public release*): one implementation, called by the Microsoft Store leg and the
# Google Play leg alike, each handing in its own HTTP seam — `transport(method, url,
# headers, body) -> (status, body)`.

#: The acceptance nest a reviewer signs in to (org-nests.md § fauna.build — the acceptance
#: nest, *Exposure*); spelled once here, pinned equal to _cloud_project.ORG_ZONE and to the
#: App Store leg's by the legs' tests.
ACCEPTANCE_NEST = "fauna.build"
ACCEPTANCE_PROBE = f"https://{ACCEPTANCE_NEST}/api/v1/health"
PROBE_TIMEOUT_S = 15
#: The public image whose `:latest` the public arm waits on (image-pipeline.md § Image
#: tags & channels); pinned equal to release_artifacts.IMAGE_REPO.
IMAGE_REPO = "ghcr.io/faunasocial/nest"
VERSION_LABEL = "org.opencontainers.image.version"
_MANIFEST_ACCEPT = ", ".join((
    "application/vnd.oci.image.index.v1+json",
    "application/vnd.oci.image.manifest.v1+json",
    "application/vnd.docker.distribution.manifest.list.v2+json",
    "application/vnd.docker.distribution.manifest.v2+json",
))


def acceptance_nest_answers(transport) -> bool:
    """One bounded unauthenticated GET of the acceptance nest's health path; a 2xx
    alone counts. Nothing it sends back is read or printed."""
    try:
        status, _ = transport("GET", ACCEPTANCE_PROBE, {"Accept": "application/json"}, None)
    except (OSError, ValueError):  # URLError, a timeout, a refused connection
        return False
    return 200 <= status < 300


def latest_version(transport) -> str:
    """The version the public registry's `:latest` serves, read off its image config's
    version label (anonymous pull token; manifests and config only). An unreadable
    registry is a LegError naming the re-run."""
    registry, repo = IMAGE_REPO.split("/", 1)

    def get(url: str, headers: dict[str, str]) -> dict:
        try:
            status, raw = transport("GET", url, headers, None)
        except (OSError, ValueError) as exc:
            raise LegError(f"the public registry could not be read ({type(exc).__name__}); "
                           "re-run the job") from None
        if status >= 300:
            raise LegError(f"the public registry answered HTTP {status} reading {IMAGE_REPO}:latest; "
                           "re-run the job")
        try:
            value = json.loads(raw)
        except ValueError:
            value = None
        if not isinstance(value, dict):
            raise LegError(f"the public registry's answer for {IMAGE_REPO}:latest is not a JSON object")
        return value

    token = get(f"https://{registry}/token?scope=repository:{repo}:pull&service={registry}", {})
    bearer = token.get("token") or token.get("access_token")
    if not isinstance(bearer, str) or not bearer:
        raise LegError(f"the public registry issued no anonymous pull token for {IMAGE_REPO}")
    headers = {"Authorization": f"Bearer {bearer}", "Accept": _MANIFEST_ACCEPT}
    base = f"https://{registry}/v2/{repo}"
    manifest = get(f"{base}/manifests/latest", headers)
    if "config" not in manifest and isinstance(manifest.get("manifests"), list):
        children = [m for m in manifest["manifests"] if isinstance(m, dict)
                    and (m.get("platform") or {}).get("architecture") not in (None, "unknown")]
        if not children or not isinstance(children[0].get("digest"), str):
            raise LegError(f"{IMAGE_REPO}:latest lists no image manifest")
        manifest = get(f"{base}/manifests/{children[0]['digest']}", headers)
    digest = (manifest.get("config") or {}).get("digest")
    if not isinstance(digest, str):
        raise LegError(f"{IMAGE_REPO}:latest carries no config descriptor")
    config = get(f"{base}/blobs/{digest}", headers)
    label = ((config.get("config") or {}).get("Labels") or {}).get(VERSION_LABEL)
    if not isinstance(label, str) or not label:
        raise LegError(f"{IMAGE_REPO}:latest carries no {VERSION_LABEL} label")
    return label


def load_artifact(path: Path) -> dict:
    if not path.exists():
        return {"schema": SCHEMA, "legs": []}
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict) or data.get("schema") != SCHEMA or not isinstance(data.get("legs"), list):
        raise LegError(f"{path}: not a schema-{SCHEMA} store-legs artifact")
    for i, leg in enumerate(data["legs"]):
        bad = leg_problems(leg)
        if bad:
            raise LegError(f"{path}: leg {i}: " + "; ".join(bad))
    extra = sorted(set(data) - {"schema", "legs", "tries"})
    if extra:
        raise LegError(f"{path}: unknown field(s) {', '.join(extra)}")
    if not isinstance(data.get("tries", []), list):
        raise LegError(f"{path}: tries is not a list")
    for i, entry in enumerate(data.get("tries", [])):
        bad = try_problems(entry)
        if bad:
            raise LegError(f"{path}: try {i}: " + "; ".join(bad))
    return data


def add_leg(path: Path, leg: object) -> dict:
    """Validate `leg` and append it to the artifact at `path` (created when absent)."""
    bad = leg_problems(leg)
    if bad:
        raise LegError("the leg is refused: " + "; ".join(bad))
    data = load_artifact(path)
    data["legs"].append({f: leg[f] for f in LEG_FIELDS + LEG_OPTIONAL if f in leg})  # type: ignore[operator]
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return data


def add_tries(path: Path, entries: list) -> dict:
    """Validate each try and append them to the artifact at `path` (created when absent)."""
    for entry in entries:
        bad = try_problems(entry)
        if bad:
            raise LegError("the try is refused: " + "; ".join(bad))
    data = load_artifact(path)
    if entries:
        data.setdefault("tries", []).extend({f: e[f] for f in TRY_FIELDS} for e in entries)
        path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return data
