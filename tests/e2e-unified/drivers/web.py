"""Web E2E driver backed by the Playwright automation bridge.

Spawns the web bridge process and communicates via the standard
bridge HTTP API. Web-specific operations (set_input_files) are
exposed through extra bridge endpoints.

The state protocol (set_state, get_state, reset, logout) is handled
via the JS test agent injected at session start.
"""

from __future__ import annotations

import base64
import json as json_mod
import os
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import urlparse

from helpers import budgets
from helpers.waiting import wait_until

from .http_bridge import HttpBridgeDriver
from .port_util import (drain_pipes, popen_group_kwargs, reap_descendants_of,
                        terminate_tree, track_process, untrack_process)

_BRIDGE_SCRIPT = Path(__file__).parent.parent / "web-bridge" / "server.py"
_AGENT_JS = Path(__file__).parent.parent / "web-bridge" / "agent.js"

# Ceiling for any call that can absorb a FULL SPA boot. Two shapes hit it:
# the calls that *initiate* one — `POST /session` (launches Chromium + first
# navigate), `_fresh_boot`'s `location.reload()` / `POST /page/relaunch` — and,
# just as heavy, the FIRST page-bound call issued *after* a navigation
# (`_ensure_agent`'s typeof probe): a JS evaluate cannot run until the browser
# main thread frees, and under machine load the wasm re-parse + re-execute pegs
# it for the whole boot, so that "trivial" evaluate inherits the entire boot
# cost — and stalls the single-threaded bridge thread with it. 400s: observed
# boots under this box's 20+-session load exceeded 210s (2026-08-02 — a 120s
# RPC ceiling plus a 90s health poll both expired mid-boot), and convention 14
# sizes ceilings far above the worst non-pathological delay — a healthy box
# returns in a few seconds and never pays this. A timeout is no longer misread
# as a dead bridge anywhere — the base `_post`/`_get` classify a socket timeout
# via a /health deadline poll, and only a refused/reset connection concludes
# death (http_bridge._timeout_verdict; the false-"[BRIDGE DEAD ... (setup)]"
# family this ceiling used to be the only defense against).
HEAVY_BOOT_TIMEOUT_S = 400.0

# How long a readiness probe may keep waiting out navigations (`_probe_js`):
# inside HEAVY_BOOT_TIMEOUT_S, so a page that never stops navigating gets the
# bridge's own "still navigating" message, not a bare socket timeout.
_PROBE_NAVIGATION_BUDGET_S = HEAVY_BOOT_TIMEOUT_S - 30

# Mirrors `fauna_e2e_agent::FOCUS_MOVE_MAX_TIMES` — the shared upper bound on
# both `focus_move`'s `times` and the number of real key presses `switch_pane`
# will throw at the real door before concluding the target region is
# unreachable (the `barrier-e2e.ts` idiom: re-derive the payload/loop rulings
# on the Python side rather than importing the Rust crate, and say so).
_FOCUS_MOVE_MAX_TIMES = 256

# The viewport `set_window_size` gives each layout class, in CSS px at text
# scale 1.0: a width well inside the class (`docs/goal/ui/README.md` §
# Navigation model — under 600, 600-839, 840-1,199, 1,200 and up). Playwright's
# own default (1280 × 720) is `large`.
_CLASS_VIEWPORT_WIDTHS = {"compact": 400, "medium": 720, "expanded": 1000, "large": 1280}
_VIEWPORT_HEIGHT = 720
# A short window (under the 480-unit short line).
_SHORT_VIEWPORT_HEIGHT = 420

# The browser is Playwright's bundled Chromium (resolved bridge-side via
# `drivers/browser.py`) — no machine-wide singleton, so concurrent web drivers
# (sibling sessions, tier_4 smokes, even a second driver in this process) need
# no serialization. The snap-Chromium flock that used to live here
# (`drivers/chromium_lock.py`) was removed 2026-07-14 with the singleton it
# guarded; see testing.md § Cross-app e2e conventions, point 9.


class WebBridgeDriver(HttpBridgeDriver):
    """Web E2E driver backed by Playwright automation bridge.

    Launches a Python HTTP bridge process that runs Playwright internally,
    then communicates via the same JSON API as the FlaUI bridge.
    """

    # `GET /registry` records carry the agent's `in_view` (the `in-viewport`
    # rule, measured in the same walk), so `visible_ids` answers the frame
    # record's frame from that one read (`http_bridge.py::visible_ids`).
    _registry_measures_in_view = True

    # web's leaf is the browser language's region subtag.
    REGION_SOURCE_KEY = "source_browser_locale"

    #: No scroll-and-retry on a 404: the DOM holds every element whether or not
    #: it is scrolled into view (Playwright scrolls a target itself), and the
    #: bridge answers an actuation's 404 only after Playwright's whole wait has
    #: given up — three more retries would each wait it again. Before the
    #: bridge answered a never-attached element 404 (it was a bare 500) web
    #: never took the retry, so this keeps its behaviour exactly.
    _MAX_SCROLL_RETRIES = 0

    #: The escrow-trust seed's name — the native environment variable, and on
    #: web the `localStorage` key (`fauna_client_core::nest_trust::
    #: E2E_TRUST_NEST_IDENTITY`).
    _TRUST_SEED_KEY = "FAUNA_E2E_TRUST_NEST_IDENTITY"

    #: The admin DNS page's compressed-clock knob — the native environment
    #: variable, and on web the `localStorage` key the automation surface reads
    #: (`apps/fauna-web/src/lib/e2e-automation.ts`).
    _DNS_RECHECK_KEY = "FAUNA_DNS_RECHECK_SECS"

    #: The draft-autosave window seam (`drafts_autosave_window_ms`) — the native
    #: environment variable, and on web the `localStorage` key `fauna-wasm`'s
    #: `e2eDraftsAutosaveWindowMs` reads live
    #: (`fauna_client_drafts::sync::E2E_AUTOSAVE_DEBOUNCE_ENV`).
    _DRAFTS_WINDOW_KEY = "FAUNA_E2E_DRAFTS_AUTOSAVE_DEBOUNCE_MS"

    #: The e2e ACME directory seed's directory — the native environment
    #: variable, and on web the `localStorage` key `fauna-wasm`'s credentialed
    #: admin-dns constructor reads (`fauna_client_dns::e2e_acme_seam::
    #: E2E_ACME_DIRECTORY_ENV`; `e2e-gated-seeds.md` § The ACME directory seed →
    #: *The web order*). The seed's CA and name-server variables are not
    #: written on web: the context trusts pebble, and the nest reads the name
    #: server from its own environment.
    _ACME_DIRECTORY_KEY = "FAUNA_E2E_ACME_DIRECTORY_URL"

    def blocked_reason(
        self, element_id: str, index: int = 0, *, scope: str | None = None
    ) -> str | None:
        """web paints a blocked control's reason as its ``title`` — the
        tooltip ``formGate`` fills (``apps/fauna-web/src/lib/form-gate.ts``);
        see :meth:`PlatformDriver.blocked_reason`."""
        value = self.get_attr(element_id, "title", index, scope=scope)
        return value or None

    def declare_region_for_relaunch(self, region: str, registry_hex: str) -> bool:
        """Web's twin of the native environment seam: a page reads no
        environment, so the two keys go into the origin's ``localStorage``,
        which ``WasmRegionPlane`` reads at open under ``test-helpers``
        (``libs/fauna-wasm/src/region.rs::e2e_overrides``) and which survives
        the reload ``recover()`` performs."""
        registry_key, declared_key = self._REGION_ENV_KEYS
        self._execute_js(
            "(() => {"
            f"  localStorage.setItem({json_mod.dumps(registry_key)}, {json_mod.dumps(registry_hex)});"
            f"  localStorage.setItem({json_mod.dumps(declared_key)}, {json_mod.dumps(region)});"
            "  return true;"
            "})()"
        )
        return True

    def clear_region_declaration(self) -> None:
        """Undo :meth:`declare_region_for_relaunch` for the next relaunch."""
        if self._app_killed:
            return
        keys = json_mod.dumps(list(self._REGION_ENV_KEYS))
        self._execute_js(f"(() => {{ for (const k of {keys}) localStorage.removeItem(k); return true; }})()")

    def log_scope_across_relaunch(self) -> str:
        """``"evicting"`` — the console ring holds 500 entries and drops the oldest, so absence is never evidence - see `console_log`'s own eviction warning.

        See the base declaration for what each answer means and why it is
        declared rather than inferred; pinned per driver by
        `tests/test_module_relaunch.py`.
        """
        return "evicting"

    def __init__(self):
        super().__init__()
        self._bridge_proc: subprocess.Popen | None = None
        self._agent_code: str | None = None
        # Multi-page support: every request addresses one bridge page (page id
        # "1" = the page this driver launched). A twin driver (`open_twin_page`)
        # shares the bridge + Chromium but drives its own page in an ISOLATED
        # BrowserContext — the cheap second web *device* (one browser, two
        # contexts). A second full driver is also safe (bundled Chromium has no
        # machine-wide singleton); the twin is preferred, not load-bearing.
        self._page_id: str = "1"
        self._spa_url: str | None = None
        self._twin_of: "WebBridgeDriver | None" = None
        # True for a second tab in another driver's BrowserContext
        # (`open_same_context_tab`): its store is that driver's, so its teardown
        # discards no machine (`_discards_machine_at_teardown`).
        self._shares_context: bool = False
        # True between an unclean kill (page closed, context+localStorage kept) and
        # the relaunch that reopens the page — the crash-recovery journeys' contract
        # (see supports_unclean_kill / kill_uncleanly / recover below).
        self._app_killed: bool = False

    def is_web(self) -> bool:
        return True

    def set_window_size(self, layout_class: str, *, short: bool = False,
                        timeout: float = 15.0) -> None:
        """Size the page's viewport into ``layout_class`` (``short``: under the
        480-unit short line) and wait until the SPA's state reports that class —
        the resize reaches the SPA's one width observer (``#lib/layout``), which
        decides it from the shared core (`docs/goal/ui/README.md` § Navigation
        model). Widths sit well inside each class at text scale 1.0; the wait
        reads the app's answer back rather than trusting them."""
        from helpers.waiting import wait_until

        from .base import LAYOUT_CLASSES

        if layout_class not in LAYOUT_CLASSES:
            raise ValueError(f"{layout_class!r} is not one of {LAYOUT_CLASSES}")
        width = _CLASS_VIEWPORT_WIDTHS[layout_class]
        height = _SHORT_VIEWPORT_HEIGHT if short else _VIEWPORT_HEIGHT
        self._post("/page/viewport", {"width": width, "height": height})
        wait_until(
            lambda: self.get_state("layout_class") == layout_class or None,
            timeout,
            diagnose=lambda: (
                f"web never reported layout_class {layout_class!r} after a "
                f"{width}x{height} viewport; it reports "
                f"{self.get_state('layout_class')!r}"
            ),
        )

    def is_nav_tab_revealed(self, element_id: str, *, scope: str | None = None) -> bool:
        """Web's gated nav tabs (``admin-tab`` / ``family-tab`` in
        ``lib/components/RootShell.svelte``) are Svelte ``{#if}`` blocks: ABSENT from the
        DOM until their gate fires, PRESENT once revealed — the same
        Collapsed-until-revealed shape ``WindowsDriver`` already overrides this
        for, and for the identical reason: the base ``is_visible_scrolled``
        calls ``scroll_to`` first, which on web is a Playwright
        ``scroll_into_view_if_needed`` that waits on the locator to *appear* —
        for a genuinely absent element that wait runs the full bridge timeout
        and 500s (`test_admin_tab_hidden_for_non_admin[web]`), it does not
        return False quickly. Tree-membership is the honest, hang-free signal
        here, exactly as ``WindowsDriver.is_nav_tab_revealed`` documents."""
        return self.count(element_id, scope=scope) >= 1

    def in_viewport(self, element_id: str, *, index: int = 0,
                    scope: str | None = None) -> bool:
        """The bridge's ``in-viewport`` attribute (``web-bridge/server.py``,
        ``_IN_VIEWPORT_JS``): true when the element's vertical centre lies
        inside its nearest vertically scrolling ancestor's visible band. The
        DOM keeps every rendered row attached, so ``is_visible`` reads a row
        scrolled far out of view as visible; this asks the geometry."""
        value = self.get_attr(element_id, "in-viewport", index, scope=scope)
        if value is None:
            raise AssertionError(
                f"web answered no in-viewport for {element_id!r}[{index}] — the "
                "element is missing; "
                f"{self.diagnose(element_id, scope=scope)}"
            )
        return value == "true"

    # The web bridge serves POST /element/scroll-into-view (Playwright
    # scroll_into_view_if_needed), so `scroll_to` works on web too.
    _supports_scroll_into_view = True

    # --- Page routing: every bridge call names this driver's page ---

    def _post(self, path: str, data: dict | None = None,
              timeout: float | None = None) -> dict:
        # timeout=None → the base resolves the shared generous default at call
        # time; a literal default here would silently shadow it.
        body = dict(data or {})
        body.setdefault("page", self._page_id)
        return super()._post(path, body, timeout=timeout)

    def _get(self, path: str, params: dict | None = None) -> dict:
        merged = dict(params or {})
        merged.setdefault("page", self._page_id)
        return super()._get(path, merged)

    def open_twin_page(self) -> "WebBridgeDriver":
        """Open a SECOND page in its own isolated BrowserContext (fresh
        localStorage/IndexedDB) on this driver's bridge and return a full
        driver bound to it — the web analogue of launching a second native
        app with a fresh data dir (``alice_second_device``). The twin's
        ``teardown()`` closes only its page; the bridge, Chromium, and the
        machine-wide chromium flock stay owned by this (primary) driver."""
        resp = self._post("/page", {"url": self._spa_url or ""})
        twin = WebBridgeDriver()
        twin._url = self._url
        twin._page_id = str(resp["page_id"])
        twin._agent_code = self._agent_code
        twin._spa_url = self._spa_url
        twin._twin_of = self
        twin._inject_agent()
        return twin

    def open_same_context_tab(self) -> "WebBridgeDriver":
        """Open a second page in THIS driver's own BrowserContext and return a
        full driver bound to it — a second **tab**, not a second device.

        The difference from ``open_twin_page`` is the whole point. A twin gets a
        fresh context (its own ``localStorage``/``IndexedDB``), which is the web
        analogue of a second machine; this shares one origin store, exactly as
        two real tabs of one browser profile do. Web's concurrent-instances leg
        (``account-scoping.md`` § Concurrent instances → *Web*) is defined
        against precisely that sharing — the per-tab account pin exists because
        the identity slots underneath are common to every tab — so a twin cannot
        witness it: with nothing shared there is nothing for a pin to isolate,
        and the test would pass against no mechanism at all.

        Teardown closes only this tab's page; the shared context (and therefore
        the other tab's store) stays owned by the driver that created it.
        """
        resp = self._post("/page", {"url": self._spa_url or "", "share_context": self._page_id})
        tab = WebBridgeDriver()
        tab._url = self._url
        tab._page_id = str(resp["page_id"])
        tab._agent_code = self._agent_code
        tab._spa_url = self._spa_url
        tab._twin_of = self
        tab._shares_context = True
        tab._inject_agent()
        return tab

    def add_virtual_authenticator(self, *, has_prf: bool = True) -> str:
        """Give this page a virtual WebAuthn platform authenticator (CDP),
        offering the PRF extension unless ``has_prf`` is false; returns its id.
        It and its credentials survive ``hard_reload()`` (same page target).
        WebAuthn refuses an IP-literal origin, so the page must be served by a
        name — ``spa_proxy_for(..., url_host="localhost")``."""
        resp = self._post("/webauthn/virtual-authenticator", {"has_prf": has_prf})
        return str(resp["authenticator_id"])

    #: A tracked same-origin static document that runs no SPA code.
    _LOCK_HOLDER_DOCUMENT = "/app/manifest.json"

    def open_lock_holder_tab(self) -> "WebBridgeDriver":
        """Open a second page in THIS driver's BrowserContext on a static
        same-origin document and return a driver bound to it — a tab that shares
        the origin's Web Locks and ``localStorage`` but runs NO app.

        ``open_same_context_tab`` boots the SPA in the new tab, which is the right
        sibling for a test about two live tabs and the wrong one for a test whose
        subject is THIS tab's launch: the second SPA boots over the same store,
        reaches the same launch decisions itself (the relaunch adoption, an
        aftermath drain) and navigates away, taking its Web Lock with it. A holder
        that runs nothing keeps the lock until the test releases it. No agent is
        injected (there is no SPA to drive); only ``eval_js`` is meaningful."""
        from urllib.parse import urljoin

        url = urljoin(self._spa_url or "", self._LOCK_HOLDER_DOCUMENT)
        resp = self._post("/page", {"url": url, "share_context": self._page_id})
        tab = WebBridgeDriver()
        tab._url = self._url
        tab._page_id = str(resp["page_id"])
        tab._spa_url = self._spa_url
        tab._twin_of = self
        tab._shares_context = True
        return tab

    def launch(self, config: dict) -> None:
        url = config["url"]
        self._spa_url = url

        # Cache agent JS for re-injection
        if _AGENT_JS.exists():
            self._agent_code = _AGENT_JS.read_text()

        # Start the bridge using the same Python that's running the tests,
        # so it inherits the venv with playwright installed. Group-leader +
        # die-with-parent spawn: the bridge (and thus its playwright node +
        # Chromium subtree) is reapable as one unit and dies with this run
        # even on `kill -9` of pytest (port_util.popen_group_kwargs).
        python = sys.executable
        self._bridge_proc = subprocess.Popen(
            [python, str(_BRIDGE_SCRIPT)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            **popen_group_kwargs(),
        )
        # Windows half of the same guarantee (no process groups there, so
        # `popen_group_kwargs()` is `{}`): bind the bridge AND every descendant
        # it later spawns to a kill-on-close job. The grandchildren are the
        # whole point here — the playwright node and its Chromium subtree are
        # exactly the "grandchild outlives the run" case `terminate_tree`
        # cannot reach (testing.md § conventions, point 9). No-op off Windows.
        reap_descendants_of(self._bridge_proc.pid)
        track_process(self._bridge_proc)

        # Read the port from stdout
        port = None
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            if self._bridge_proc.poll() is not None:
                stderr = self._bridge_proc.stderr.read()
                raise RuntimeError(f"Web bridge exited early. stderr: {stderr[:500]}")
            line = self._bridge_proc.stdout.readline()
            if line.startswith("BRIDGE_PORT="):
                port = int(line.strip().split("=")[1])
                break
        if port is None:
            terminate_tree(self._bridge_proc)
            stderr = self._bridge_proc.stderr.read()
            raise RuntimeError(f"Web bridge didn't report port. stderr: {stderr[:500]}")

        # Drain for the rest of the run — the handshake above stops reading at
        # "BRIDGE_PORT=", and an unread PIPE blocks the writer once its ~64 KB
        # buffer fills (port_util.drain_pipes has the full mechanism + the
        # seven-session windows case study).
        self._bridge_log = drain_pipes(self._bridge_proc)

        self._url = f"http://127.0.0.1:{port}"

        # Wait for health
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            try:
                resp = self._get("/health")
                if resp.get("ready"):
                    break
            except Exception:
                time.sleep(0.3)

        # Create session and navigate to the URL (heavyweight: launches Chromium
        # + loads the SPA — see HEAVY_BOOT_TIMEOUT_S for why it gets a generous
        # ceiling instead of the default 30 s that false-"BRIDGE DEAD"s under load).
        session_body = {"url": url}
        # Optional BCP-47 locale (`config["locale"]`) — the browser-context
        # twin of the native drivers' `config["environment"]` locale
        # override: web's own locale week-start
        # probe reads `navigator.language`, which only a context-level
        # locale can set.
        if config.get("locale"):
            session_body["locale"] = config["locale"]
        # Optional push-service stand-in (`config["push_service_stand_in"]`, the
        # endpoint URL its subscriptions carry): headless Chromium has no push
        # service, so a push journey's toggle could never land a row. The
        # bridge's `_push_stand_in_js` holds the why and the shape.
        if config.get("push_service_stand_in"):
            session_body["push_service_stand_in"] = config["push_service_stand_in"]
        self._post("/session", session_body, timeout=HEAVY_BOOT_TIMEOUT_S)

        # Inject test agent
        self._inject_agent()

        # The escrow-trust seed (`_apply_r14_trust_env`), web's twin of the
        # native launch environment: a page reads no environment, so the seed
        # goes into the origin's `localStorage` under the variable's own name,
        # where the SPA's account runtime reads it under `test-helpers`
        # (`libs/fauna-wasm/src/account_runtime.rs::trusted_escrow_holders`).
        # Written before any sign-in, so the runtime the sign-in starts
        # already trusts this nest's escrow receipts; it survives reloads.
        seed = (config.get("environment") or {}).get(self._TRUST_SEED_KEY)
        if seed:
            self._execute_js(
                "(() => {"
                f"  localStorage.setItem({json_mod.dumps(self._TRUST_SEED_KEY)}, {json_mod.dumps(seed)});"
                "  return true;"
                "})()"
            )
        # The ACME directory seed (`_apply_acme_pebble_env`), the same twin: read
        # when the admin-dns page builds its credentialed machine, so it must sit
        # in this origin before that page opens. Kept for `serve_from`, whose
        # page opens in a fresh context with an empty `localStorage`.
        self._acme_directory = (config.get("environment") or {}).get(self._ACME_DIRECTORY_KEY)
        self._write_acme_directory_seed()
        # The admin DNS page's compressed clocks (`FAUNA_DNS_RECHECK_SECS`), the
        # same twin: stored for every later install of the automation surface
        # (a reload loses the wasm flag) and applied to this page now.
        recheck = (config.get("environment") or {}).get(self._DNS_RECHECK_KEY)
        if recheck:
            self._execute_js(
                "(async () => {"
                f"  localStorage.setItem({json_mod.dumps(self._DNS_RECHECK_KEY)}, {json_mod.dumps(recheck)});"
                f"  await window.__fauna_setDnsRecheckSecsForTest?.({int(recheck)});"
                "  return true;"
                "})()"
            )
        # The draft-autosave window (`_apply_drafts_autosave_window_env`), the
        # same twin: read live at every debounce, so no reload is needed, and
        # it survives the sign-outs and resets the run puts this page through.
        # Always written, empty ("not set") when the run asked for none, so a
        # window an earlier launch left on this origin can never leak into it.
        window = (config.get("environment") or {}).get(self._DRAFTS_WINDOW_KEY, "")
        self._execute_js(
            "(() => {"
            f"  localStorage.setItem({json_mod.dumps(self._DRAFTS_WINDOW_KEY)}, {json_mod.dumps(window)});"
            "  return true;"
            "})()"
        )
        # The account-store seed (`config["seed_credentials"]`), the twin of
        # every native driver's pre-boot credential file: the same logical-key
        # map (`fauna/index` + `fauna/{actor}/…`, built by
        # `common.accounts.build_registry_seed`), which web's
        # `LocalStorageSecretStore` reads verbatim. A page has no pre-navigation
        # hook, so the map goes into the loaded page's origin and the SPA boots
        # again over it — the boot that read the empty store took the
        # signed-out redirect, and a seed landing mid-boot would race it. Web
        # is single-origin: each seeded `nest_url` must be the SPA proxy the
        # page is served from (the `spa_url` fixture), never the nest's own URL.
        seed_credentials = config.get("seed_credentials")
        if seed_credentials:
            from helpers.web_store import seed_js

            self._execute_js(seed_js(dict(seed_credentials)))
            self._fresh_boot()

    def _read_crash_before_close(self, close: str) -> None:
        """Convention 6's close rider: had the page's renderer already crashed?

        Read BEFORE the close, never after: the close drops the page, and with
        it the bridge's record (`/page/console`'s `crashed`, set by Playwright's
        `crash` event). A crash is recorded with `helpers/app_deaths.py`, whose
        phase wrapper fails the phase that found it; the close goes on either way.
        Silent on a live page, on a page this driver itself killed
        (`_app_killed`), on an unhandled JS error (the page lives on; convention
        6's error element owns it) and on a bridge that cannot answer. Never
        raises: it runs at the head of every close."""
        if self._app_killed:
            return
        try:
            body = self._get("/page/console", {"page": self._page_id})
            if not body.get("crashed"):
                return
            tail = "\n".join(str(x) for x in (body.get("lines") or [])[-30:])
            report = (
                f"the app died before {close} closed it: the page's renderer crashed\n"
                "The bridge's browser reported the page's `crash` event, so the renderer "
                "died on its own before this close: during the last command the harness "
                "sent it or after the test's last step. The page's console tail:\n"
                f"{tail}"
            )
        except Exception:  # noqa: BLE001 - a diagnosis must never break the close
            return
        from helpers import app_deaths

        app_deaths.record(report)

    def _stop_app(self) -> None:
        # A twin owns only its page: close it and leave the bridge, Chromium,
        # and the chromium flock to the primary driver it was opened from.
        self._read_crash_before_close("_stop_app()")
        if self._twin_of is not None:
            try:
                self._delete(f"/page?page={self._page_id}")
            except Exception:
                pass
            self._twin_of = None
            return
        try:
            self._delete("/session")
        except Exception:
            pass
        if self._bridge_proc:
            # Group-wide TERM→KILL: takes the playwright node + Chromium
            # subtree down with the bridge, not just the bridge python.
            terminate_tree(self._bridge_proc)
            untrack_process(self._bridge_proc)
            self._bridge_proc = None

    # --- Agent injection ---

    def _inject_agent(self) -> None:
        """Inject the test agent JS into the current page. Boot-class ceiling:
        this often runs right after a navigation, against a main thread the
        SPA boot may still be pegging (see HEAVY_BOOT_TIMEOUT_S)."""
        if self._agent_code:
            self._probe_js(self._agent_code)

    def _ensure_agent(self) -> None:
        """Re-inject agent if lost, and wait for SPA hydration (stores available).

        This is the designated post-boot barrier: after any navigation it is
        the first page-bound call, so its evaluate is the one that waits out
        the whole SPA boot on a loaded box — it gets the boot-class ceiling,
        never the shared RPC default (see HEAVY_BOOT_TIMEOUT_S)."""
        has_agent = self._probe_js("typeof window.__faunaTestAgent !== 'undefined'")
        if not has_agent:
            self._inject_agent()
        # Wait for Svelte stores to be available (SPA hydration complete)
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            ready = self._probe_js(
                "typeof window.__faunaTestAgent !== 'undefined' "
                "&& typeof window.__fauna_stores !== 'undefined'"
            )
            if ready:
                return
            time.sleep(0.3)
        # Stores may never appear if SPA build doesn't include the export —
        # proceed anyway; agent will fall back to raw localStorage.

    # --- Internal JS execution (not public API) ---

    def _execute_js(self, script: str, arg=None, timeout: float | None = None):
        """Execute JavaScript in the browser context (internal use only)."""
        return self._post("/execute", {"script": script, "arg": arg}, timeout=timeout).get("result")

    def _probe_js(self, script: str):
        """A READINESS probe's evaluate (agent present? stores up?), carried
        across a navigation: the SPA may be navigating when a probe runs — a
        reload, the reset action's hard navigation, the login flow's — and the
        question has the same meaning on the new document, so the bridge waits
        for its `load` and asks again instead of failing setup with "Execution
        context was destroyed" (web-bridge `evaluate_across_navigation`). Never
        for a test body's evaluate (`_execute_js`, `eval_js`): a navigation
        under that is the test's business. The retry budget ends before this
        call's boot-class socket ceiling, so an exhausted budget answers with
        its own message."""
        return self._post(
            "/execute",
            {"script": script, "arg": None, "across_navigation": True,
             "navigation_budget_s": _PROBE_NAVIGATION_BUDGET_S},
            timeout=HEAVY_BOOT_TIMEOUT_S,
        ).get("result")

    # --- Web-specific operations ---

    def clear_and_type(self, element_id: str, text: str, *, index: int = 0,
                       scope: str | None = None) -> None:
        """Clear and fill — uses the /element/fill endpoint for atomic operation."""
        body: dict = {"id": element_id, "text": text, "index": index}
        wire = self._scope_wire(scope)
        if wire:
            body["scope"] = wire
        self._post("/element/fill", body)

    def get_clipboard_text(self) -> str | None:
        """The browser clipboard's text, read through the page's own async
        clipboard API by the bridge's GET /clipboard/text (which grants the
        `clipboard-read` permission and focuses the page first). ``None`` when
        nothing has been copied — the windows driver's contract."""
        return self._get("/clipboard/text").get("text")

    # The bridge's ``/element/select-text`` makes a real mouse drag across the
    # element, so a ``user-select: none`` rule reads False; ``/page/selection``
    # answers ``window.getSelection().toString()`` (`HttpBridgeDriver`).
    _serves_select_text = True

    def set_input_files(self, element_id: str, files: str | list[str], *,
                        scope: str | None = None) -> None:
        """Set file(s) on an input[type=file] element — inside ``scope`` when
        given (the feed page paints the inline bar's ``compose-file`` before
        the compose dialog's, so an unscoped attach lands on the bar's)."""
        if isinstance(files, str):
            files = [files]
        body: dict = {"id": element_id, "files": files}
        wire = self._scope_wire(scope)
        if wire:
            body["scope"] = wire
        self._post("/element/set_input_files", body)

    def download_via_click(self, element_id: str, index: int = 0, *, scope: str | None = None) -> bytes:
        """Click `element_id` and return the bytes of the browser download it
        triggers (e.g. `snapshot-file-download-button`, backups.md § Single-file
        byte download). Web-only — native apps have no browser-download
        concept; a per-app save-as flow would need its own capture path.
        Playwright's `expect_download` must wrap the click itself server-side
        (`/element/download`), so this can't be composed from plain `click()`."""
        body: dict = {"id": element_id, "index": index}
        wire = self._scope_wire(scope)
        if wire:
            body["scope"] = wire
        result = self._post("/element/download", body)
        return base64.b64decode(result["data_b64"])

    def download_dir(self) -> str | None:
        """Where the browser downloads this page started end up, saved under
        the names the page suggested.

        The web twin of the native drivers' `FAUNA_E2E_DOWNLOAD_DIR`: a browser
        has no downloads directory the page can name, so the bridge records
        every download the page starts and this call saves what has arrived so
        far (`POST /downloads/collect`). **Each call collects** — a test that
        waits for a file to appear asks again on every poll, where a native
        test may read the directory it was handed once. Unlike
        `download_via_click` it wraps no click, so it also observes a download
        that starts long after its gesture, and one that never starts."""
        return self._post("/downloads/collect").get("dir")

    # --- Test utilities: arbitrary JS eval + page reload ---
    #
    # These are web-only escape hatches for tests that need to read
    # localStorage directly (force-quit/relaunch persistence regressions)
    # or simulate a hard reload.

    def eval_js(self, script: str) -> object:
        """Evaluate a JavaScript expression in the page and return the result.

        Wrap multi-statement scripts in `(() => { ... return X; })()`.
        Web-only — other apps don't expose a JS context.
        """
        return self._execute_js(script)

    def focused_element(self) -> str | None:
        """``document.activeElement``'s test id (the nearest ``data-testid``
        at or above it), or ``None`` when the focus is on the page body or on
        an element no test id names — web's override of the base read."""
        value = self._execute_js(
            "(() => { const a = document.activeElement;"
            " if (!a || a === document.body) return null;"
            " const el = a.closest('[data-testid]');"
            " return el ? el.getAttribute('data-testid') : null; })()"
        )
        return value if isinstance(value, str) else None

    def console_log(self) -> list[str]:
        """The bridge-captured browser console + `pageerror` ring for this
        driver's page (server.py `_attach_console_capture`). Survives an
        unclean kill/relaunch (bridge markers separate the epochs), so a
        post-crash boot that dies in an unhandled promise rejection — invisible
        to every DOM/store probe — still leaves its evidence here. Web-only.

        The ring is BOUNDED (500 lines), so a journey that boots the SPA more
        than once can evict the earlier boot's lines entirely. When that has
        happened the list opens with a warning line saying how many were lost —
        absence of a line is then not evidence the line was never logged. The
        warning is deliberately part of the returned list rather than a separate
        accessor: every existing reader quotes this list into a failure message,
        and the one that draws a conclusion from an absence is exactly the one
        that must see it.
        """
        body = self._get("/page/console")
        lines = list(body.get("lines") or [])
        dropped = int(body.get("dropped") or 0)
        if dropped:
            lines.insert(0, (
                f"<⚠ {dropped} earlier console line(s) EVICTED from the "
                f"500-entry ring — this log starts mid-stream, so a line's "
                f"absence here is NOT evidence it was never logged>"
            ))
        return lines

    def app_stderr_text(self) -> str:
        """The app's own log as one string — the accessor every native driver
        answers (``linux.py``, ``tui.py``, ``macos.py``, ``windows.py``), so a
        cross-app failure diagnostic reads it without branching on the driver
        (``helpers/room_seats.py::seat_log`` and the room journeys' own
        ``_diag``). A browser page has no stderr; its log is the console ring
        :meth:`console_log` returns, eviction warning included."""
        return "\n".join(self.console_log())

    def app_log_mark(self) -> int:
        """Lines ever logged, not a character offset: the ring stops growing at
        500 lines, so an offset into its text stops naming a place."""
        body = self._get("/page/console")
        return int(body.get("dropped") or 0) + len(body.get("lines") or [])

    def app_log_since(self, mark: int) -> str:
        """The lines logged after ``mark``, led by the eviction warning when the
        ring has already dropped some of them."""
        body = self._get("/page/console")
        dropped = int(body.get("dropped") or 0)
        lines = list(body.get("lines") or [])[max(0, mark - dropped):]
        if mark < dropped:
            lines.insert(0, (
                f"<⚠ {dropped - mark} line(s) since the mark EVICTED from the "
                f"500-entry ring, so a line's absence here is NOT evidence it "
                f"was never logged>"
            ))
        return "\n".join(lines)

    def preserve_state_across_relaunch(self) -> bool:
        """Always true on web, with nothing to do: a reload — or an unclean kill
        that keeps the BrowserContext — keeps the same Chromium profile and origin,
        so `localStorage` (where the SPA's long-term store lives) survives by
        construction — unlike the native drivers, which hand the relaunched process
        a fresh data dir unless asked not to."""
        return True

    # --- A discarded driver retires its machine (convention 10) ---

    def _discards_machine_at_teardown(self) -> bool:
        """True unless this driver is a second tab in another driver's
        BrowserContext. Web's machine is the BrowserContext: `launch()` creates
        a fresh one and `teardown()` closes it, `localStorage` and all, and a
        twin page (`open_twin_page`) owns a context of its own — so a primary
        driver or a twin always throws its machine away. Every relaunch keeps
        the context (`preserve_state_across_relaunch()` is true by
        construction, and pins nothing a teardown would respect), so the
        native drivers' pin exclusion has nothing to read here. A same-context
        tab shares its creator's store: retiring it would sign the creator's
        machine out."""
        return not self._shares_context

    def _current_slots(self) -> dict[str, dict] | None:
        """The page's own `localStorage` slots — web keeps the account store
        there, beside the registry (`_attached_slots`). A page an unclean kill
        closed is reopened in its kept context first, as `reset()` does: the
        machine is still signed in, only its page is gone."""
        if self._app_killed:
            try:
                self._fresh_boot()
            except Exception as exc:  # noqa: BLE001 — a teardown never fails a test
                print(f"[e2e] discarded machine: could not reopen the page ({exc})")
                return None
        return self._attached_slots()

    # NOTE: no `relaunch_preserves_injected_identity()` override — web INHERITS the
    # base True, and the override that used to sit here (2026-08-05) was built on a
    # premise that was simply false. It claimed `logged_in_app`'s `set_state`
    # injection "lands in the SPA's in-memory store, never in localStorage", so a
    # reload booted signed out. The agent has written the session straight to
    # localStorage since 2026-04-03 (`web-bridge/agent.js` applyPatch's session
    # branch: `fauna_secret` / `fauna_node_url` / `fauna_handle` /
    # `fauna_registered`), and a reload re-hydrates from exactly those keys —
    # measured directly (localStorage intact, `actor_id`/`handle`/`domain` back in
    # the state, `feed-tab` visible again), and load-bearing for
    # `test_mail_sent_copy_restart_web.py`, whose whole proof is an identical
    # injected login surviving `hard_reload()`.
    #
    # What actually failed was the "am I in?" SIGNAL, not the identity:
    # `reached_authenticated_app` waited on `feed-tab`, which the Settings/admin
    # shells swap out in place (`ui/settings.md` § Navigation model), and the
    # failing test relaunches from Settings → Privacy. Fixed there, in
    # `tests/common/launch_harness.py`, for all apps at once.

    # --- Crash-recovery primitives (nest/common.md § Client-state recoverability) ---
    #
    # The web "app" is the SPA running in a Playwright page; its durable store is
    # `localStorage`, held by the page's BrowserContext (one context per page —
    # server.py `_handle_session_create`), NOT by the page. So the native
    # SIGKILL-the-process / keep-the-data-dir shape maps to: CLOSE the page (abrupt,
    # no unload flush) but KEEP the context, then reopen a page in that same context.

    def supports_unclean_kill(self) -> bool:
        """True: the bridge can close this driver's page while preserving its
        BrowserContext's localStorage (`/page/kill`), so a relaunch reads back the
        genuine durable store — not a fresh one that would make CR assertions
        vacuous (common.md § Client-state recoverability)."""
        return True

    def kill_uncleanly(self) -> None:
        """Close the SPA's page but keep its BrowserContext (localStorage survives)
        — the web crash (PlatformDriver.kill_uncleanly). `page.close()` runs no
        beforeunload/unload handler, and the SPA persists to localStorage
        synchronously (no unload backup — `wasm.ts`), so the durable state at the
        kill instant is exactly what survives. After this the app is GONE; drive no
        element until a relaunch (`hard_reload()` / `recover()`)."""
        self._read_crash_before_close("kill_uncleanly()")
        self._post("/page/kill", {})
        self._app_killed = True

    def quit_app(self) -> None:
        """The user closes the SPA's tab and leaves the machine as it is
        (HttpBridgeDriver.quit_app's contract). Web's machine is the
        BrowserContext, so quitting closes the page and keeps the context —
        the `kill_uncleanly()` mechanism; the inherited `_stop_app()` would
        tear the bridge and Chromium down, the context and its localStorage
        with them, leaving `hard_reload()` nothing to reopen."""
        self.kill_uncleanly()

    def _fresh_boot(self) -> None:
        """Boot a fresh SPA instance over the (preserved) localStorage — the web
        relaunch. If the app was unclean-killed, reopen the page in its kept
        context; otherwise reload the live page. Then re-inject the agent and wait
        for the SPA to rehydrate."""
        self._read_crash_before_close("the relaunch")
        if self.__dict__.get("_replica_wipes"):
            # `wipe_replica_at_next_relaunch`: close the SPA first, so no
            # document holds the store open while it is deleted.
            if not self._app_killed:
                self._post("/page/kill", {})
                self._app_killed = True
            self._delete_owed_replicas()
        if self._app_killed:
            self._post("/page/relaunch", {"url": self._spa_url or ""}, timeout=HEAVY_BOOT_TIMEOUT_S)
            self._app_killed = False
        else:
            self._execute_js(f"{self._OLD_DOCUMENT_MARK} = true; location.reload()",
                             timeout=HEAVY_BOOT_TIMEOUT_S)
            self._await_new_document("the reload")
        self._inject_agent()
        self._ensure_agent()
        self._await_identity_restored()

    def wipe_replica_at_next_relaunch(self, actor_id_hex: str) -> bool:
        """Web's arm of `HttpBridgeDriver.wipe_replica_at_next_relaunch`: the
        next `hard_reload()` boots over an origin whose account store for
        `actor_id_hex` is gone while its identity (the registry's writer key in
        `localStorage`) stays — a device that has never listed the account.

        A web relaunch always keeps the origin's store (the BrowserContext
        outlives the page), so there is always a replica to withhold: True.
        The delete runs at that relaunch, after the SPA's page is closed — an
        open connection would block `indexedDB.deleteDatabase` — from a
        same-origin static document that runs no app
        (`open_lock_holder_tab`), exactly what `IndexedDbBackend::delete` does:
        the database, then the OPFS segment directory."""
        self.__dict__.setdefault("_replica_wipes", set()).add(actor_id_hex.lower())
        return True

    _DELETE_STORE_JS = """async ([name, dir]) => {
      const outcome = await new Promise((resolve) => {
        const req = indexedDB.deleteDatabase(name);
        req.onsuccess = () => resolve('deleted');
        req.onerror = () => resolve('error: ' + (req.error && req.error.name));
        req.onblocked = () => resolve('blocked: another connection holds ' + name);
      });
      if (outcome !== 'deleted') return outcome;
      try {
        const root = await navigator.storage.getDirectory();
        await root.removeEntry(dir, { recursive: true });
      } catch (e) {
        if (!(e && e.name === 'NotFoundError')) return 'opfs: ' + (e && e.name);
      }
      const left = (await indexedDB.databases()).map((d) => d.name);
      return left.includes(name) ? 'still listed: ' + name : 'deleted';
    }"""

    def _delete_owed_replicas(self) -> None:
        """Delete every owed actor's store from the killed page's preserved
        context (see `wipe_replica_at_next_relaunch`); raises naming the
        browser's answer when a store would survive, so the relaunch below can
        never pass for a never-listed replica while it holds the old one."""
        import json as _json

        from helpers.web_store import ACCOUNT_STORE_ROOT

        wipes = self.__dict__.pop("_replica_wipes", set())
        holder = self.open_lock_holder_tab()
        try:
            for actor in sorted(wipes):
                # A store's name is `<root>/<actor-id-hex, lowercase>`
                # (`fauna_account_store::root::StoreRoot::store_name`): the
                # IndexedDB database, and, folded to one path component
                # (`physical.rs::sanitize_component` — every byte outside
                # `[A-Za-z0-9_-]` as lowercase `%xx`), the OPFS segment
                # directory at the origin's OPFS root.
                name = f"{ACCOUNT_STORE_ROOT}/{actor}"
                folded = "".join(
                    c if (c.isascii() and c.isalnum()) or c in "-_" else f"%{ord(c):02x}"
                    for c in name
                )
                outcome = holder.eval_js(
                    f"({self._DELETE_STORE_JS})({_json.dumps([name, folded])})"
                )
                if outcome != "deleted":
                    raise RuntimeError(
                        f"the web replica wipe of store {name!r} answered {outcome!r}"
                    )
        finally:
            try:
                self._delete(f"/page?page={holder._page_id}")
            except Exception:
                pass

    # A window global set on the document a hard navigation leaves: the new
    # document never carries it, so its absence is the state "the navigation
    # replaced the page", where a fixed settle-sleep used to guess (convention 14).
    _OLD_DOCUMENT_MARK = "window.__fauna_e2eOldDocument"

    def _await_new_document(self, what: str) -> None:
        """Wait until a hard navigation started under ``_OLD_DOCUMENT_MARK`` has
        replaced the page with a loaded new document. Read through
        ``_probe_js``, so a probe that lands mid-navigation is asked again on
        the new document. Raises naming the path the page sat on, never
        returns on a page that did not navigate.

        This is all the driver can wait for: what the SPA does next — the root
        index guard's or the onboarding launch's own redirect — is the boot's
        business, and a caller that is about to navigate itself waits for that
        landing first (`test_account_switcher_web.py::_await_boot_landed`)."""
        deadline = time.monotonic() + HEAVY_BOOT_TIMEOUT_S
        while time.monotonic() < deadline:
            if self._probe_js(f"{self._OLD_DOCUMENT_MARK} === undefined "
                              "&& document.readyState === 'complete'"):
                return
            time.sleep(0.05)
        path = self._probe_js("location.pathname")
        raise RuntimeError(
            f"{what} never replaced the page within {HEAVY_BOOT_TIMEOUT_S}s "
            f"(still on the old document at {path!r})"
        )

    def hard_reload(self, *, replay_login: bool = True) -> None:
        """Force-quit + relaunch the web app: a fresh SPA boot over the same
        origin's localStorage. Reopens the page if a prior `kill_uncleanly()` closed
        it, else a full page reload. After it, the agent is re-injected and the SPA
        has rehydrated — its stored identity included (`_await_identity_restored`).
        ``replay_login`` is the native contract's switch; web never replays a
        login (its identity lives in localStorage), so it changes nothing here."""
        self._fresh_boot()

    #: An active account in the registry (the agent's `session.secret_hex` reads
    #: it while the SPA has no identity yet), and whether the SPA's own identity
    #: store holds it — the `secretHex` every actor-scoped manager gates on.
    _STORED_ACCOUNT_JS = "!!window.__faunaTestAgent?.getState?.().session?.secret_hex"
    _IDENTITY_RESTORED_JS = (
        "(() => { const s = window.__fauna_stores?.identity; if (!s) return false;"
        " let v; s.subscribe((x) => { v = x; })(); return !!(v && v.secretHex); })()"
    )

    def _await_identity_restored(self) -> None:
        """A fresh boot over a store holding an active account waits, up to
        ``AUTO_RELOGIN_CEILING_S``, for the SPA to restore that identity — web's
        twin of the native pinned-store contract, which waits for its own
        auto-login. Two races it closes: a caller's first actor-scoped command
        after `hard_reload()` failing "conversations manager: no identity yet"
        (`test_conversations_history_survives_restart_cross_app`), and the
        `app` fixture's module-boundary `recover()` handing a still-restoring
        boot to `reset()`, whose sign-out then recorded 0 accounts and left a
        wipe owed that a later boot ran over the NEXT test's fresh login
        (`test_conversations_reply_quote`, red only after the restart test).
        Past the ceiling it returns: a boot that legitimately comes up signed
        out (a sign-out the store still owed) is the caller's to assert."""
        if not self._probe_js(self._STORED_ACCOUNT_JS):
            return
        deadline = time.monotonic() + self.AUTO_RELOGIN_CEILING_S
        while time.monotonic() < deadline:
            if self._probe_js(self._IDENTITY_RESTORED_JS):
                return
            time.sleep(0.2)  # sleep-ok: pacing between poll iterations, not a settle-wait

    def serve_from(self, spa_url: str):
        """Drive a fresh page served from ``spa_url`` — a dedicated nest's own
        SPA proxy — until the returned ``restore()`` is called.

        Web is single-origin: a production page is served by the nest it talks
        to, and its CSP (``media-src 'self' blob:``, ``vite.config.ts``) lets
        a ``<video src>`` reach only that origin. A page on the session SPA
        proxy signed in to a dedicated nest's proxy is cross-origin by port, so
        a journey that plays nest-served media on a dedicated nest drives a
        page on that nest's proxy instead. The page opens in its own context
        (``open_twin_page``'s mechanism) — sign in after this; ``restore()``
        closes it and hands the driver back its original page, untouched.
        ``spa_url`` is the proxy's root, as ``_serve_spa_proxy`` returns it; the
        page opens on its ``/app/`` (the launch URL's shape — the bare root
        redirects, a navigation under the agent's injection)."""
        spa_url = spa_url.rstrip("/") + "/app/"
        resp = self._post("/page", {"url": spa_url})
        original = (self._page_id, self._spa_url)
        self._page_id, self._spa_url = str(resp["page_id"]), spa_url
        self._inject_agent()
        # The page's fresh context starts with an empty `localStorage`: write
        # the launch's ACME directory seed into its origin again.
        self._write_acme_directory_seed()

        def restore() -> None:
            page = self._page_id
            self._page_id, self._spa_url = original
            try:
                self._delete(f"/page?page={page}")
            except Exception:
                pass

        return restore

    def _write_acme_directory_seed(self) -> None:
        """Write the launch's ACME directory seed into the current page's origin
        (a no-op when the launch carried none)."""
        directory = getattr(self, "_acme_directory", None)
        if not directory:
            return
        self._execute_js(
            "(() => {"
            f"  localStorage.setItem({json_mod.dumps(self._ACME_DIRECTORY_KEY)}, {json_mod.dumps(directory)});"
            "  return true;"
            "})()"
        )

    def recover(self) -> bool:
        """Relaunch the app as a fresh SPA boot (the crash-recovery journeys call
        this directly as "reopen the app"; native drivers teardown+launch a fresh
        process — web reopens the page / reloads over the preserved localStorage).

        The one caller that must NOT trigger a reload is the internal bridge-death
        recovery (`http_bridge._check_bridge`, fired only when the bridge socket
        itself errored): there the page is fine and a reload would nuke a live
        test's state — so when we arrive via a bridge-dead flag with the app not
        killed, just clear the flag once the bridge answers."""
        from_bridge_death = self._bridge_dead
        # Patient, boot-class probe: the bridge thread may be pegged inside a
        # page-bound call waiting out an SPA boot — refuse only on a refused
        # connect (process gone), not on silence (see _await_health).
        if not self._await_health(HEAVY_BOOT_TIMEOUT_S):
            return False
        self._bridge_dead = False
        if from_bridge_death and not self._app_killed:
            return True
        self._fresh_boot()
        return True

    def seed_pending_factory_reset(
        self, nest_url: str, handle: str, claim_code: str
    ) -> None:
        """Web impl of the CR-2 seam (drivers/base.py): arrange a stale
        pending-factory-reset slot in the killed page's preserved-context
        localStorage, written in the REAL store format (the bridge writes the
        per-actor registry slot; the wasm `LocalStorageSecretStore` maps no
        global keys), so the launch boot-reconcile reads back a genuine slot and
        drives the identical shared-Rust `RegistryLaunchPersistence` path
        macOS/linux prove. Idempotent (leaves a client-persisted slot verbatim) — the bridge
        does the same-origin write on a throwaway page; page "1" stays dead so
        `recover()` performs the real boot-reconcile pass."""
        self._post("/page/seed-factory-reset", {
            "url": self._spa_url or "",
            "nest_url": nest_url,
            "handle": handle,
            "code": claim_code,
        })

    def set_provider_base_urls(self, urls: dict[str, str]) -> None:
        """Redirect OnboardingMachine provider HTTP calls (vps/dns/nest) at
        a local fake.

        Stashes the base-URL map in the page's `?fauna_e2e_provider_base_urls`
        query param and reloads, so the onboarding page re-mounts and reads
        the param at module load — constructing the wizard machine WITH the
        override from the start (see machine.svelte.ts). After this call the
        page's machine ref and the e2e bridge (`call_machine_method`) share
        one override instance, so seeded state and `start_provisioning` all
        hit the fake. The param survives any later `hard_reload`
        (`location.reload()` preserves the query string).
        """
        self._ensure_agent()
        # Double-encode: inner dumps → JSON blob the page JSON.parses; outer
        # dumps → a JS string literal we can splice into the snippet safely.
        blob_literal = json_mod.dumps(json_mod.dumps(urls))
        # While a finished wizard's launch is held (`launch_progress` /
        # `launch_retry` after `LoggedIn`), install in place, as the native
        # agents always do: a reload there is a cold signed-in reload, which
        # ends the held launch and the deferred work it carries
        # (onboarding.md § Wizard exit handling → *The finished wizard holds
        # until the session is signed in*). The launch re-reads the override
        # at every Retry (`libs/fauna-wasm-launch`), and the param still goes
        # on the URL so a later reload keeps it.
        held = self._execute_js(
            "(() => {"
            "  const held = window.__fauna_launchHeld?.() === true;"
            "  const u = new URL(location.href);"
            f"  u.searchParams.set('fauna_e2e_provider_base_urls', {blob_literal});"
            "  history.replaceState(null, '', u.toString());"
            f"  if (held) window.__fauna_setProviderBaseUrls(JSON.parse({blob_literal}));"
            "  return held;"
            "})()"
        )
        if held is True:
            return
        # Re-mount so onMount's first initOnboardingMachine() picks up the
        # override (hard_reload re-injects the agent + waits for rehydrate).
        self.hard_reload()

    def enable_dns_fake_provider(self) -> None:
        """Enable the wasm fake DNS provider (the wasm twin of native's
        ``FAUNA_DNS_PROVIDER_FAKE``) so a credentialed ``DnsManagementMachine``
        verifies/publishes a ``fake-dns-ok:<zone>`` sentinel credential offline.
        Reaches ``window.__fauna_enableDnsFakeProviderForTest`` (set up in
        ``apps/fauna-web/src/lib/components/RootShell.svelte``). Web-only; native sets the
        env var in its launch config instead.
        """
        self._ensure_agent()
        # Wrap in an async IIFE — `_execute_js` evaluates the expression at the
        # page-evaluate top level, where a bare `await` is a SyntaxError. The hook
        # ensures wasm is loaded then flips the flag; return null so the bridge has
        # a JSON-serializable result.
        self._execute_js(
            "(async () => { await window.__fauna_enableDnsFakeProviderForTest(); "
            "return null; })()"
        )

    def set_conv_poll_secs(self, secs: float | None) -> None:
        """Override the conversations receive rail's **backstop ticker** cadence —
        ``None`` restores the default. Reaches
        ``window.__fauna_setConvPollSecs`` (set up in
        ``apps/fauna-web/src/lib/e2e-automation.ts``); the web twin of native's
        ``FAUNA_CONV_POLL_SECS`` launch env var, which the SPA cannot take.

        **Why it exists.** Under the e2e agent this rail polls every 2 s, so a
        test asserting the *push* arm delivers passes whether or not the push arm
        is alive — the "unable to fail" shape (``testing.md`` § conventions,
        point 14; ``transport.md`` § Push events names this rail as the one the
        push probe deliberately avoids for exactly this reason). Muting the
        ticker leaves the push arm as the only trigger.

        **Effective immediately, including on the sleep already in flight** — the
        SPA re-arms the pending wake at the new interval, so once this returns the
        next ticker sweep is a full new interval away. A caller may therefore mute
        and *then* trigger, with no wall-clock assumption about the old cadence.

        Web-only, and deliberately so: the natives read the env var at launch, so
        their tests spell the cadence in the launch config instead.
        """
        self._ensure_agent()
        arg = "null" if secs is None else json_mod.dumps(float(secs))
        self._execute_js(f"(window.__fauna_setConvPollSecs({arg}), null)")

    def set_conv_push_suppressed(self, on: bool) -> None:
        """Switch the conversations rail's **push + reconnect arms** off (or back
        on). Reaches ``window.__fauna_setConvPushSuppressed`` (set up in
        ``apps/fauna-web/src/lib/e2e-automation.ts``); the web twin of native's
        ``FAUNA_E2E_SUPPRESS_CONV_PUSH``, whose ``conv_push_source`` is
        ``cfg(not(wasm32))`` and therefore unreachable from the SPA.

        Both arms, matching native exactly: that env var makes ``conv_push_source``
        return ``None``, and ``subscribe_reconnects()`` lives inside the same push
        source — so a suppressed native session has no reconnect sweep either.

        The mirror of :meth:`set_conv_poll_secs`. With the push arm inert the
        durable inbox-apply drain is the rail's only path, which is what makes the
        layer-5 web receive proof able to fail (``api-layers.md`` § Inbox &
        Messaging). Web-only; the natives set the env var at launch instead.
        """
        arg = "true" if on else "false"
        self._ensure_agent()
        self._execute_js(f"(window.__fauna_setConvPushSuppressed({arg}), null)")

    def enable_fake_plc_directory(self, url: str) -> None:
        """Point the wasm ATProto custody check (``critical-alerts.md`` feeder
        #1) at a fake PLC directory ``url`` — the wasm twin of native's
        ``FAUNA_ATPROTO_PLC_DIRECTORY_URL`` env var. Reaches
        ``window.__fauna_enableFakePlcDirectoryForTest`` (set up in
        ``apps/fauna-web/src/lib/e2e-automation.ts``), which loads the
        atproto-settings wasm chunk itself if it isn't up yet. Web-only;
        native sets the env var in its launch config instead.
        """
        self._ensure_agent()
        url_json = json_mod.dumps(url)
        self._execute_js(
            "(async () => { await window.__fauna_enableFakePlcDirectoryForTest("
            f"{url_json}); return null; }})()"
        )

    # --- E2E bridge contract: machine method dispatch ---
    #
    # Per the E2E bridge contract (tracked internally): every per-app
    # driver implements
    # call_machine_method(name, json_arg) so test code can fixture
    # OnboardingMachine state without driving the real probe path.
    # Web reaches the wasm OnboardingMachine via window.__fauna_callMachineMethod
    # set up in apps/fauna-web/src/lib/onboarding/machine.svelte.ts.
    def call_machine_method(self, name: str, json_arg: str = "",
                            timeout: float | None = None) -> object:
        """Invoke an OnboardingMachine method by name, passing json_arg.

        json_arg is the JSON-encoded argument as a string (test setters
        accept the raw JSON; other methods get the parsed value). Returns
        whatever the wasm method returns, JSON-stringified across the
        bridge. ``timeout`` bounds the call the way the native bridges'
        ack wait does (`HttpBridgeDriver.call_machine_method`): the evaluate
        awaits the method's promise, so the reply IS the ack; ``None`` keeps
        the bridge's default.
        """
        self._ensure_agent()
        # JSON-escape the args before embedding into the JS expression.
        arg_repr = json_mod.dumps(json_arg)
        name_repr = json_mod.dumps(name)
        # Wait for the call to settle — most methods are async; the
        # observer fires on completion which triggers re-render. Sleep a
        # short moment so subsequent assertions see the new snapshot.
        # The await IS necessary: setHandleCheckSnapshotForTest is sync
        # but returns through a Promise from the wasm-bindgen layer when
        # the agent does `await` on it.
        # Two doors, and which one is open depends on the route. The
        # machine-bound hook only exists once the onboarding page has been
        # mounted (it is that module's install); on a live authenticated session
        # — where the post-auth identity test seeds its pin — the page was never
        # mounted, so the machine-free bridge is the only one up. Prefer the
        # machine hook when present (it serves every name), and fall back rather
        # than failing on a route that simply has no machine.
        script = (
            "(async () => { "
            "const w = window; "
            "const r = typeof w.__fauna_callMachineMethod === 'function' "
            f"? await w.__fauna_callMachineMethod({name_repr}, {arg_repr}) "
            f": await w.__fauna_callMachineFreeMethod({name_repr}, {arg_repr}); "
            "return r === undefined ? null : r; "
            "})()"
        )
        result = self._execute_js(script, timeout=timeout)
        time.sleep(0.1)
        self._sync_state_to_cache()
        return result

    # --- E2E bridge contract: arbitrary command dispatch ---
    #
    # The web twin of the native bridges' `call_command` (HttpBridgeDriver).
    # Domain action layers (conversations) post `conversations_*` commands that
    # the running SPA routes to the shared wasm `ConversationsManager` via
    # `window.__fauna_callCommand` (installed in `#lib/conversations.ts`,
    # `installConversationsCommandHook`). Mirrors `call_machine_method`'s
    # app-side-global dispatch.

    def call_command(self, action: str, payload: dict | None = None, timeout: float = 5.0) -> str | None:
        """Route a bridge command to the SPA's `window.__fauna_callCommand`.

        `payload` is JSON-encoded and passed as a single string arg (the hook
        JSON-parses it). The call is awaited so the wasm mutation + snapshot
        refresh complete before the test reads `data.conversation_threads`.

        Returns the handler's own return value (``None`` when it produces none),
        matching the http-bridge driver — the hook's promise already resolved to
        it and this merely stops discarding it.
        """
        self._ensure_agent()
        payload_json = json_mod.dumps(json_mod.dumps(payload or {}))
        action_repr = json_mod.dumps(action)
        script = (
            "(async () => { "
            "if (typeof window.__fauna_callCommand !== 'function') "
            f"throw new Error('__fauna_callCommand not installed'); "
            f"const r = await window.__fauna_callCommand({action_repr}, {payload_json}); "
            "return r === undefined ? null : r; "
            "})()"
        )
        result = self._execute_js(script)
        # Push the refreshed snapshot to the bridge cache so a subsequent
        # HTTP get_state() (list_threads) sees the post-command state.
        self._sync_state_to_cache()
        return result

    def barrier(self, timeout: float = 10.0) -> None:
        """Convention 14's causal anchor on web.

        `call_command` above awaits the handler's promise, and `#lib/barrier-e2e`
        makes that promise resolve only once no SvelteKit navigation and no
        counted WS-RPC call is in flight, turn by turn (its header, *The two
        completion observables*, owns the bounds) — awaiting a promise alone
        would order this against microtasks only. The state sync
        `call_command` already does then republishes the post-barrier snapshot,
        so a following `get_state()` reads what the barrier waited for.
        """
        self.call_command("barrier", timeout=timeout)

    def set_outbox_drain_hold(self, held: bool) -> None:
        """Set or clear this tab's in-process e2e outbox drain hold
        (`fauna_e2e_agent::OUTBOX_DRAIN_HOLD`). A tab has no environment or
        filesystem, so the hold file the desktop drivers set cannot reach it;
        the tab's own pump reads this flag instead. Driven through
        `helpers/outbox_drain.py`."""
        self.call_command("outbox_drain_hold", {"held": bool(held)})

    # --- Convention 17 layer (c): focus_move / switch_pane, driver-level ---
    #
    # Both doors are overridden here rather than left to the base class's
    # `call_command` default (`drivers/base.py`) because in-page JS has no
    # real key door: an untrusted `KeyboardEvent('keydown', {key: 'Tab'})`
    # dispatched from script moves no focus at all (measured 2026-08-21,
    # bundled Chromium). The browser's own sequential-focus navigation is
    # reachable only from the Playwright side — `page.keyboard.press` goes
    # through CDP as a TRUSTED key event — so these presses go straight to
    # the bridge's bare `/keyboard/press` route (never `/element/key`, which
    # focuses a target element first and would restart the tab order rather
    # than advance it). See `e2e-systematic-ui-walks.md` § Implementation
    # status today → the web-leg entry for the full design ruling; web's
    # registry keeps `focus_move`/`switch_pane` as named refusals pointing
    # back here (`#lib/focus-walk-e2e.ts`), so a caller that reaches them via
    # `call_command` is told where the real door is.

    def focus_move(self, direction: str = "next", times: int = 1) -> None:
        """Advance the keyboard focus `times` positions via real Tab presses.

        Payload rulings mirror `fauna_e2e_agent::focus_move_request`: a
        present-but-malformed `direction`/`times` raises naming the command
        (never silently coerced), and `times` above `_FOCUS_MOVE_MAX_TIMES`
        raises rather than clamps — a clamp would run a command nobody asked
        for. Overrides `PlatformDriver.focus_move` (`drivers/base.py`).
        """
        if direction not in ("next", "prev"):
            raise ValueError(
                f'focus_move: `direction` must be "next" or "prev", got {direction!r}'
            )
        if not isinstance(times, int) or isinstance(times, bool) or times < 0:
            raise ValueError(
                f"focus_move: `times` must be a non-negative integer, got {times!r}"
            )
        if times > _FOCUS_MOVE_MAX_TIMES:
            raise ValueError(
                f"focus_move: `times` is {times}, above the {_FOCUS_MOVE_MAX_TIMES} "
                "cap — the step loop runs on the thread that serves this agent, so "
                "a count that large stalls every later command rather than just "
                "this one"
            )
        key = "Tab" if direction == "next" else "Shift+Tab"
        for _ in range(times):
            self._post("/keyboard/press", {"key": key})
        self._sync_state_to_cache()

    # One shared probe script for `switch_pane`, run after every press (and
    # once, with `markStart` set, before the first). Regions resolve by
    # LANDMARK TYPE, never a hand-written path — the profile page mounts a
    # `<nav class="tabs">` INSIDE `<main>` (routes/profile/[[actorId]]/
    # +page.svelte), so `sidebar` must exclude any `<nav>` that has a `<main>`
    # ancestor. `window.__fauna_switch_pane_start` persists the starting
    # element's identity ACROSS separate `/execute` round trips (a JS local
    # can't survive them) so a later probe can tell whether the ring has
    # cycled all the way back without ever entering the target region.
    _SWITCH_PANE_PROBE_JS = """
    (arg) => {
      const { pane, markStart } = arg;
      if (markStart) { window.__fauna_switch_pane_start = document.activeElement; }
      const region = pane === 'page'
        ? document.querySelector('main:not([hidden])')
        : Array.from(document.querySelectorAll('nav')).find((n) => !n.closest('main'));
      if (!region) return { missing: true };
      const active = document.activeElement;
      return {
        missing: false,
        inside: region.contains(active),
        onBody: active === document.body,
        atStart: !markStart && active === window.__fauna_switch_pane_start,
      };
    }
    """

    def switch_pane(self, pane: str) -> None:
        """Hand the keyboard to the `page` or `sidebar` landmark via real
        Tab/Shift-Tab presses through the real door — DOM has no keystroke
        or API that jumps between landmarks, so this is what a keyboard user
        actually does: press through the ring until `document.activeElement`
        lies inside the target region.

        Four terminations (`e2e-systematic-ui-walks.md` § web leg): already
        inside → no-op; a full ring cycle back to the start WITHOUT ever
        visiting `BODY` (headless Chromium's own wrap discriminator) → no-op
        (the region genuinely has no tab stops in this fixture state); a
        cycle back to the start HAVING visited `BODY` → a focus trap, loud
        refusal; `_FOCUS_MOVE_MAX_TIMES` presses with no termination → loud
        refusal. Overrides `PlatformDriver.switch_pane` (`drivers/base.py`).
        """
        if pane not in ("page", "sidebar"):
            raise ValueError(f'switch_pane: `pane` must be "page" or "sidebar", got {pane!r}')
        self._ensure_agent()
        probe = self._execute_js(self._SWITCH_PANE_PROBE_JS, {"pane": pane, "markStart": True})
        if probe.get("missing"):
            landmark = "`<main>`" if pane == "page" else "`<nav>` outside `<main>`"
            raise RuntimeError(f"switch_pane: no {landmark} landmark found in the DOM")
        if probe["inside"]:
            self._sync_state_to_cache()
            return
        key = "Tab" if pane == "page" else "Shift+Tab"
        saw_body = bool(probe["onBody"])
        for presses in range(1, _FOCUS_MOVE_MAX_TIMES + 1):
            self._post("/keyboard/press", {"key": key})
            probe = self._execute_js(
                self._SWITCH_PANE_PROBE_JS, {"pane": pane, "markStart": False}
            )
            if probe.get("missing"):
                landmark = "`<main>`" if pane == "page" else "`<nav>` outside `<main>`"
                raise RuntimeError(
                    f"switch_pane: no {landmark} landmark found in the DOM "
                    "(disappeared mid-traversal)"
                )
            if probe["onBody"]:
                saw_body = True
            if probe["inside"]:
                self._sync_state_to_cache()
                return
            if probe["atStart"]:
                if saw_body:
                    self._sync_state_to_cache()
                    return  # the region has no tab stops — same ruling macOS recorded
                raise RuntimeError(
                    f"switch_pane: focus never left a cycle of {presses} elements "
                    f"that excludes {pane} — a focus trap"
                )
        raise RuntimeError(
            f"switch_pane: pressing {key} {_FOCUS_MOVE_MAX_TIMES} times never "
            f"reached the {pane} region"
        )

    # --- Test State Protocol (JS eval short-circuit) ---

    def set_state(self, state: dict, timeout: float = 10.0,
                  *, wait_ready: bool = True) -> None:
        """Apply state patch via JS agent (no HTTP polling needed for web).

        ``wait_ready`` is accepted for signature parity with the bridge drivers
        and ignored: there is no deferred-readiness flag here — the patch is a
        synchronous JS call, and the SPA paints its Privacy page immediately
        whether or not the mode has arrived.
        """
        self._ensure_agent()
        session = state.get("session") if isinstance(state, dict) else None
        if isinstance(session, dict) and session.get("secret_hex") and not session.get("actor_id"):
            # The agent writes the session straight into the account registry's
            # localStorage shape (`fauna/index` + `fauna/{actor}/…`), which is
            # keyed by the actor id the secret derives to — derive it here, in
            # Python, since the injected agent script has no wasm to hand.
            from common.accounts import actor_id_hex

            state = {**state, "session": {**session, "actor_id": actor_id_hex(session["secret_hex"])}}
        patch_json = json_mod.dumps(state)
        self._execute_js(f"window.__faunaTestAgent.applyPatch({patch_json})")
        # Hold until every navigation the patch started has landed: the agent
        # counts each on `window.__faunaNavPending` (a `goto` clears its count
        # when it settles; a hard load starts a fresh document with none), and
        # the document has finished loading. The probe carries across a hard
        # load (convention 14 — a state wait, not a fixed sleep).
        settled = {"last": None}

        def _navigation_landed():
            settled["last"] = self._probe_js(
                "({pending: window.__faunaNavPending || 0,"
                " ready: document.readyState, path: location.pathname})"
            )
            last = settled["last"] or {}
            return last.get("pending") == 0 and last.get("ready") == "complete"

        wait_until(
            _navigation_landed,
            max(timeout, budgets.UI_SETTLE_S),
            interval=0.1,
            diagnose=lambda: f"set_state: the patch's navigation never landed: {settled['last']!r}",
        )
        # Re-ensure agent in case navigation caused a full page reload
        self._ensure_agent()
        if isinstance(session, dict) and session.get("secret_hex"):
            # A signing-in patch hard-loads the SPA, which restores the identity
            # from the registry asynchronously: hold until it has (the same wait
            # `hard_reload` makes), so the caller's first actor-scoped command
            # never meets "conversations manager: no identity yet" — the
            # folder-share seats' `enable_real_faunamls` straight after it did.
            self._await_identity_restored()
        self._sync_state_to_cache()

    def get_state(self, path: str | None = None, *,
                  wait_for=None, timeout: float = 5.0) -> dict | None:
        """Read state via JS agent.

        Web state is read via synchronous JS eval, so a read has no stale-data
        window of its own, but a predicate may be waiting on something still to
        happen: as on every driver, ``wait_for`` polls until it holds or
        ``timeout`` passes, then the last state is returned as-is (caller
        decides what to do).
        """
        deadline = time.monotonic() + timeout
        while True:
            result = self._read_agent_state()
            state = json_mod.loads(result) if result else None
            if wait_for is None or (state and wait_for(state)):
                break
            if time.monotonic() >= deadline:
                break
            time.sleep(0.2)  # sleep-ok: poll cadence inside a deadline poll
        if not state:
            return None
        if path:
            for key in path.split("."):
                if isinstance(state, dict):
                    state = state.get(key)
                else:
                    return None
        return state

    # Answered by `_read_agent_state`'s read on a document the agent is not on.
    _NO_AGENT = "__fauna_no_agent__"

    def _read_agent_state(self) -> str | None:
        """The agent's state as JSON, read on whichever document the page holds
        when the read lands.

        An app-driven full reload (web's account switch, `location.href`) can
        commit between `_ensure_agent`'s check and the read, and the injected
        agent does not survive it: a plain evaluate then dies on
        "Execution context was destroyed" or reads `undefined.getState`. The
        state question means the same on the new document, so the read is a
        probe carried across the navigation, and a document without the agent
        gets it re-injected and is asked again — bounded by the same budget a
        probe already has, so a page that never settles still fails loudly.
        """
        deadline = time.monotonic() + _PROBE_NAVIGATION_BUDGET_S
        while True:
            self._ensure_agent()
            result = self._probe_js(
                "typeof window.__faunaTestAgent === 'undefined' "
                f"? {json_mod.dumps(self._NO_AGENT)} "
                ": JSON.stringify(window.__faunaTestAgent.getState())"
            )
            if result != self._NO_AGENT:
                return result
            if time.monotonic() >= deadline:
                raise RuntimeError(
                    "get_state: the test agent was absent from every document "
                    f"the page held for {_PROBE_NAVIGATION_BUDGET_S}s"
                )
            time.sleep(0.3)  # sleep-ok: pacing between re-inject attempts

    def reset(self, timeout: float = 10.0) -> None:
        """Reset app to factory state."""
        # A crash-recovery journey that failed after kill_uncleanly() (before its
        # relaunch) leaves page "1" closed; the session-scoped driver's next reset()
        # must reopen it rather than error on a dead page and cascade-fail the suite.
        if self._app_killed:
            self._fresh_boot()
        self._ensure_agent()
        # The reset action ends in a hard `location.href` navigation (agent.js —
        # wasm module reinit needs a real reload, not SvelteKit's client-side
        # goto), so it's exactly as heavy as `_fresh_boot`'s reload/relaunch and
        # shares the same generous ceiling (HEAVY_BOOT_TIMEOUT_S, above). That
        # navigation can commit before the evaluate's result comes back — the
        # action's own outcome, not a failure — so the bridge answers it as
        # done (`navigates`, web-bridge `evaluate_that_navigates`) instead of
        # "Execution context was destroyed".
        self._post(
            "/execute",
            {"script": f"{self._OLD_DOCUMENT_MARK} = true; "
                       "window.__faunaTestAgent.applyPatch({__action: 'reset'})",
             "arg": None, "navigates": True},
            timeout=HEAVY_BOOT_TIMEOUT_S,
        )
        # The action's navigation comes after its awaited sign-out, so the
        # evaluate can answer while the old page is still up.
        self._await_new_document("the reset's navigation")
        self._ensure_agent()
        self._sync_state_to_cache()

    def logout(self, timeout: float = 10.0) -> None:
        """Clear session, keep data."""
        self._ensure_agent()
        self._execute_js("window.__faunaTestAgent.applyPatch({__action: 'logout'})")
        time.sleep(0.3)
        self._ensure_agent()
        self._sync_state_to_cache()

    def _sync_state_to_cache(self) -> None:
        """Push current JS agent state to the bridge cache for HTTP get_state()."""
        try:
            result = self._execute_js("JSON.stringify(window.__faunaTestAgent.getState())")
            if result:
                self._post("/app/state", {
                    "last_command_id": "js_eval",
                    "state": json_mod.loads(result),
                })
        except Exception:
            pass  # Agent may be unavailable mid-navigation
