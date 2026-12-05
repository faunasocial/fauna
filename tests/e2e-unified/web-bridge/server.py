"""Playwright-backed automation bridge HTTP server.

Implements the same HTTP API as the FlaUI bridge so that the web
driver can use HttpBridgeDriver instead of embedding Playwright
directly.  This keeps the architecture consistent: every platform
is driven through a bridge process speaking the standard JSON API.

Usage:
    python server.py [--port PORT]

Prints BRIDGE_PORT=<port> to stdout on startup.
"""

from __future__ import annotations

import base64
import json
import mimetypes
import os
import shutil
import signal
import sys
import tempfile
import threading
import time
from collections import deque
from http.server import HTTPServer, BaseHTTPRequestHandler
from pathlib import Path
from random import randint
from urllib.parse import parse_qs, urlparse

from playwright.sync_api import sync_playwright, Playwright, Browser, Page
from playwright.sync_api import TimeoutError as PlaywrightTimeoutError

# Browser resolution is shared with the tier_4 docker smokes (drivers/browser.py):
# Playwright's bundled Chromium first, system browser fallback. This script runs
# standalone (spawned by drivers/web.py), so put the e2e-unified root on the path.
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from drivers.browser import launch_kwargs  # noqa: E402

SCREENSHOT_DIR = Path(__file__).parent.parent / "screenshots"

# Session-setup timeouts (ms). Chromium launch and the initial SPA navigation
# both carry Playwright's 30 s default; under machine load (concurrent
# builds/e2e saturating the box) either can exceed it and return a 500 that
# reads as a spurious setup failure — the server-side half of
# web-e2e-session-timeout-under-load. These generous ceilings let a loaded box
# finish setup instead of false-failing (a healthy box returns in seconds); the
# client `_post("/session")` ceiling (web.py SESSION_SETUP_TIMEOUT_S) is set to
# outlast launch+goto so it never times out first.
_SESSION_LAUNCH_TIMEOUT_MS = 90_000
_SESSION_NAV_TIMEOUT_MS = 90_000

# Playwright's error when a navigation tears down the document an evaluate
# runs in — "Page.evaluate: Execution context was destroyed, most likely
# because of a navigation".
_CONTEXT_DESTROYED = "Execution context was destroyed"


def evaluate_across_navigation(page, script, arg, budget_s: float):
    """`page.evaluate`, carried across a navigation that destroys its context.

    For the driver's READINESS PROBES only (`POST /execute` with
    `across_navigation`): "is the agent in this page yet?" has the same answer
    sought on whichever document is current, so a probe that lands while the
    SPA navigates is waited out — the new document's `load`, then the script
    again — instead of failing the test's setup on where the navigation fell
    (convention 14). Any other error is raised untouched, and a page still
    navigating when `budget_s` runs out fails loudly with the count. A test
    body's evaluate never comes here: a navigation under it is its business.
    """
    deadline = time.monotonic() + budget_s
    retries = 0
    while True:
        try:
            return page.evaluate(script, arg)
        except Exception as exc:
            if _CONTEXT_DESTROYED not in str(exc):
                raise
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise RuntimeError(
                    f"{exc} — still navigating after {retries} wait(s) for the "
                    f"new document over the {budget_s:.0f}s probe budget"
                ) from exc
            retries += 1
            page.wait_for_load_state("load", timeout=remaining * 1000)


def evaluate_that_navigates(page, script, arg):
    """`page.evaluate` of an action that ENDS in a navigation by design (the
    driver's reset: `applyPatch({__action: 'reset'})` sets `location.href`
    inside the promise it returns, so the navigation can commit before the
    result reaches Playwright). The context that navigation destroys under the
    evaluate is the action's expected outcome, answered as `None`; any other
    error is raised untouched. It does NOT wait for the new document: the
    driver keeps its old timing and its navigation-tolerant probes (see
    web.py `reset`)."""
    try:
        return page.evaluate(script, arg)
    except Exception as exc:
        if _CONTEXT_DESTROYED not in str(exc):
            raise
        return None


# ---------------------------------------------------------------------------
# Global state managed by session lifecycle
# ---------------------------------------------------------------------------
# Pages are keyed by a string page id; "1" is the primary page every request
# defaults to (requests carry an optional `page` field/query param). Each page
# lives in its OWN BrowserContext — isolated localStorage/IndexedDB — so a
# second page is a second *device* for multi-device tests (the snap Chromium
# is machine-wide single-instance, so a second Browser is not an option; a
# second context in the one running browser is the sanctioned shape).
_playwright: Playwright | None = None
_browser: Browser | None = None
_contexts: dict[str, object] = {}
_pages: dict[str, Page] = {}
# Page ids whose `_contexts` entry is a BORROWED reference to another page's
# context (a same-context second TAB, `share_context` in `_handle_page_create`).
# Closing such a page must leave the owner's context — and therefore the shared
# origin store both tabs read — alive.
_borrowed_contexts: set[str] = set()
_next_page_id = 2

# Chromium `new_context()` options, shared by the session page and every /page
# twin so the two creation sites can never drift.
#
# `ignore_https_errors`: an e2e nest that serves real TLS serves the always-live
# **self-signed floor** cert (`start_nest(serve_tls=True)` drops the harness's
# process-wide `FAUNA_INSECURE_DISABLE_TLS` for that one nest;
# `nest/domains-and-tls-bootstrap.md` § Test posture). Every native client
# accepts it through the channel-binding trust model (`fauna_anon_client::
# tls_verify` `NoPinPolicy::AcceptProvisional`); a browser cannot — it has no
# programmatic trust hook, so the handshake dies with
# `net::ERR_CERT_AUTHORITY_INVALID` and no page code can catch it. That is a
# property of the FIXTURE's cert, not of the code under test: a real foreign
# nest a browser federates with is reachable at a CA-signed name. Telling
# Chromium to accept it is what makes the browser leg of a cross-nest journey
# observable at all.
#
# Concretely, without this the web arm of `test_fauna_mls_cross_nest_roundtrip`
# failed silently and misleadingly: the anonymous `actor_by_handle_remote` hop
# to the foreign nest could not open its `wss://`, `resolve_foreign` mapped the
# error to `NotFound`, the recipient degraded to an `Email` chip, and the DM
# went out over SMTP — no exception, just a key-package count that never moved.
#
# `permissions`: the app's own `navigator.clipboard.writeText` needs the grant at
# the moment it copies, so it is given when the context is made. Granted only
# when a test reads (`/clipboard/text`), a test that copies before it ever reads
# copies nothing, and the app's catch swallows the refusal.
_CONTEXT_KWARGS = {
    "ignore_https_errors": True,
    "permissions": ["clipboard-read", "clipboard-write"],
}

_command_queue = []
# Page ids whose renderer died (Playwright's `crash` event). Playwright 1.60
# leaves a call in flight on a crashed page pending for good — measured: a
# renderer SIGKILLed under a pending `page.evaluate`, the `crash` event
# delivered, the evaluate never answered — so a crash is the watchdog's cue to
# cut the server thread loose early (`_watchdog_tick`). Cleared when the
# browser is relaunched (`_relaunch_browser`).
_crashed: set[str] = set()
# What the session's primary context was created with, so a relaunched browser
# recreates it the same (`_handle_session_create`, `_relaunch_browser`).
_session_context_kwargs: dict = {}
_session_push_endpoint: str | None = None
# App-state cache keyed by page id (each page is its own app instance).
_cached_app_state: dict[str, dict] = {}

# Page id → the CDP session holding that page's virtual WebAuthn authenticator
# (`POST /webauthn/virtual-authenticator`). Kept referenced so the session — and
# with it the authenticator and the credentials it holds — lives as long as the
# page; a reload keeps the page's target, so both survive a hard reload.
_webauthn_sessions: dict[str, object] = {}

# Browser console + uncaught-error capture, keyed by page id. An unhandled
# promise rejection in the SPA's async onMount is INVISIBLE to every DOM/store
# signal the harness has (the page just renders its loader forever), but
# Chromium surfaces it as a `pageerror` event — so the bridge records it and
# `GET /page/console` hands it to failure messages (testing.md § point 6 —
# failures must diagnose themselves). A bounded ring so a chatty page can't
# grow the bridge without bound; one buffer per page id that SURVIVES
# kill/relaunch (the crash journeys care about the boot after the kill, and
# bridge-inserted markers separate the epochs).
_CONSOLE_RING_MAX = 500
_console_logs: dict[str, deque] = {}
# Total messages ever appended per page id, so `GET /page/console` can say how
# many the ring DROPPED. A bounded ring that silently forgets its head turns
# "the line is not here" into "the thing never happened", and a session spent a
# whole pass on exactly that inversion: a succession journey boots the SPA twice
# (the ceremony ends in a hard `window.location.assign`), the two boots together
# overrun 500 lines, the FIRST boot's evidence scrolls off — and the surviving
# `grep -c` of 1 reads like proof the pass ran once.
# 
_console_seen: dict[str, int] = {}


def _console_buf(pid: str) -> deque:
    return _console_logs.setdefault(pid, deque(maxlen=_CONSOLE_RING_MAX))


def _console_append(pid: str, line: str) -> None:
    """Append to `pid`'s ring and count it, so eviction stays observable."""
    _console_buf(pid).append(line)
    _console_seen[pid] = _console_seen.get(pid, 0) + 1


def _console_dropped(pid: str) -> int:
    """How many of `pid`'s console lines the ring has evicted (0 when intact)."""
    return max(0, _console_seen.get(pid, 0) - len(_console_logs.get(pid) or ()))


# Browser downloads the page started on its own (no `expect_download` wrapping
# the click), keyed by page id, and the directory each page's are saved into.
#
# `/element/download` covers a click that downloads at once. A download that
# starts long after its click cannot be wrapped that way: the mailbox export's
# Download unwraps and opens the whole archive first and only then hands the
# finished file to the browser (`mail-export.md` § Download flow step 5), and a
# REFUSED archive must start no download at all — which is an absence, and an
# absence needs a standing observer, not a wait wrapped round one click.
#
# So the event handler only records the `Download` (it may not call back into
# Playwright — same rule as the console capture below), and
# `POST /downloads/collect` saves what has arrived under each download's
# suggested filename and answers the directory: the web driver's
# `download_dir()`, the same observation every native driver offers.
_pending_downloads: dict[str, list] = {}
_download_dirs: dict[str, str] = {}


def _attach_download_capture(page: Page, pid: str) -> None:
    def on_download(download) -> None:
        try:
            _pending_downloads.setdefault(pid, []).append(download)
        except Exception:
            pass

    page.on("download", on_download)


def _collect_downloads(page: Page, pid: str) -> str:
    """Save every download page `pid` has started so far into its download
    directory, and return that directory."""
    directory = _download_dirs.get(pid)
    if directory is None:
        directory = tempfile.mkdtemp(prefix="fauna-web-downloads-")
        _download_dirs[pid] = directory
    # Playwright's sync API dispatches events only while one of its calls is
    # running, so a download that began since the last bridge request is not
    # in `_pending_downloads` until something round-trips.
    page.evaluate("0")
    for download in _pending_downloads.pop(pid, []):
        name = os.path.basename(download.suggested_filename) or "download"
        try:
            download.save_as(os.path.join(directory, name))
        except Exception as e:  # a cancelled or failed download saves nothing
            _console_append(pid, f"[bridge] download {name!r} was not saved: {e}")
    return directory


def _forget_downloads() -> None:
    """Drop every page's download state and remove the directories."""
    _pending_downloads.clear()
    for directory in _download_dirs.values():
        shutil.rmtree(directory, ignore_errors=True)
    _download_dirs.clear()


def _push_stand_in_js(endpoint: str) -> str:
    """An init script standing in for the browser vendor's push service.

    Headless Chromium has no push service: `Notification.permission` reads
    `denied` even after `grant_permissions(["notifications"])`, so
    `PushManager.subscribe()` always rejects ("Registration failed - permission
    denied", probed 2026-10-08). The service is not ours to test — what is under
    test is everything after it: the app's toggle, the shared registration
    machine, the nest row and the install bit. So this script answers exactly
    the two questions the app asks the platform — the permission, and
    `subscribe()` / `getSubscription()` — with what a real browser hands back:
    `endpoint` (a URL the test chose, such as a loopback listener a test-hooks
    nest may dial) and a real P-256 public key + 16-byte auth secret from
    WebCrypto, so the nest can encrypt to the row if it ever dials it. Each page
    load mints a fresh subscription, like a browser whose push registration
    was renewed; the row upsert replaces it under the same device id.
    """
    return """(() => {
  const ENDPOINT = %s;
  try {
    Object.defineProperty(Notification, 'permission', { get: () => 'granted', configurable: true });
    Notification.requestPermission = async () => 'granted';
  } catch (_) {}
  if (typeof PushManager === 'undefined') return;
  const b64u = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf)))
    .replace(/\\+/g, '-').replace(/\\//g, '_').replace(/=+$/, '');
  let current = null;
  async function mint() {
    const pair = await crypto.subtle.generateKey(
      { name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits']);
    const raw = await crypto.subtle.exportKey('raw', pair.publicKey);
    const keys = { p256dh: b64u(raw), auth: b64u(crypto.getRandomValues(new Uint8Array(16))) };
    return {
      endpoint: ENDPOINT,
      expirationTime: null,
      options: { userVisibleOnly: true },
      toJSON: () => ({ endpoint: ENDPOINT, expirationTime: null, keys }),
      getKey: () => null,
      unsubscribe: async () => { current = null; return true; },
    };
  }
  PushManager.prototype.subscribe = async function () {
    if (!current) current = await mint();
    return current;
  };
  PushManager.prototype.getSubscription = async function () { return current; };
  PushManager.prototype.permissionState = async function () { return 'granted'; };
})();""" % json.dumps(endpoint)


def _attach_console_capture(page: Page, pid: str, *, tag: str = "") -> None:
    """Record console messages and uncaught page errors (incl. unhandled
    promise rejections) for page `pid`. Handlers never raise and never call
    back into Playwright (a round-trip inside a sync-API event handler can
    deadlock the dispatch greenlet) — they only format payload fields."""
    _console_buf(pid)
    prefix = f"{tag} " if tag else ""

    def on_console(msg) -> None:
        try:
            loc = msg.location or {}
            where = f"{loc.get('url', '')}:{loc.get('lineNumber', '')}"
            _console_append(pid, f"{prefix}[console.{msg.type}] {msg.text} ({where})")
        except Exception:
            pass

    def on_pageerror(err) -> None:
        try:
            stack = getattr(err, "stack", "") or ""
            message = getattr(err, "message", None) or str(err)
            _console_append(pid, f"{prefix}[pageerror] {message}"
                            + (f"\n{stack}" if stack and stack not in message else ""))
        except Exception:
            pass

    def on_crash(_page) -> None:
        # Recorded only (no Playwright call from a handler); `_crashed` holds
        # why. A throwaway tagged page (the factory-reset seed's) never stands
        # for `pid`.
        if not tag:
            _crashed.add(pid)
            _console_append(pid, "[bridge] page crashed (renderer gone)")

    page.on("console", on_console)
    page.on("pageerror", on_pageerror)
    page.on("crash", on_crash)


def _file_payloads(files: str | list[str]) -> list[dict]:
    """Convert file path(s) to in-memory Playwright FilePayloads.

    Passing a path to ``set_input_files`` makes the browser open that path
    itself. A snap-confined Chromium (the default on Ubuntu — ``chromium`` is
    a snap whose sandbox can't read ``/work/...``) then hands the page a File
    whose disk backing it cannot open, so the SPA's ``FileReader`` rejects with
    ``NotFoundError`` and the attachment silently never reaches compose state.
    Reading the bytes here (the bridge is unconfined) and sending them as a
    ``{name, mimeType, buffer}`` payload embeds the contents over CDP, so the
    browser never touches the filesystem — robust regardless of sandboxing.
    """
    paths = [files] if isinstance(files, str) else list(files)
    payloads: list[dict] = []
    for p in paths:
        path = Path(p)
        mime, _ = mimetypes.guess_type(path.name)
        payloads.append({
            "name": path.name,
            "mimeType": mime or "application/octet-stream",
            "buffer": path.read_bytes(),
        })
    return payloads


def _selector(element_id: str) -> str:
    return f'[data-testid="{element_id}"]'


def _scoped_root(page, scope_steps: list[dict] | None):
    """Chain Playwright locators for each scope step, returning the scoped root."""
    root = page
    if scope_steps:
        for step in scope_steps:
            root = root.locator(_selector(step["id"])).nth(step.get("index", 0))
    return root


# Convention 11's actuation gate, web's half (`e2e-conventions.md` § convention
# 11). Web refuses a DISABLED control by construction — Playwright's
# `click`/`dblclick`/`clear`/`select_option` wait for the element to be enabled
# and give up — but it used to give up as a bare 500 carrying Playwright's
# timeout text, which names no rule and never says "disabled". Every other app's
# agent answers the SAME named 409, and `drivers/http_bridge.py` discriminates
# it from `select`'s option-not-offered 409 on the text alone, so a cross-app
# test (`test_conversation_room_roles.py`: a plain member's greyed Remove chip)
# could not assert the refusal on web. The wait window is kept exactly as it
# was — the gate speaks only once Playwright's own wait has closed, as windows'
# does after its enabled-retry — so no control that legitimately enables a
# moment late is refused. `type` stays ungated: `press_sequentially` performs
# no enabled wait for a refusal to be mapped from.


def _disabled_actuation_refusal(route: str, element_id: str, index: int) -> dict:
    """Word for word `fauna_e2e_agent::disabled_actuation_refusal` (and windows'
    `ActuationGate.RefusalMessage`) — 409, never 404: the element WAS found."""
    return {
        "error": (
            f"element is disabled: {element_id}[{index}] — {route} refused "
            "(convention 11: an actuation route must not drive a control the UI "
            "has disabled)"
        ),
        "status": 409,
        "id": element_id,
        "index": index,
    }


def _found_disabled(loc) -> bool:
    """Whether `loc` resolves to an element Playwright reads as disabled (a
    `disabled` form control, or `aria-disabled="true"` — the `/element/enabled`
    route's own predicate). Asked only after an actuation gave up, so a missing
    element answers False and the original failure propagates unchanged."""
    try:
        return loc.count() > 0 and loc.is_disabled(timeout=2_000)
    except Exception:
        return False


# Convention 11's STRUCTURAL refusal, web's half (`e2e-conventions.md` §
# Implementation status today: tui, linux and apple refuse a gesture on an
# element that carries none; windows' FlaUI bridge answers 409 "not actuable").
# Playwright clicks whatever it is pointed at, so a click on an inert `<span>`
# (a plain member's `thread-member-chip`) used to answer 200 having done
# nothing — a silently acked command. The click and double-click routes now
# read, at the moment Playwright's own actionability wait passes (a `trial`
# gesture), whether the pointer would land on anything that can take it, and
# answer 409 "not actuable" when it would not.
#
# Like windows' gate, the predicate must never refuse a LIVE element, so it is
# deliberately wide: an element is actuable when it, or any ancestor of it, or
# the element the pointer actually hits at the target's centre (a wrapper id
# around a button) or any ancestor of THAT, is a native control, an editable
# region, an interactive ARIA role, an explicit tab stop, or carries a pointer
# handler — Svelte 5's delegated `__<event>` properties, a DOM0 `on<event>`
# property, or any handler a framework hangs on the element itself under a key
# of its own (how the SPA's current Svelte build attaches every `onclick=`). The one pointer
# handler the SPA attaches with `addEventListener` (the notes editor's
# checkbox widget, `notes-editor-cm.ts`) sits on a `<button>`, which the
# native-control arm already covers; a new `addEventListener` pointer handler
# on a bare element would need its element to carry a role or tab stop, as
# accessibility asks of it anyway.
_INERT_GESTURE_JS = r"""
el => {
  const NATIVE = new Set(['BUTTON', 'SELECT', 'TEXTAREA', 'SUMMARY', 'LABEL', 'OPTION']);
  const ROLES = new Set([
    'button', 'link', 'checkbox', 'radio', 'switch', 'tab', 'menuitem',
    'menuitemcheckbox', 'menuitemradio', 'option', 'treeitem', 'gridcell', 'row',
    'columnheader', 'rowheader', 'slider', 'spinbutton', 'combobox', 'textbox',
    'searchbox', 'scrollbar',
  ]);
  const HANDLERS = [
    'click', 'dblclick', 'mousedown', 'mouseup', 'pointerdown', 'pointerup',
    'touchstart', 'touchend', 'contextmenu',
  ];
  const live = (n) => {
    const tag = n.tagName;
    if (NATIVE.has(tag)) return true;
    if (tag === 'INPUT') return (n.getAttribute('type') || '').toLowerCase() !== 'hidden';
    if ((tag === 'A' || tag === 'AREA') && n.hasAttribute('href')) return true;
    if ((tag === 'VIDEO' || tag === 'AUDIO') && n.hasAttribute('controls')) return true;
    if (n.isContentEditable) return true;
    const role = (n.getAttribute('role') || '').trim().toLowerCase();
    if (role && role.split(/\s+/).some((r) => ROLES.has(r))) return true;
    if (n.hasAttribute('tabindex') && n.tabIndex >= 0) return true;
    for (const ev of HANDLERS) {
      // Svelte 5 stores a delegated handler as the function or, for a hoisted
      // handler with arguments, as `[fn, ...args]`; `onclick={undefined}`
      // leaves it undefined — so any non-null value is a live handler.
      if (n['__' + ev] != null) return true;
      if (typeof n['on' + ev] === 'function') return true;
    }
    return ownHandler(n);
  };
  // Where a framework keeps a delegated handler is its own business, and it
  // moves between releases (the SPA's Svelte 5.57 build keeps `{click: fn}`
  // under a `Symbol(events)` key and none at `__click`, so a live
  // `<tr onclick>` read as inert). A DOM element carries
  // no own properties of its own — every IDL attribute lives on its
  // prototype — so whatever a framework hangs on the element itself is
  // read here, under any key, string or symbol: a function, a hoisted
  // `[fn, ...args]`, or an object holding one under a pointer event's name
  // (Svelte's own `Symbol(attributes)` / `Symbol(class)` bookkeeping holds
  // none, so it never reads as a handler). The limit: Svelte hangs a
  // dispatching wrapper there for `onclick={cond ? fn : undefined}` whatever
  // `cond` says, and that wrapper reads as live — so the SPA renders an
  // inert element with no handler, never an undefined one (measured
  // 2026-11-19 on a plain member's `thread-member-chip`).
  const handlerLike = (v) =>
    typeof v === 'function' || (Array.isArray(v) && typeof v[0] === 'function');
  const ownHandler = (n) => {
    for (const key of Reflect.ownKeys(n)) {
      let v;
      try { v = n[key]; } catch (_) { continue; }
      if (handlerLike(v)) return true;
      if (v && typeof v === 'object' && !(v instanceof Node)) {
        for (const ev of HANDLERS) {
          let h;
          try { h = v[ev]; } catch (_) { continue; }
          if (handlerLike(h)) return true;
        }
      }
    }
    return false;
  };
  const parentOf = (n) => {
    if (n.parentElement) return n.parentElement;
    const root = n.getRootNode();
    return root && root.host ? root.host : null;
  };
  const chainLive = (start) => {
    for (let n = start; n && n.nodeType === 1; n = parentOf(n)) {
      if (live(n)) return true;
    }
    return false;
  };
  if (chainLive(el)) return false;
  const r = el.getBoundingClientRect();
  const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
  if (hit && chainLive(hit)) return false;
  return true;
}
"""


def _inert_gesture_refusal(route: str, element_id: str, index: int) -> dict:
    """The structural refusal: 409, never 404 — the element WAS found; it
    carries no gesture. The phrase "not actuable" is the one tui, apple and
    windows answer, so `helpers/inert_refusal.py` classifies web with them."""
    return {
        "error": (
            f"{route}: {element_id}[{index}] is not actuable — nothing there takes "
            "a pointer gesture (convention 11: an agent never silently acks a "
            "command it did not carry out)"
        ),
        "status": 409,
        "id": element_id,
        "index": index,
    }


def _never_attached(loc) -> bool:
    """Whether `loc` resolves to nothing at all, asked only after an actuation
    gave up — so an element that exists but could not be driven (obstructed,
    never stable) still re-raises to the generic 500 path, a real bug."""
    try:
        return loc.count() == 0
    except Exception:
        return False


def _actuate(handler, route: str, req: dict, loc, act, trial=None) -> None:
    """Run `act`; answer 200, or one of the named refusals: the disabled 409
    when Playwright's actionability wait gave up on a control the UI has
    disabled; the inert 409 when `trial` (the same gesture with `trial=True` —
    the actionability wait without the act) passed but the pointer would land
    on nothing that takes it; 404 "could not find element" when the wait gave
    up on an element that never attached (the `/element/scroll-into-view`
    shape; it used to be Playwright's bare 500)."""
    element_id, index = req["id"], req.get("index", 0)
    try:
        if trial is not None:
            trial()
            if loc.evaluate(_INERT_GESTURE_JS):
                handler._respond(409, _inert_gesture_refusal(route, element_id, index))
                return
        act()
    except PlaywrightTimeoutError:
        if _found_disabled(loc):
            handler._respond(409, _disabled_actuation_refusal(route, element_id, index))
            return
        if _never_attached(loc):
            handler._respond(404, {"error": f"could not find element: {element_id!r}"})
            return
        raise
    handler._respond(200, {})


# `GET /registry` — the structured twin of `/element/*`: every VISIBLE
# `[data-testid]` element on the page as one record, so a caller can quantify
# over the whole frame (e2e-conventions.md convention 17 / point 17, whose text
# now lives in `e2e-systematic-ui-walks.md`) instead of grepping hand-picked
# ids. Mirrors apple's `AutomationRegistry.snapshot()` /
# `InProcessAutomationServer.swift`'s `/registry` handler field-for-field
# (`base.py::registry_snapshot`'s doc comment is the cross-app contract).
#
# One `page.evaluate()` round trip computes the whole frame client-side —
# doing this element-by-element over N Playwright round trips would be both
# slow and, worse, non-atomic (the frame could mutate between reads, the same
# hazard `/element/text`'s doc comment calls out for count-then-get).
#
# `index` MUST match what `_selector(id)).nth(index)` addresses, so it is
# computed the identical way: per-testid occurrence index among VISIBLE
# elements, document order — exactly what a scope step or an indexed action
# call resolves against.
# `POST /element/scroll-to-bottom-fraction` — place an element so that
# `fraction` of its height shows above its scroll container's bottom edge, by
# moving that container's real `scrollTop` (what the SPA's cue sampler reads),
# then measure the fraction reached. The container is the nearest ancestor that
# scrolls vertically, else the document's scrolling element — the same "nearest
# scrollable ancestor" the linux agent and the flaui bridge's measured
# `/element/scroll-into-view-fraction` use. `getBoundingClientRect` after the
# assignment forces layout, so the reading is the post-scroll geometry, and a
# clamp at either end of the list is measured, never assumed
# (`e2e-conventions.md` § Driver primitives → *Placing an element at a measured
# fraction*). Never Playwright's own scrolling, which aligns whole elements.
_SCROLL_TO_BOTTOM_FRACTION_JS = r"""
(el, fraction) => {
  function scroller(node) {
    for (let a = node.parentElement; a; a = a.parentElement) {
      const oy = getComputedStyle(a).overflowY;
      if ((oy === 'auto' || oy === 'scroll' || oy === 'overlay') && a.scrollHeight > a.clientHeight) {
        return a;
      }
    }
    return document.scrollingElement || document.documentElement;
  }
  const box = scroller(el);
  const isDoc = box === document.scrollingElement || box === document.documentElement;
  function band() {
    if (isDoc) return { top: 0, bottom: window.innerHeight };
    const r = box.getBoundingClientRect();
    return { top: r.top + box.clientTop, bottom: r.top + box.clientTop + box.clientHeight };
  }
  const before = el.getBoundingClientRect();
  if (before.height <= 0) return { error: 'the element has no height to place' };
  const vp = band();
  box.scrollTop += before.top - (vp.bottom - fraction * before.height);
  const after = el.getBoundingClientRect();
  const now = band();
  const visible = Math.max(0, Math.min(after.bottom, now.bottom) - Math.max(after.top, now.top));
  return { found: true, fraction: Math.min(1, visible / after.height) };
}
"""


# `in-viewport` on `GET /element/attr` — the same "nearest scrollable
# ancestor" as `_SCROLL_TO_BOTTOM_FRACTION_JS` above, read without scrolling.
_IN_VIEWPORT_JS = r"""
(el) => {
  let box = null;
  for (let a = el.parentElement; a; a = a.parentElement) {
    const oy = getComputedStyle(a).overflowY;
    if ((oy === 'auto' || oy === 'scroll' || oy === 'overlay') && a.scrollHeight > a.clientHeight) {
      box = a;
      break;
    }
  }
  let top = 0, bottom = window.innerHeight;
  if (box) {
    const r = box.getBoundingClientRect();
    top = r.top + box.clientTop;
    bottom = top + box.clientHeight;
  }
  const e = el.getBoundingClientRect();
  if (e.height <= 0 && e.width <= 0) return 'false';
  const mid = (e.top + e.bottom) / 2;
  return (mid >= top && mid <= bottom) ? 'true' : 'false';
}
"""


_REGISTRY_SNAPSHOT_JS = r"""
() => {
  function isVisible(el) {
    if (!el.isConnected) return false;
    const style = getComputedStyle(el);
    if (style.display === 'none' || style.visibility === 'hidden' || style.visibility === 'collapse') return false;
    const rect = el.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0;
  }
  const FORM_TAGS = new Set(['BUTTON', 'INPUT', 'SELECT', 'TEXTAREA', 'OPTION', 'OPTGROUP', 'FIELDSET']);
  const EDITABLE_TAGS = new Set(['INPUT', 'TEXTAREA', 'SELECT']);
  const ACTUABLE_TAGS = new Set(['BUTTON', 'A']);
  // An <input> whose type is a control, not a field: it is clicked, never typed
  // into — the shape tui (a toggle has no text field) and windows (Toggle or
  // Invoke pattern, no writable Value) publish. Read `editable`, the actuation
  // sweep would fill it and press Enter instead of clicking it.
  const CLICKED_INPUT_TYPES = new Set(['checkbox', 'radio', 'button', 'submit', 'reset', 'image']);
  const clickedInput = (el) => el.tagName === 'INPUT' && CLICKED_INPUT_TYPES.has((el.type || '').toLowerCase());

  const visible = Array.from(document.querySelectorAll('[data-testid]')).filter(isVisible);

  // `in_view`: `_IN_VIEWPORT_JS`'s rule — the element's vertical centre inside
  // its nearest vertically scrolling ancestor's visible band, else the
  // window's — measured in this same evaluate, so the frame record's frame
  // (`drivers/http_bridge.py::visible_ids`) is one read, never one per
  // element. The DOM keeps every rendered row attached, so `isVisible` alone
  // reads a row scrolled far out of view as shown. Scrollers are cached per
  // ancestor: the walk runs before every gesture.
  const scrollerOf = new Map();
  function scroller(el) {
    const seen = [];
    let box = null;
    for (let a = el.parentElement; a; a = a.parentElement) {
      if (scrollerOf.has(a)) { box = scrollerOf.get(a); break; }
      seen.push(a);
      const oy = getComputedStyle(a).overflowY;
      if ((oy === 'auto' || oy === 'scroll' || oy === 'overlay') && a.scrollHeight > a.clientHeight) {
        box = a;
        break;
      }
    }
    for (const a of seen) scrollerOf.set(a, box);
    return box;
  }
  function inView(el) {
    const box = scroller(el);
    let top = 0, bottom = window.innerHeight;
    if (box) {
      const r = box.getBoundingClientRect();
      top = r.top + box.clientTop;
      bottom = top + box.clientHeight;
    }
    const e = el.getBoundingClientRect();
    const mid = (e.top + e.bottom) / 2;
    return mid >= top && mid <= bottom;
  }

  // Per-testid occurrence index among the VISIBLE set, document order — the
  // same addressing `_selector(id).nth(index)` and every scope step use.
  const indexOf = new Map();
  const counters = new Map();
  for (const el of visible) {
    const id = el.getAttribute('data-testid');
    const idx = counters.get(id) || 0;
    indexOf.set(el, idx);
    counters.set(id, idx + 1);
  }

  // The ancestor `[data-testid]` chain, rendered as the wire DSL
  // (`post-card[1]/quoted-post`) — the descendant-scope steps a caller would
  // chain through `_scoped_root` to reach this element, outermost first.
  // Only ancestors that are THEMSELVES visible-and-indexed qualify: an
  // invisible ancestor is not a step any caller could actually address.
  function scopeOf(el) {
    const steps = [];
    let node = el.parentElement;
    while (node) {
      if (indexOf.has(node)) {
        steps.unshift(node.getAttribute('data-testid') + '[' + indexOf.get(node) + ']');
      }
      node = node.parentElement;
    }
    return steps.join('/');
  }

  // The same reading `/element/text` makes, so a record's text is what
  // `get_text(id, index)` would answer: a declared `data-test-text` first, a
  // field's value (a password as its bullet mask), a checkbox's label, else
  // the text content.
  function textOf(el) {
    if (el.hasAttribute('data-test-text')) return el.getAttribute('data-test-text');
    const t = el.tagName.toLowerCase();
    if (t === 'input' && (el.type === 'checkbox' || el.type === 'radio')) {
      return el.labels && el.labels.length ? (el.labels[0].textContent ?? '').trim() : '';
    }
    if (t === 'input' && el.type === 'password') return '•'.repeat((el.value ?? '').length);
    return (t === 'input' || t === 'textarea' || t === 'select') ? (el.value ?? '') : (el.textContent ?? '');
  }

  // The automation attributes `/element/attr` reads unprefixed (`state` is
  // `data-state`), minus the addressing and gating markers, plus the state the
  // DOM holds natively: a checkbox's `checked`, `aria-selected` as `selected`,
  // `aria-current` as `current` — what `is_current_choice` and a whole-frame
  // comparison read on the other apps' records.
  const NOT_STATE = new Set(['testid', 'test-text', 'offline-gate-declared']);
  function attrsOf(el) {
    const out = {};
    for (const a of Array.from(el.attributes)) {
      if (!a.name.startsWith('data-')) continue;
      const name = a.name.slice(5);
      if (!NOT_STATE.has(name)) out[name] = a.value;
    }
    if (el.tagName === 'INPUT' && (el.type === 'checkbox' || el.type === 'radio') && !('checked' in out)) {
      out.checked = el.checked ? 'true' : 'false';
    }
    const sel = el.getAttribute('aria-selected');
    if (sel !== null && !('selected' in out)) out.selected = sel;
    const cur = el.getAttribute('aria-current');
    if (cur !== null && cur !== 'false' && !('current' in out)) out.current = cur;
    return out;
  }

  return visible.map((el) => {
    const tag = el.tagName;
    const nativeDisabled = FORM_TAGS.has(tag) ? !!el.disabled : false;
    const rect = el.getBoundingClientRect();
    return {
      id: el.getAttribute('data-testid'),
      index: indexOf.get(el),
      // Mirrors /element/enabled's own is_visible() && is_enabled() — every
      // element here already passed the visibility filter above, so this is
      // exactly the disabled-cascade check (a fieldset-disabled descendant's
      // OWN .disabled IDL property already reflects the inherited state).
      enabled: !nativeDisabled,
      // Reads the `use:offlineGate` action's own marker (offline-gate.ts) —
      // NOT a tag-type guess — so this answers "did a call site's own
      // predicate ever reach this element", the apple-hazard distinction
      // (account-data-plane.md § Built — the apple leg) a tag check cannot
      // make: a plain unwired <button> and a wired-but-currently-enabled one
      // read identically by tag alone.
      declares_enabled: el.getAttribute('data-offline-gate-declared') === 'true',
      actuable: (ACTUABLE_TAGS.has(tag) && (tag !== 'A' || el.hasAttribute('href'))) || clickedInput(el),
      editable: EDITABLE_TAGS.has(tag) && !clickedInput(el),
      scope: scopeOf(el),
      // Same "x,y,w,h" spelling apple's /registry uses, so one parser (were
      // a caller to want one) serves both.
      frame: Math.round(rect.x) + ',' + Math.round(rect.y) + ',' + Math.round(rect.width) + ',' + Math.round(rect.height),
      text: textOf(el),
      attrs: attrsOf(el),
      in_view: inView(el),
    };
  });
}
"""


# `/element/attr?attr=text-runs` — see that arm. Walks the element's text nodes
# in document order; each run's `tags` are its `cm-md-*` ancestors below the
# element, each describing only the looks it changes from its parent (weight,
# family, font-size scale) plus its own left indent (padding + margin, px).
_TEXT_RUNS_JS = r"""
el => {
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  const runs = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const tags = [];
    for (let a = node.parentElement; a && a !== el; a = a.parentElement) {
      const names = Array.from(a.classList).filter(c => c.startsWith('cm-md-'));
      if (names.length === 0) continue;
      const cs = getComputedStyle(a);
      const ps = getComputedStyle(a.parentElement);
      const size = parseFloat(cs.fontSize), parentSize = parseFloat(ps.fontSize);
      const indent = parseFloat(cs.paddingLeft) + parseFloat(cs.marginLeft);
      tags.push({
        name: names.join(' '),
        weight: cs.fontWeight !== ps.fontWeight ? parseInt(cs.fontWeight, 10) : null,
        family: cs.fontFamily !== ps.fontFamily ? cs.fontFamily : null,
        scale: size !== parentSize ? size / parentSize : null,
        left_margin: indent > 0 ? indent : null,
        invisible: cs.display === 'none' || cs.visibility === 'hidden',
      });
    }
    runs.push({ text: node.data, tags });
  }
  return runs.length ? runs : null;
}
"""


# ---------------------------------------------------------------------------
# Self-diagnosis watchdog
# ---------------------------------------------------------------------------
# The server is single-threaded on purpose (Playwright's sync API is bound to
# the thread that started it), so a page-bound call that never returns takes
# `/health` down with it, and from outside a pegged bridge says nothing about
# WHY (`http_bridge._timeout_verdict`'s last branch). This daemon thread never
# touches Playwright: it reads the request line the server thread is in, the
# server thread's Python stack, and /proc for the bridge's descendant tree
# (the playwright node and every Chromium process: RSS and CPU seconds spent
# since the last look), and writes `[bridge-watchdog]` lines to stderr while
# one request has run past `_WATCHDOG_BUSY_S`, plus one `[bridge-sample]`
# line every `_WATCHDOG_SAMPLE_S` so a slow accumulation shows its trend. The
# driver drains stderr (`port_util.drain_pipes`) and prints the tail on a
# pegged verdict (`http_bridge._note_pegged`), so the next peg diagnoses
# itself (convention 6).
_WATCHDOG_TICK_S = 30.0
_WATCHDOG_BUSY_S = 60.0
_WATCHDOG_SAMPLE_S = 300.0

# The stuck-call ceiling. A page-bound Playwright call has no bound of its own
# (`page.evaluate` takes no timeout), so a page that never settles — a renderer
# spinning, or a promise that never resolves — held the one server thread for
# good: `/health` went silent with the listener still accepting, and the run
# ended on the pegged-streak abort (twice, hours into whole tier_2/3 web runs).
# Past this ceiling the watchdog first writes its diagnosis line, then SIGKILLs
# the bridge's Chromium browser process — the one kill Playwright answers: a
# killed renderer alone leaves the call pending (see `_crashed`), a closed
# browser fails it with "Target page, context or browser has been closed".
# The server thread frees, and its next page-bound request relaunches the
# browser with every page reopened where it was (`_relaunch_browser`; the
# pages' stores are gone, as across a machine wipe) — one failed test where
# the run used to die. A call stuck on a page whose renderer has crashed is cut
# loose at `_WATCHDOG_BUSY_S` instead: nothing will ever answer it. 420 s sits past the driver's longest ceiling
# (`drivers/web.py::HEAVY_BOOT_TIMEOUT_S`, 400 s, so a slow boot the driver is
# still waiting for is never cut short) and, with one tick of lateness, inside
# the driver's 90 s /health confirm poll after it, so that poll sees the bridge
# answer and the verdict is "alive", never "pegged".
_STUCK_CALL_CEILING_S = 420.0

_inflight_lock = threading.Lock()
_inflight: tuple[str, float] | None = None  # (request line, monotonic start)
_server_thread_id: int | None = None
_killed_for: float | None = None  # start time of the request already cut loose


def _note_inflight(requestline: str | None) -> None:
    global _inflight
    with _inflight_lock:
        _inflight = (requestline, time.monotonic()) if requestline else None


def _proc_children(pid: int) -> list[int]:
    kids: list[int] = []
    try:
        for task in os.listdir(f"/proc/{pid}/task"):
            with open(f"/proc/{pid}/task/{task}/children") as f:
                kids.extend(int(c) for c in f.read().split())
    except OSError:
        pass
    return kids


def _proc_tree(root: int) -> list[int]:
    out, todo = [], _proc_children(root)
    while todo:
        pid = todo.pop()
        out.append(pid)
        todo.extend(_proc_children(pid))
    return out


def _proc_stat(pid: int) -> tuple[str, int, float] | None:
    """(kind, rss MiB, cpu seconds) for one process, or None once it is gone.
    `kind` is Chromium's `--type=` (`renderer`, `gpu-process`, `utility`, …),
    `browser` for a headless_shell without one, else the executable's name."""
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            # Chromium rewrites its process title into one space-joined
            # string, so split on spaces too or `--type=` is never seen.
            argv = f.read().replace(b"\0", b" ").split()
        with open(f"/proc/{pid}/stat") as f:
            fields = f.read().rsplit(")", 1)[1].split()
        with open(f"/proc/{pid}/statm") as f:
            rss_pages = int(f.read().split()[1])
    except (OSError, IndexError, ValueError):
        return None
    exe = os.path.basename(argv[0].decode(errors="replace")) if argv else "?"
    kind = exe
    for arg in argv[1:]:
        if arg.startswith(b"--type="):
            kind = arg[len(b"--type="):].decode(errors="replace")
            break
    else:
        if "headless_shell" in exe or "chrom" in exe:
            kind = "browser"
    ticks = os.sysconf("SC_CLK_TCK")
    cpu = (int(fields[11]) + int(fields[12])) / ticks  # utime + stime
    rss = rss_pages * os.sysconf("SC_PAGE_SIZE") // (1 << 20)
    return kind, rss, cpu


def _tree_report(prev_cpu: dict[int, float], root: int | None = None) -> str:
    """One line over the bridge's descendants, grouped by kind: count, total
    RSS, and the CPU seconds spent since the previous report (the busiest
    single process named, so a spinning renderer is told from an idle one)."""
    groups: dict[str, list[int]] = {}
    busiest: tuple[float, int, str] = (0.0, 0, "")
    seen: dict[int, float] = {}
    for pid in _proc_tree(root or os.getpid()):
        st = _proc_stat(pid)
        if st is None:
            continue
        kind, rss, cpu = st
        delta = cpu - prev_cpu.get(pid, cpu)
        seen[pid] = cpu
        g = groups.setdefault(kind, [0, 0, 0.0])
        g[0] += 1
        g[1] += rss
        g[2] += delta
        if delta > busiest[0]:
            busiest = (delta, pid, kind)
    prev_cpu.clear()
    prev_cpu.update(seen)
    parts = [
        f"{kind} x{n} {rss}MiB +{cpu:.1f}s"
        for kind, (n, rss, cpu) in sorted(groups.items())
    ]
    if busiest[1]:
        parts.append(f"busiest pid {busiest[1]} ({busiest[2]}) +{busiest[0]:.1f}s")
    return "; ".join(parts) or "no descendants"


def _server_stack(depth: int = 6) -> str:
    import traceback

    frame = sys._current_frames().get(_server_thread_id or -1)
    if frame is None:
        return "?"
    frames = traceback.extract_stack(frame)[-depth:]
    return " <- ".join(
        f"{Path(f.filename).name}:{f.lineno} {f.name}" for f in reversed(frames)
    )


def _kill_browser() -> list[int]:
    """SIGKILL the Chromium browser process(es) under this bridge (their
    children follow); the pids killed."""
    killed = []
    for pid in _proc_tree(os.getpid()):
        st = _proc_stat(pid)
        if st is not None and st[0] == "browser":
            try:
                os.kill(pid, signal.SIGKILL)
                killed.append(pid)
            except OSError:
                pass
    return killed


def _watchdog_tick(prev_cpu: dict[int, float], now: float, last_sample: float) -> tuple[list[str], float]:
    """The lines one watchdog tick writes, and the new last-sample time."""
    global _killed_for
    with _inflight_lock:
        inflight = _inflight
    lines = []
    if inflight is not None and now - inflight[1] >= _WATCHDOG_BUSY_S:
        lines.append(
            f"[bridge-watchdog] {inflight[0]!r} busy {now - inflight[1]:.0f}s; "
            f"tree: {_tree_report(prev_cpu)}; server thread at: {_server_stack()}"
        )
        if _killed_for != inflight[1]:
            if now - inflight[1] >= _STUCK_CALL_CEILING_S:
                why = f"stuck past the {_STUCK_CALL_CEILING_S:.0f}s ceiling"
            elif _crashed:
                why = f"stuck after the renderer of page(s) {sorted(_crashed)} crashed"
            else:
                why = None
            if why:
                _killed_for = inflight[1]
                lines.append(
                    f"[bridge-watchdog] {inflight[0]!r} {why}: killed browser "
                    f"pids {_kill_browser()} to free the server thread"
                )
        return lines, last_sample
    if now - last_sample >= _WATCHDOG_SAMPLE_S:
        lines.append(
            f"[bridge-sample] pages {len(_pages)} contexts "
            f"{len({id(c) for c in _contexts.values()})}; "
            f"tree: {_tree_report(prev_cpu)}"
        )
        return lines, now
    return lines, last_sample


def _watchdog_loop() -> None:
    prev_cpu: dict[int, float] = {}
    last_sample = time.monotonic()
    while True:
        time.sleep(_WATCHDOG_TICK_S)
        try:
            lines, last_sample = _watchdog_tick(prev_cpu, time.monotonic(), last_sample)
        except Exception as exc:  # a diagnostic must never take the bridge down
            lines = [f"[bridge-watchdog] tick failed: {exc!r}"]
        for line in lines:
            print(line, file=sys.stderr, flush=True)


def _relaunch_browser() -> None:
    """The browser is gone (the watchdog's stuck-call kill, or a Chromium that
    died): launch a fresh one and reopen every page id the session holds, each
    in a fresh context of its own (a borrowed tab shares its owner's again),
    navigated back to where it was. The stores are gone — a machine wipe —
    and every page's console ring says so."""
    global _browser
    urls = {pid: page.url for pid, page in _pages.items()}
    _browser = _playwright.chromium.launch(
        timeout=_SESSION_LAUNCH_TIMEOUT_MS, **launch_kwargs(_playwright)
    )
    _crashed.clear()
    _cached_app_state.clear()
    owners = [pid for pid in _contexts if pid not in _borrowed_contexts]
    owner_of = {
        pid: next((o for o in owners if _contexts[o] is _contexts[pid]), None)
        for pid in _borrowed_contexts
    }
    for pid in owners:
        kwargs = _session_context_kwargs if pid == "1" else _CONTEXT_KWARGS
        _contexts[pid] = _browser.new_context(**kwargs)
        if pid == "1" and _session_push_endpoint:
            _contexts[pid].add_init_script(_push_stand_in_js(_session_push_endpoint))
    for pid, owner in owner_of.items():
        _contexts[pid] = _contexts[owner] if owner else _browser.new_context(**_CONTEXT_KWARGS)
    for pid, url in urls.items():
        page = _contexts[pid].new_page()
        _pages[pid] = page
        _console_append(pid, f"[bridge] browser relaunched after it was killed or died "
                             f"(page was at {url}; its store is gone)")
        _attach_console_capture(page, pid)
        _attach_download_capture(page, pid)
        if url and url != "about:blank":
            try:
                page.goto(url, timeout=_SESSION_NAV_TIMEOUT_MS)
            except Exception as exc:
                _console_append(pid, f"[bridge] relaunch navigation failed: {exc}")


def _start_watchdog() -> None:
    global _server_thread_id
    _server_thread_id = threading.get_ident()
    threading.Thread(target=_watchdog_loop, name="bridge-watchdog", daemon=True).start()


# ---------------------------------------------------------------------------
# HTTP handler
# ---------------------------------------------------------------------------
class BridgeHandler(BaseHTTPRequestHandler):
    """Handles the bridge HTTP API."""

    def log_message(self, format, *args):
        pass  # suppress request logs

    def handle_one_request(self):
        # Wrap the parse + dispatch so the watchdog can name the request the
        # server thread is in (`parse_request` below sets it, this clears it).
        try:
            super().handle_one_request()
        finally:
            _note_inflight(None)

    def parse_request(self):
        ok = super().parse_request()
        if ok:
            _note_inflight(self.requestline)
        return ok

    def _read_json(self) -> dict:
        length = int(self.headers.get("Content-Length", 0))
        if length == 0:
            return {}
        return json.loads(self.rfile.read(length))

    def _respond(self, status: int, data: dict) -> None:
        body = json.dumps(data).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _query(self) -> dict[str, str]:
        qs = parse_qs(urlparse(self.path).query)
        return {k: v[0] for k, v in qs.items()}

    def _route_path(self) -> str:
        return urlparse(self.path).path

    @staticmethod
    def _parse_scope(source: dict) -> list[dict] | None:
        raw = source.get("scope")
        if not raw:
            return None
        if isinstance(raw, str):
            return json.loads(raw)
        return raw

    def _require_page(self, source: dict | None = None) -> Page:
        pid = str((source or {}).get("page") or "1")
        if _browser is not None and not _browser.is_connected():
            _relaunch_browser()
        page = _pages.get(pid)
        if page is None:
            raise RuntimeError(
                f"No active page '{pid}'. POST /session first (POST /page for twins)."
            )
        return page

    # --- GET routes ---

    def do_GET(self):  # noqa: N802
        route = self._route_path()
        try:
            if route == "/health":
                self._respond(200, {"ready": True, "platform": "web", "version": "1.0.0"})

            elif route == "/clipboard/text":
                # The browser's real async clipboard, read the way a page would —
                # never an intercepted `writeText` call (that would witness the
                # SPA's intent, not what landed). Chromium gates `readText` on
                # the `clipboard-read` permission (`_CONTEXT_KWARGS` grants it)
                # and on a focused document, so focus the page first.
                # The windows twin is the FlaUI bridge's GET /clipboard/text.
                q = self._query()
                page = self._require_page(q)
                page.bring_to_front()
                text = page.evaluate(
                    "async () => { try { return await navigator.clipboard.readText(); }"
                    " catch (e) { return null; } }"
                )
                self._respond(200, {"text": text or None})

            elif route == "/element/text":
                q = self._query()
                page = self._require_page(q)
                eid = q.get("id", "")
                idx = int(q.get("index", "0"))
                root = _scoped_root(page, self._parse_scope(q))
                # Honor the cross-app get_text contract: on a form *field*
                # (<input>/<textarea>/<select>) the "text" is its current
                # value, not its (always-empty) text content — matching how the
                # GTK / XCUITest / AT-SPI drivers report a field's contents.
                # Everything else (including <button>, which has a `.value`
                # property that defaults to "" and would otherwise shadow its
                # visible label) reports textContent — a button's cross-app
                # "text" is its label, the same as GTK/XCUITest return. A
                # checkbox or radio is a button in this sense: its `.value` is
                # the constant "on", so it reports its <label>'s text, as a GTK
                # CheckButton reports its label. A password field reports a
                # same-length bullet mask, never its value — the masking
                # contract of the `unlock` page and the credential-store
                # modal (ui.yaml), which tui's registry keeps the same way.
                #
                # Bound the wait to 3s (not Playwright's 30s default) and treat a
                # transient miss as "". The shared count-then-get_text read pattern
                # (drivers/base.count() + per-index get_text in actions.*.patterns())
                # is NOT atomic: a list mutating between the count() round-trip and
                # a get_text(i) round-trip (e.g. a row deleted mid-poll on the
                # mail-aliases page, exercised by wait_for_pattern_gone) leaves
                # nth(i) transiently out of range. A present element evaluates in
                # <100ms so the bound never bites a real read; an out-of-range
                # index fails fast to "" instead of hanging 30s, letting the
                # caller's poll retry — matching the race-tolerant behavior the
                # GTK/AT-SPI drivers already have.
                try:
                    # An explicit `data-test-text` declaration wins over the
                    # inference below — the web peer of linux's
                    # `testid::set_test_text` and android's declared semantics
                    # text, for a container whose text content would fold its
                    # buttons' captions into the read (the pull-back confirm's
                    # title, consequence and preflight lines, one per line).
                    text = root.locator(_selector(eid)).nth(idx).evaluate(
                        "el => { if (el.hasAttribute('data-test-text'))"
                        " return el.getAttribute('data-test-text');"
                        " const t = el.tagName.toLowerCase();"
                        " if (t === 'input' && (el.type === 'checkbox' || el.type === 'radio'))"
                        " return el.labels && el.labels.length"
                        " ? (el.labels[0].textContent ?? '').trim() : '';"
                        " if (t === 'input' && el.type === 'password')"
                        " return '•'.repeat((el.value ?? '').length);"
                        " return (t === 'input' || t === 'textarea' || t === 'select')"
                        " ? (el.value ?? '') : (el.textContent ?? ''); }",
                        timeout=3000,
                    )
                except PlaywrightTimeoutError:
                    text = ""
                self._respond(200, {"text": text or ""})

            elif route == "/element/visible":
                q = self._query()
                page = self._require_page(q)
                eid = q.get("id", "")
                root = _scoped_root(page, self._parse_scope(q))
                # `.first`: an unscoped `is_visible` on an indexed id (e.g.
                # `recipient-picker-chip` with two chips accepted) otherwise hits
                # Playwright's strict-mode "resolved to N elements" error. The
                # native bridges report visibility of the first match; mirror
                # that. Scoped queries (`[i]`) still target the exact element.
                visible = root.locator(_selector(eid)).first.is_visible()
                self._respond(200, {"visible": visible})

            elif route == "/element/count":
                q = self._query()
                page = self._require_page(q)
                eid = q.get("id", "")
                root = _scoped_root(page, self._parse_scope(q))
                count = root.locator(_selector(eid)).count()
                self._respond(200, {"count": count})

            elif route == "/element/enabled":
                # An element is "enabled" if it's both visible and not
                # marked disabled (HTML `disabled` attribute or
                # aria-disabled="true"). Mirrors how XCUITest /
                # AT-SPI / FlaUI report enabledness.
                q = self._query()
                page = self._require_page(q)
                eid = q.get("id", "")
                root = _scoped_root(page, self._parse_scope(q))
                # `.first` for the same strict-mode reason as /element/visible:
                # an indexed id with 2+ matches must not raise "resolved to N
                # elements". Mirrors the native bridges (first match).
                loc = root.locator(_selector(eid)).first
                enabled = loc.is_visible() and loc.is_enabled()
                self._respond(200, {"enabled": enabled})

            elif route == "/element/attr":
                # Read a named attribute. Tries plain `attr` first, then
                # falls back to `data-attr` so callers can use unprefixed
                # names ("state" matches `data-state`).
                q = self._query()
                page = self._require_page(q)
                eid = q.get("id", "")
                attr = q.get("attr", "")
                root = _scoped_root(page, self._parse_scope(q))
                # `index` picks among matches, exactly as `/element/text` and
                # every actuation route take it — the cross-app `get_attr`
                # contract (`drivers/base.py::get_attr`), which the driver has
                # always sent. This route read `.first` instead, so EVERY
                # indexed attribute read on web silently answered element 0's
                # attribute: found 2026-09-12 by the room journeys' first web
                # run, where `thread-member-chip[1]`'s `role` read back as
                # chip 0's `owner` and `room-owner-transfer-button[1]`'s
                # `checked` as row 0's `false`. Unlike `/element/visible`'s
                # deliberate first-match (native parity for an UNINDEXED
                # read), an attribute read names its element — `.nth` is as
                # strict-mode-safe as `.first`.
                loc = root.locator(_selector(eid)).nth(int(q.get("index", "0")))
                if attr == "disabled":
                    # `disabled` ← `is_disabled()`, not a raw attribute read —
                    # mirrors the GTK bridge's `disabled` ← `!is_sensitive()`
                    # (`fauna-linux/src/automation/agent.rs`), the shared
                    # cross-platform `get_attr(id, "disabled")` contract every
                    # action-layer caller relies on. A raw
                    # `get_attribute("disabled")` would break that contract: a
                    # real HTML boolean `disabled` attribute serializes to
                    # `""` when present (not `None`), so it would never reach
                    # the `data-disabled` fallback below and would read as
                    # "not disabled" regardless of actual state.
                    value = "true" if loc.is_disabled() else "false"
                elif attr == "options":
                    # The full list of option TEXTS this render painted for a
                    # native `<select>` — not just the selected one — JSON-
                    # encoded so `drivers/base.py::option_texts` can assert
                    # the whole set is pairwise distinct, which a single
                    # selected-value read-back cannot do (two colliding
                    # options read back identically once one is picked).
                    # `null` (not `[]`) for a non-<select> element, mirroring
                    # `/element/select`'s own `offered` probe above — an
                    # empty list means "a real <select> with zero options",
                    # which is a different fact.
                    offered = loc.evaluate(
                        "el => el.options ? Array.from(el.options).map(o => o.textContent) : null"
                    )
                    value = json.dumps(offered) if offered is not None else None
                elif attr == "selected-text":
                    # The SELECTED option's painted text — what every native
                    # bridge's `get_text` already answers for a picker, while
                    # web's `get_text` answers the `<option value>`. A caller
                    # comparing the selection against the `options` set above
                    # needs both read in one vocabulary (the task-delegation
                    # picker: a foreign pin's value is a full participant hex,
                    # its painted label a short one). `null` for a non-<select>.
                    value = loc.evaluate(
                        "el => el.options && el.selectedIndex >= 0"
                        " ? el.options[el.selectedIndex].textContent : null"
                    )
                elif attr == "text-runs":
                    # The compose field's STYLING as the page APPLIED it — the
                    # web twin of linux's `text-runs` (`fauna-linux/src/automation/
                    # agent.rs`), same JSON shape: one record per rendered text
                    # node, its text and one tag per `cm-md-*` ancestor carrying
                    # the looks that ancestor SETS (a look equal to its parent's is
                    # `null`, so a default never reads as a style). Read off the
                    # computed style of the live DOM, never recomputed from the
                    # shared decoration plan: the question is whether the editor
                    # painted the styling. `null` for an element with no text.
                    runs = loc.evaluate(_TEXT_RUNS_JS)
                    value = json.dumps(runs) if runs is not None else None
                elif attr == "in-viewport":
                    # The web twin of linux's and tui's `in-viewport`
                    # (`drivers/base.py::in_viewport` owns the contract):
                    # "true" when the WHOLE element's vertical centre lies
                    # inside the visible band of its nearest vertically
                    # scrolling ancestor (else the window). `null` for an
                    # element that is not on the page, so the driver fails
                    # loudly instead of reading it as out of view.
                    value = loc.evaluate(_IN_VIEWPORT_JS) if loc.count() else None
                else:
                    # `data-<attr>` WINS over a same-named real attribute.
                    #
                    # The convenience used to be a fallback — raw first, the
                    # `data-` twin only when the raw read came back `None`.
                    # That makes the twin UNREACHABLE for exactly the names
                    # where it matters most, because a real HTML/ARIA
                    # attribute of that name is never `None`: the room model's
                    # cross-app contract asks a driver for `class` on
                    # `thread-room-class` (`end-to-end | community |
                    # transport-only`) and `role` on `thread-member-chip[i]`
                    # (`owner | admin | member`), and on web those names are
                    # already taken by the CSS class list and by the chip's
                    # ARIA `role="button"`. A fallback would have handed every
                    # room journey `"room-class"` and `"button"` — silently,
                    # and only on this one app.
                    #
                    # Preferring the prefixed name is strictly more correct: a
                    # `data-` attribute exists only because a painter put it
                    # there FOR a driver, while the bare name may mean
                    # something to the browser. It changes a read only where
                    # an element carries both, which no element did before the
                    # room model. (`disabled` never reaches here — it is
                    # answered from `is_disabled()` above, the shared
                    # cross-platform contract.)
                    value = None
                    if not attr.startswith("data-"):
                        value = loc.get_attribute(f"data-{attr}")
                    if value is None and attr == "checked":
                        # A native checkbox/radio with no `data-checked`
                        # answers its LIVE state, as `_REGISTRY_SNAPSHOT_JS`'s
                        # `attrsOf` does: Svelte's `checked={…}` and
                        # `bind:checked` set the DOM property, never the HTML
                        # attribute, so a raw `getAttribute("checked")` read
                        # `None` on every bound box — the admin mail toggle
                        # and the DNS buy-domain box. An `aria-checked` switch
                        # answers that.
                        value = loc.evaluate(
                            "el => (el.tagName === 'INPUT' && (el.type === 'checkbox'"
                            " || el.type === 'radio')) ? (el.checked ? 'true' : 'false')"
                            " : el.getAttribute('aria-checked')"
                        ) if loc.count() else None
                    if value is None:
                        value = loc.get_attribute(attr)
                self._respond(200, {"value": value})

            elif route == "/registry":
                q = self._query()
                page = self._require_page(q)
                elements = page.evaluate(_REGISTRY_SNAPSHOT_JS)
                self._respond(200, {"elements": elements})

            elif route == "/app/commands":
                if not _command_queue:
                    self._respond(204, {})
                else:
                    self._respond(200, _command_queue.pop(0))

            elif route == "/page/console":
                # The captured browser console + pageerror ring for a page id.
                # Deliberately allowed for a KILLED page (its buffer survives
                # until /page DELETE or session close): the crash journeys read
                # it after the post-kill boot wedges.
                q = self._query()
                pid = str(q.get("page") or "1")
                live = _pages.get(pid)
                if live is not None:
                    # The sync API only dispatches queued events while a
                    # Playwright call is in flight — pump once so messages
                    # logged since the last bridge call reach the ring.
                    try:
                        live.evaluate("1")
                    except Exception:
                        pass
                self._respond(200, {
                    "lines": list(_console_logs.get(pid) or []),
                    # How many lines the ring has evicted. The driver turns a
                    # non-zero count into a leading warning line, so an absent
                    # line is never read as proof it was never logged.
                    "dropped": _console_dropped(pid),
                    # Whether this page's renderer has crashed (Playwright's
                    # `crash` event). Read by the driver BEFORE each close
                    # (convention 6's close rider, `drivers/web.py`).
                    "crashed": pid in _crashed,
                })

            elif route == "/app/state":
                q = self._query()
                state = _cached_app_state.get(str(q.get("page") or "1"))
                if not state:
                    self._respond(204, {})
                else:
                    self._respond(200, state)

            else:
                self._respond(404, {"error": f"Unknown route: GET {route}"})

        except RuntimeError as e:
            self._respond(500, {"error": str(e)})
        except Exception as e:
            self._respond(500, {"error": str(e)})

    # --- POST routes ---

    def do_POST(self):  # noqa: N802
        route = self._route_path()
        try:
            if route == "/session":
                self._handle_session_create()

            elif route == "/page":
                self._handle_page_create()

            elif route == "/page/kill":
                self._handle_page_kill()

            elif route == "/page/relaunch":
                self._handle_page_relaunch()

            elif route == "/page/seed-factory-reset":
                self._handle_seed_factory_reset()

            elif route == "/element/click":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                _actuate(self, "click", req, loc, loc.click,
                         trial=lambda: loc.click(trial=True))

            elif route == "/element/double_click":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                _actuate(self, "double-click", req, loc, loc.dblclick,
                         trial=lambda: loc.dblclick(trial=True))

            elif route == "/element/type":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                root.locator(_selector(req["id"])).nth(req.get("index", 0)).press_sequentially(req["text"])
                self._respond(200, {})

            elif route == "/element/clear":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                _actuate(self, "clear", req, loc, loc.clear)

            elif route == "/element/scroll-into-view":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                try:
                    loc.scroll_into_view_if_needed()
                except PlaywrightTimeoutError:
                    # A genuinely absent element (never attached) times out here
                    # exactly like `_actuate`'s actionability wait does — report
                    # it as "not found" (404), the one status `_post` maps to
                    # `LookupError`, so `is_visible_scrolled` (which only
                    # degrades to a plain `is_visible` read on
                    # `NotImplementedError`/`LookupError`/`TimeoutError`) can
                    # reach its documented "never masks a genuinely absent
                    # element" answer instead of a bare 500 (`RuntimeError`
                    # client-side) propagating past every caller. An element that DOES exist but still
                    # can't be scrolled into view (obstructed, detached
                    # container, …) is a real bug, so that case still re-raises
                    # to the generic 500 path.
                    if loc.count() == 0:
                        self._respond(404, {"error": f"could not find element: {req['id']!r}"})
                        return
                    raise
                self._respond(200, {"found": True})

            elif route == "/element/scroll-to-bottom-fraction":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                fraction = float(req.get("fraction", -1))
                if not 0.0 <= fraction <= 1.0:
                    self._respond(400, {"error": f"fraction {fraction!r} is not in 0..=1"})
                    return
                if loc.count() == 0:
                    self._respond(404, {"error": f"could not find element: {req['id']!r}"})
                    return
                reply = loc.evaluate(_SCROLL_TO_BOTTOM_FRACTION_JS, fraction)
                self._respond(200 if reply.get("found") else 500, reply)

            elif route == "/element/key":
                # Focus the element, then dispatch a single named keypress.
                # Key names follow web KeyboardEvent.key — Playwright's
                # keyboard.press takes the same convention.
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                loc.focus()
                page.keyboard.press(req["key"])
                self._respond(200, {})

            elif route == "/page/viewport":
                # Size the page's viewport — the browser window the SPA's one
                # width observer (`#lib/layout`) measures — so a driver-level
                # walk crosses the layout classes (`drivers/web.py::
                # set_window_size`; `docs/goal/ui/README.md` § Navigation model).
                req = self._read_json()
                page = self._require_page(req)
                width, height = int(req["width"]), int(req["height"])
                if width < 1 or height < 1:
                    self._respond(400, {"error": f"viewport {width}x{height} is not a size"})
                    return
                page.set_viewport_size({"width": width, "height": height})
                self._respond(200, {"width": width, "height": height})

            elif route == "/keyboard/press":
                # Bare keypress with NO prior focus — unlike /element/key
                # above (which `loc.focus()`s the target first, and would
                # therefore always restart the tab order from that element
                # rather than advance it), this is the correct primitive for
                # driving keyboard-focus TRAVERSAL (Tab / Shift+Tab) from
                # wherever focus already sits. Used by `drivers/web.py`'s
                # `focus_move`/`switch_pane` — convention 17 layer (c)'s
                # driver-level walk vocabulary
                # (`e2e-systematic-ui-walks.md` § web leg).
                req = self._read_json()
                page = self._require_page(req)
                page.keyboard.press(req["key"])
                self._respond(200, {})

            elif route == "/element/select-text":
                # Select the element's text the way a person does — a real mouse
                # drag from just inside its left edge to just inside its right
                # edge — and answer what the page's selection holds afterwards
                # (`drivers/base.py::is_text_selectable`; `docs/goal/ui/README.md`
                # § Text the person reads can be copied). A JS `Range` would
                # select text a `user-select: none` rule forbids the person to
                # select, so only the gesture is the witness. The mouse is
                # released inside the element, so a row whose click acts receives
                # the click that ends the drag exactly as it would from a person.
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                if loc.count() == 0:
                    self._respond(404, {"error": f"could not find element: {req['id']!r}"})
                    return
                loc.scroll_into_view_if_needed()
                box = loc.bounding_box()
                if not box or box["width"] < 4 or box["height"] < 2:
                    self._respond(200, {"selected": "", "box": box})
                    return
                y = box["y"] + box["height"] / 2
                page.evaluate("() => window.getSelection()?.removeAllRanges()")
                page.mouse.move(box["x"] + 1, y)
                page.mouse.down()
                page.mouse.move(box["x"] + box["width"] - 1, y, steps=8)
                page.mouse.up()
                selected = page.evaluate("() => (window.getSelection()?.toString() ?? '')")
                self._respond(200, {"selected": selected})

            elif route == "/page/selection":
                # The page's current text selection, as `Selection.toString()`.
                req = self._read_json()
                page = self._require_page(req)
                selected = page.evaluate("() => (window.getSelection()?.toString() ?? '')")
                self._respond(200, {"selected": selected})

            elif route == "/element/download":
                # Click `id` and capture the browser download it triggers (e.g.
                # `snapshot-file-download-button`, backups.md § Single-file byte
                # download) — Playwright's `expect_download` context manager must
                # wrap the click itself, so this can't be composed from the plain
                # `/element/click` route. Returns the downloaded bytes base64'd
                # (JSON has no binary payload) + the suggested filename.
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                with page.expect_download() as download_info:
                    loc.click()
                download = download_info.value
                data = Path(download.path()).read_bytes()
                self._respond(200, {
                    "filename": download.suggested_filename,
                    "data_b64": base64.b64encode(data).decode("ascii"),
                })

            elif route == "/downloads/collect":
                # Save the downloads this page has started so far and answer
                # the directory they are in (`_collect_downloads`).
                req = self._read_json()
                page = self._require_page(req)
                pid = str(req.get("page") or "1")
                self._respond(200, {"dir": _collect_downloads(page, pid)})

            elif route == "/screenshot":
                req = self._read_json()
                page = self._require_page(req)
                SCREENSHOT_DIR.mkdir(parents=True, exist_ok=True)
                path = SCREENSHOT_DIR / f"{req.get('name', 'screenshot')}.png"
                page.screenshot(path=path)
                self._respond(200, {"path": str(path)})

            elif route == "/webauthn/virtual-authenticator":
                self._handle_virtual_authenticator()

            elif route == "/navigate":
                req = self._read_json()
                page = self._require_page(req)
                page.goto(req["url"])
                self._respond(200, {})

            elif route == "/execute":
                req = self._read_json()
                page = self._require_page(req)
                if req.get("across_navigation"):
                    result = evaluate_across_navigation(
                        page, req["script"], req.get("arg"),
                        float(req.get("navigation_budget_s", 60)),
                    )
                elif req.get("navigates"):
                    result = evaluate_that_navigates(page, req["script"], req.get("arg"))
                else:
                    result = page.evaluate(req["script"], req.get("arg"))
                self._respond(200, {"result": result})

            elif route == "/element/fill":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                try:
                    loc.clear()
                except Exception:
                    # Range/number inputs don't support clear() — fill() handles replacement.
                    pass
                loc.fill(req["text"])
                self._respond(200, {})

            elif route == "/element/select":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                loc = root.locator(_selector(req["id"])).nth(req.get("index", 0))
                # Refuse a value this render never offered, EXPLICITLY — the
                # twin rule of convention 11 (a picker refuses a value the frame
                # did not offer). `select_option` alone already refuses, but by
                # burning its full 30 s timeout and then reporting "did not find
                # some options" without naming what WAS offered — a slow,
                # non-self-diagnosing refusal (convention 6). Reading the option
                # values first turns it into an immediate 409 that says exactly
                # what happened, matching tui's shape and the driver's
                # `SelectOptionNotOffered`.
                # `null` (not `[]`) when the element is not a native <select>:
                # a custom picker has no readable option list here, and an empty
                # list would mean "offers nothing", which would refuse every
                # value on it. A real <select> with zero options DOES return `[]`
                # and correctly refuses.
                # A caller may name the option by its painted LABEL — the one
                # spelling every app shares (a native picker offers only the
                # label; web's `<option value="Mbox">` also carries a wire
                # value). The label resolves to its option's value here, so a
                # cross-app action passes `S.<key>` text on web unchanged.
                options = loc.evaluate(
                    "el => el.options ? Array.from(el.options).map("
                    "o => ({value: o.value, text: (o.textContent || '').trim()})) : null"
                )
                offered = None if options is None else [o["value"] for o in options]
                if isinstance(options, list) and req["value"] not in offered:
                    by_label = [o["value"] for o in options if o["text"] == req["value"]]
                    if by_label:
                        req["value"] = by_label[0]
                if isinstance(offered, list) and req["value"] not in offered:
                    # The disabled refusal outranks this one (tui's ordering,
                    # `e2e-conventions.md` § convention 11): a disabled
                    # picker's option list is routinely empty for the very
                    # reason it is disabled, and "not offered" would send the
                    # reader hunting an option list that was never the problem.
                    if _found_disabled(loc):
                        self._respond(409, _disabled_actuation_refusal(
                            "select", req["id"], req.get("index", 0)))
                        return
                    self._respond(409, {"error": (
                        f"select target {req['value']!r} is not offered by "
                        f"{req['id']!r} — this render painted "
                        f"[{', '.join(map(str, offered))}]"
                    )})
                    return
                _actuate(self, "select", req, loc,
                         lambda: loc.select_option(value=req["value"]))

            elif route == "/element/set_input_files":
                req = self._read_json()
                page = self._require_page(req)
                root = _scoped_root(page, self._parse_scope(req))
                files = _file_payloads(req["files"])
                root.locator(_selector(req["id"])).nth(req.get("index", 0)).set_input_files(files)
                self._respond(200, {})

            elif route == "/app/commands":
                req = self._read_json()
                _command_queue.append(req)
                self._respond(201, {"queued": True})

            elif route == "/app/state":
                req = self._read_json()
                _cached_app_state[str(req.pop("page", None) or "1")] = req
                self._respond(200, {"received": True})

            else:
                self._respond(404, {"error": f"Unknown route: POST {route}"})

        except RuntimeError as e:
            self._respond(500, {"error": str(e)})
        except Exception as e:
            code = 404 if "could not find" in str(e).lower() else 500
            self._respond(code, {"error": str(e)})

    # --- DELETE routes ---

    def do_DELETE(self):  # noqa: N802
        route = self._route_path()
        if route == "/session":
            self._handle_session_close()
        elif route == "/page":
            self._handle_page_close()
        else:
            self._respond(404, {"error": f"Unknown route: DELETE {route}"})

    # --- Session management ---

    @staticmethod
    def _close_all_pages() -> None:
        global _playwright, _browser
        for page in list(_pages.values()):
            try:
                page.close()
            except Exception:
                pass
        _pages.clear()
        # A borrowed context appears under several page ids; `ctx.close()` is
        # wrapped, so the duplicate close is harmless, but dropping the borrows
        # first keeps the teardown honest about what it owns.
        for pid in list(_borrowed_contexts):
            _contexts.pop(pid, None)
        _borrowed_contexts.clear()
        for ctx in list(_contexts.values()):
            try:
                ctx.close()
            except Exception:
                pass
        _contexts.clear()
        _cached_app_state.clear()
        _console_logs.clear()
        _webauthn_sessions.clear()
        _crashed.clear()
        if _browser:
            _browser.close()
            _browser = None
        if _playwright:
            _playwright.stop()
            _playwright = None

    def _handle_session_create(self) -> None:
        global _playwright, _browser, _next_page_id
        global _session_context_kwargs, _session_push_endpoint
        req = self._read_json()
        url = req.get("url", "")
        # Optional BCP-47 locale (e.g. "en-GB") — drives `navigator.language`
        # and every `Intl` API a page reads off it, including
        # `Intl.Locale.getWeekInfo` (web's locale week-start probe,
        # `weekStart.ts`). Absent by default so
        # every other caller's context is byte-identical to before this
        # field existed.
        locale = req.get("locale")
        # Optional push-service stand-in endpoint (`_push_stand_in_js`): absent
        # by default, so every other caller's context is unchanged.
        push_endpoint = req.get("push_service_stand_in")

        # Close any existing session
        self._close_all_pages()

        _playwright = sync_playwright().start()
        _browser = _playwright.chromium.launch(
            timeout=_SESSION_LAUNCH_TIMEOUT_MS, **launch_kwargs(_playwright)
        )
        # An explicit context (rather than `new_page()`'s implicit one) so the
        # primary page and any /page twins are uniform: one context per page.
        context_kwargs = dict(_CONTEXT_KWARGS)
        if locale:
            context_kwargs["locale"] = locale
        _session_context_kwargs, _session_push_endpoint = context_kwargs, push_endpoint
        _contexts["1"] = _browser.new_context(**context_kwargs)
        if push_endpoint:
            _contexts["1"].add_init_script(_push_stand_in_js(push_endpoint))
        _pages["1"] = _contexts["1"].new_page()
        _console_logs.pop("1", None)  # a fresh session starts a fresh log
        _attach_console_capture(_pages["1"], "1")
        _forget_downloads()
        _attach_download_capture(_pages["1"], "1")
        _next_page_id = 2
        if url:
            _pages["1"].goto(url, timeout=_SESSION_NAV_TIMEOUT_MS)

        self._respond(201, {"session_id": "1"})

    def _handle_page_create(self) -> None:
        """Open an additional page. Body: {"url": ...} (optional initial
        navigation), {"share_context": "<page id>"} (optional). Responds with the
        page id every subsequent request can address via `page`.

        Two genuinely different things, and the distinction is the whole point:

        * **Default — its OWN BrowserContext** (isolated localStorage/IndexedDB):
          a second *device* sharing the one snap-locked Chromium.
        * **`share_context`** — a second **TAB** of an existing page's context,
          so the two pages share one origin store exactly as two real tabs do.
          This is the only shape that can exercise web's concurrent-instances
          leg (`account-scoping.md` § Concurrent instances → *Web*): the tabs
          share `localStorage`, so a per-tab account pin is the mechanism under
          test, and an isolated twin would trivially "pass" by never sharing
          anything in the first place.
        """
        global _next_page_id
        req = self._read_json()
        if _browser is None:
            raise RuntimeError("No active session. POST /session first.")
        pid = str(_next_page_id)
        _next_page_id += 1
        share = str(req.get("share_context") or "")
        if share:
            owner_ctx = _contexts.get(share)
            if owner_ctx is None:
                raise RuntimeError(
                    f"No BrowserContext for page '{share}' to share; "
                    "create that page first."
                )
            _contexts[pid] = owner_ctx
            # The context belongs to `share`, so closing THIS page must not take
            # the owner's store down with it (and `_close_all_pages` would
            # otherwise close the same context twice).
            _borrowed_contexts.add(pid)
        else:
            _contexts[pid] = _browser.new_context(**_CONTEXT_KWARGS)
        _pages[pid] = _contexts[pid].new_page()
        _attach_console_capture(_pages[pid], pid)
        _attach_download_capture(_pages[pid], pid)
        url = req.get("url", "")
        if url:
            _pages[pid].goto(url)
        self._respond(201, {"page_id": pid})

    def _handle_virtual_authenticator(self) -> None:
        """Attach a virtual WebAuthn authenticator to a page over CDP — a
        platform authenticator (internal transport, resident keys, user
        verification that always passes, presence simulated) offering the PRF
        extension when ``has_prf`` (default true). Measured 2026-10-19 on
        Chromium 148: PRF is offered on a named host (``localhost``), and every
        ceremony on an IP-literal origin is refused (`web.md` § Identity store at
        rest → *A passkey wrap*). Body: ``{"page", "has_prf"}``; responds
        ``{"authenticator_id"}``. One per page: a second call replaces nothing
        and 409s."""
        req = self._read_json()
        pid = str(req.get("page") or "1")
        page = self._require_page(req)
        if pid in _webauthn_sessions:
            self._respond(409, {"error": f"page '{pid}' already has a virtual authenticator"})
            return
        cdp = page.context.new_cdp_session(page)
        cdp.send("WebAuthn.enable")
        added = cdp.send("WebAuthn.addVirtualAuthenticator", {"options": {
            "protocol": "ctap2",
            "transport": "internal",
            "hasResidentKey": True,
            "hasUserVerification": True,
            "isUserVerified": True,
            "automaticPresenceSimulation": True,
            "hasPrf": bool(req.get("has_prf", True)),
        }})
        _webauthn_sessions[pid] = cdp
        self._respond(200, {"authenticator_id": added["authenticatorId"]})

    def _handle_page_close(self) -> None:
        pid = str(self._query().get("page") or "")
        _webauthn_sessions.pop(pid, None)
        page = _pages.pop(pid, None)
        ctx = _contexts.pop(pid, None)
        borrowed = pid in _borrowed_contexts
        _borrowed_contexts.discard(pid)
        _cached_app_state.pop(pid, None)
        _console_logs.pop(pid, None)
        if page is not None:
            try:
                page.close()
            except Exception:
                pass
        # A borrowed context belongs to the page that created it: closing it here
        # would wipe the owner tab's localStorage mid-test, which for a
        # same-context tab pair is precisely the shared store under test.
        if ctx is not None and not borrowed:
            try:
                ctx.close()
            except Exception:
                pass
        self._respond(200, {"closed": pid})

    def _handle_page_kill(self) -> None:
        """Unclean-kill the app: close the PAGE but KEEP its BrowserContext, so
        the context's localStorage/IndexedDB — the durable client store — survives
        (the web analogue of a native SIGKILL leaving the on-disk data dir intact;
        drivers/base.py PlatformDriver.kill_uncleanly). `page.close()` defaults to
        `run_before_unload=False`: no beforeunload/unload flush runs, so nothing the
        app deferred to unload is gracefully persisted — the genuine crash. The SPA
        writes localStorage synchronously (no unload backup — `wasm.ts` slice 6), so
        whatever was durably written at the kill instant is exactly what survives.

        Requires the context to still exist so a later `/page/relaunch` can reopen a
        page against the SAME store; a caller that killed a page whose context is
        gone gets a loud 500 rather than a vacuous relaunch onto a fresh store."""
        req = self._read_json()
        pid = str(req.get("page") or "1")
        page = _pages.pop(pid, None)
        _cached_app_state.pop(pid, None)
        _crashed.discard(pid)  # the dead renderer is gone with its page
        if page is not None:
            try:
                page.close()  # run_before_unload defaults False → abrupt, no flush
            except Exception:
                pass
            _console_buf(pid).append("[bridge] page killed uncleanly")
        if pid not in _contexts:
            raise RuntimeError(
                f"No preserved BrowserContext for page '{pid}' — cannot simulate a "
                f"crash that keeps the durable store"
            )
        self._respond(200, {"killed": pid})

    def _handle_page_relaunch(self) -> None:
        """Reopen page `pid` in its PRESERVED BrowserContext (kept alive by
        `/page/kill`) and navigate it to `url` — a fresh SPA boot over the SAME
        localStorage/IndexedDB, the web analogue of a native process relaunch
        against the same data dir. Reuses the same page id so the driver keeps
        addressing page "1"."""
        req = self._read_json()
        pid = str(req.get("page") or "1")
        ctx = _contexts.get(pid)
        if ctx is None:
            raise RuntimeError(
                f"No preserved BrowserContext for page '{pid}'; /page/kill it first"
            )
        old = _pages.pop(pid, None)
        _crashed.discard(pid)
        if old is not None:
            try:
                old.close()
            except Exception:
                pass
        _pages[pid] = ctx.new_page()
        _console_buf(pid).append("[bridge] page relaunched (fresh boot, same store)")
        _attach_console_capture(_pages[pid], pid)
        _attach_download_capture(_pages[pid], pid)
        url = req.get("url", "")
        if url:
            _pages[pid].goto(url)
        self._respond(200, {"relaunched": pid})

    def _handle_seed_factory_reset(self) -> None:
        """Arrange a STALE pending-factory-reset slot (CR-2) in the killed page's
        preserved BrowserContext localStorage — the web twin of the native
        `seed_pending_factory_reset` seam (drivers/base.py). Writes the ACTIVE
        account's per-actor row (`fauna/{actor}/pending_factory_reset`), the one
        slot the launch adapter reads (the pre-registry global keys are not read
        anywhere since 2026-09-24); a seed that landed elsewhere would be
        invisible and the reconcile-under-test would green vacuously (no slot ≠
        a cleared slot).

        The seeded record's `minted_at_secs` is deliberately 30 minutes in the
        past — twice the machine's mint grace (`FACTORY_RESET_CLAIM_GRACE_SECS`,
        launch-machine persistence.rs), the age its `Claimed` arm reads as STALE,
        which is this seam's whole subject; the native seam
        (`PlatformDriver.STALE_FACTORY_RESET_AGE_SECS`) uses the same age. The
        field is required: a record without it does not parse and reads as NO
        slot, which would make the journey vacuous. It
        also OVERWRITES any fresh slot the client's own mint left behind — the
        overwrite is the seam's time-compression: a real stale slot is one whose
        mint happened long ago, and a seconds-old mint would (correctly, by
        design) be HONORED by the grace arm rather than cleared, arranging the
        wrong scenario for a staleness test.

        localStorage needs a same-origin document, so the write happens on a
        THROWAWAY page in the same context via an `add_init_script` that runs BEFORE
        any SPA script — the slot lands before a boot can read it and cannot be
        clobbered — navigated `wait_until="commit"` (don't wait for the SPA to boot)
        and closed immediately. Page "1" stays dead; `recover()` reopens it for the
        real boot-reconcile pass."""
        req = self._read_json()
        pid = str(req.get("page") or "1")
        ctx = _contexts.get(pid)
        if ctx is None:
            raise RuntimeError(
                f"No preserved BrowserContext for page '{pid}'; /page/kill it first"
            )
        nest_url = json.dumps(req.get("nest_url", ""))
        handle = json.dumps(req.get("handle", ""))
        code = json.dumps(req.get("code", ""))
        seed_js = (
            "try {"
            "  const idx = JSON.parse(localStorage.getItem('fauna/index') || 'null');"
            "  if (idx && idx.active) {"
            "    localStorage.setItem("
            "      'fauna/' + idx.active + '/pending_factory_reset',"
            f"     JSON.stringify({{ nest_url: {nest_url}, handle: {handle}, claim_code: {code},"
            "       minted_at_secs: Math.floor(Date.now() / 1000) - 2 * 15 * 60 })"
            "    );"
            "  }"
            "} catch (e) {}"
        )
        tmp = ctx.new_page()
        try:
            _attach_console_capture(tmp, pid, tag="[seed-page]")
            tmp.add_init_script(seed_js)
            tmp.goto(req.get("url", ""), wait_until="commit")
        finally:
            try:
                tmp.close()
            except Exception:
                pass
        self._respond(200, {"seeded": pid})

    def _handle_session_close(self) -> None:
        self._close_all_pages()
        self._respond(200, {"closed": True})


def _forward_signal_to_group(signum, frame):
    """SIGTERM/SIGINT → take the whole bridge subtree (playwright node +
    Chromium) down, not just this python. The driver spawns us as a process-
    group leader (drivers/port_util.popen_group_kwargs), and PDEATHSIG sends
    us SIGTERM even when pytest is SIGKILLed — this handler is what turns
    that lone signal into a clean subtree exit with no orphan browser."""
    signal.signal(signum, signal.SIG_DFL)
    if os.name == "posix" and os.getpgrp() == os.getpid():
        try:
            os.killpg(0, signum)  # includes ourselves — default action exits
        except OSError:
            pass
    os.kill(os.getpid(), signum)  # non-leader (manual run): plain default exit


class BridgeServer(HTTPServer):
    """`HTTPServer` defaults `allow_reuse_address = True`, and on Windows a
    second such server binds a port a first one holds with no error at all — a
    silent dual listener nothing can detect or retry on. Off, a held port is
    always an `OSError`. A lone bridge's bind is unchanged."""

    allow_reuse_address = False


PORT_MAX_ATTEMPTS = 20  # mirrors flaui-bridge/PortPicker.cs::MaxAttempts


def bind_fresh_port(draw):
    """Bind a `BridgeServer` on a port from `draw()`, redrawing on a bind
    conflict up to `PORT_MAX_ATTEMPTS` times (convention 10, the bounded
    distinct-port retry). Returns `(server, port)`; the caller reports the
    port only after this returns."""
    last = None
    tried = set()
    for _ in range(PORT_MAX_ATTEMPTS):
        port = draw()
        if port in tried:
            continue  # a redraw of a port already found taken spends an attempt, not a bind
        try:
            return BridgeServer(("127.0.0.1", port), BridgeHandler), port
        except OSError as exc:
            last = exc
            tried.add(port)
    raise RuntimeError(
        f"no free bridge port after {PORT_MAX_ATTEMPTS} attempts (tried {sorted(tried)})"
    ) from last


def main():
    global _STUCK_CALL_CEILING_S, _WATCHDOG_TICK_S, _WATCHDOG_BUSY_S
    if os.name == "posix":
        signal.signal(signal.SIGTERM, _forward_signal_to_group)
        signal.signal(signal.SIGINT, _forward_signal_to_group)
    if "--stuck-ceiling" in sys.argv:
        # For the bridge's own tests (`test_web_bridge_stuck_call.py`) only:
        # a ceiling of seconds, with the watchdog's cadence scaled to it.
        _STUCK_CALL_CEILING_S = float(sys.argv[sys.argv.index("--stuck-ceiling") + 1])
        _WATCHDOG_TICK_S = min(_WATCHDOG_TICK_S, _STUCK_CALL_CEILING_S / 4)
        _WATCHDOG_BUSY_S = min(_WATCHDOG_BUSY_S, _STUCK_CALL_CEILING_S / 2)
    if "--port" in sys.argv:
        # A caller-chosen port is theirs to own: one attempt, a conflict is loud.
        port = int(sys.argv[sys.argv.index("--port") + 1])
        server = BridgeServer(("127.0.0.1", port), BridgeHandler)
    else:
        server, port = bind_fresh_port(lambda: randint(18000, 19000))
    print(f"BRIDGE_PORT={port}", flush=True)
    _start_watchdog()
    server.serve_forever()


if __name__ == "__main__":
    main()
