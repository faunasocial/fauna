"""Shared UI-only admin steps for the `live_box` tests (tier_4, the live nest).

Every live-box test reaches the admin shell the same way — import the admin
secret, type a handle, run the REAL handle check, then branch on what the
wizard surfaces (sign in on a box we already administer, claim on an
unclaimed one) — and the mail-bearing ones then enable mail and approve the
co-located bridges through the same admin UI. These steps were copied verbatim
between ``test_mail_zero_cheat_live.py`` and ``test_activitypub_live.py``;
they live here once so the bootstrap test (``test_live_box_bootstrap.py``) and
both siblings drive one shape.

Nothing here calls a nest API or a test-hooks route: every mutation is an app
UI action (convention 8), every page is reached by clicks — the tab, then the
shell rail's ``admin-nav-row[…]`` / ``settings-nav-row[…]`` row, never the nav
patch — and every wait polls observable state (convention 14). The rail-row ids
are on tui today; the other six apps gain them in trickle-down rows, so a live
run on one of those fails at the first rail click until then. Nothing here factory-resets — a caller that wants a reset does it itself,
visibly (the shared-box carve-out, ``testing.md`` § The shared-box rule).
"""

from __future__ import annotations

import smtplib
import socket
import ssl
import time

import pytest

from helpers import box_actions
from helpers.live_handle import handle_override, sign_in_handle


def dump(app, ids) -> str:
    """Visibility of ``ids`` plus the accessibility tree — the self-diagnosing
    tail every live-box failure message carries."""
    vis = {}
    for eid in ids:
        try:
            vis[eid] = app.driver.is_visible(eid)
        except Exception as e:
            vis[eid] = f"<err {e}>"
    try:
        tree = app.driver.tree()
    except Exception as e:
        tree = f"(tree dump failed: {e})"
    return f"visibility: {vis}\n--- accessibility tree ---\n{tree}"


def wait_connected(app, timeout: float = 90.0) -> None:
    """Wait until the sidebar connection-status indicator reads Connected —
    the authed shell renders before ``start_ws_rpc()``'s async ``connect()``
    completes, so driving any WS-RPC-backed UI before this would hit
    "rpc disconnected"."""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        try:
            last = app.driver.get_text("connection-status") or ""
        except Exception:
            last = ""
        if last.startswith("Connected"):
            return
        time.sleep(1.5)
    pytest.fail(
        f"WS-RPC never reached Connected within {timeout:.0f}s (last status: "
        f"{last!r}) — the post-onboarding session did not establish a live "
        f"connection.\n" + dump(app, ("connection-status", "error-message", "feed-tab"))
    )


def wait_logged_in(app, timeout: float = 150.0) -> None:
    """Wait for the feed view, driving the launch screen's retry on a
    transient connect error (a cold launch against a remote nest can surface
    one), and declining the one-tap trust offer a sign-in can end on
    (onboarding.md § 3b-ter: whether it shows depends on what the box runs;
    2026-10-23 a fauna.build sign-in parked there and never reached the feed).
    Declining is the default every journey helper takes."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if app.driver.is_visible("feed-view") or app.driver.is_visible("feed-tab"):
            return
        for button in ("launch-retry-button", "trust-box-skip-button"):
            if app.driver.is_visible(button):
                try:
                    app.driver.click(button)
                except Exception:
                    pass
        time.sleep(2.0)
    pytest.fail(
        f"client never reached the feed view within {timeout:.0f}s.\n"
        + dump(app, ("feed-view", "feed-tab", "launch-retry-button",
                     "launch-transient-error", "error-message",
                     "nat-mode-confirm-button", "claim-code-input",
                     "trust-box-skip-button"))
    )


def reach_admin_shell(
    app,
    *,
    nest_url: str,
    secret_hex: str,
    claim_code: str = "",
    claim_handle: str = "",
    nat_mode: str | None = None,
) -> str:
    """Import the admin identity and reach the logged-in shell purely through
    the wizard, branching on whatever the real handle check surfaces. Returns
    ``"claimed-fresh"`` or ``"signed-in"``.

    The typed handle is ``sign_in_handle(nest_url)``: the caller's override
    (``FAUNA_LIVE_HANDLE`` / ``FAUNA_LIVE_MAIL_ADDRESS``) when set, else a
    probe localpart on the box's own host. On an already-registered identity
    the nest's silent challenge answers with the REGISTERED handle and the
    wizard signs in as that one, so what gets typed is a routing input, not an
    identity claim (``helpers/live_handle.py``).

    ``claim_handle`` is an explicit handle to type instead — the one the box
    was provisioned under (``live_box_door.mailbox``, the staging-box file's
    ``handle``), so a claim-fresh run claims under the box's own identity with
    nothing exported. It is typed on a claimed box too, where it signs in.

    ``nat_mode`` (``"public"``/``"private"``) is the NAT-mode choice made on a
    claim; ``None`` accepts the page's pre-selected seed.
    """
    ob = app.onboarding
    typed = claim_handle.strip() or sign_in_handle(nest_url)
    ob.navigate_to_status()
    ob.import_key(secret_hex)        # → handle_entry
    ob.fill_handle(typed)
    ob.run_handle_check(timeout=60)  # real DoH probe of the handle's domain
    ob.submit_handle()

    deadline = time.monotonic() + 120.0
    while time.monotonic() < deadline:
        if app.driver.is_visible("feed-view") or app.driver.is_visible("feed-tab"):
            return "signed-in"  # already claimed by us → wizard signed in
        if app.driver.is_visible("claim-code-input"):
            # A probe handle must never CLAIM a box: the claim would bake the
            # probe in as the admin's real handle — and, through its domain
            # suffix, as the deployment's identity (claim_core.rs) — which is
            # damage no teardown can undo. Claiming is an explicit-handle act.
            if not claim_handle.strip() and not handle_override():
                pytest.fail(
                    "the nest is UNCLAIMED (claim-code page reached) and the "
                    f"handle typed was the derivation probe {typed!r}. Claiming "
                    "would register that probe as the admin's real handle — "
                    "refusing. A claim-fresh run must name its handle: pass "
                    "claim_handle (the box file's handle) or set FAUNA_LIVE_HANDLE "
                    "(plus FAUNA_LIVE_CLAIM_CODE)."
                )
            if not claim_code:
                pytest.fail(
                    "the nest is UNCLAIMED (claim-code page reached) but "
                    "FAUNA_LIVE_CLAIM_CODE is not set."
                )
            app.driver.clear_and_type("claim-code-input", claim_code)
            app.driver.click("claim-code-submit-button")
            # NAT-mode choice — the terminal admin-path step, reached
            # directly on claim completion (no-modes retirement, 2026-07-12).
            app.driver.wait_for("nat-mode-confirm-button", timeout=60)
            app.onboarding.finish_nat_mode(mode=nat_mode)
            wait_logged_in(app)
            box_actions.record(nest_url, "claimed through the app",
                               detail={"nat_mode": nat_mode or "seeded"})
            return "claimed-fresh"
        if app.driver.is_visible("launch-retry-button"):
            try:
                app.driver.click("launch-retry-button")
            except Exception:
                pass
        time.sleep(2.0)

    pytest.fail(
        "after the real handle check, the wizard reached neither the feed "
        "(signed-in) nor the claim-code page (unclaimed) within 120s.\n"
        + dump(app, ("feed-view", "feed-tab", "claim-code-input",
                     "handle-message-area", "error-message",
                     "launch-retry-button"))
    )


def enable_mail(app, password: str, *, box: str | None = None) -> bool:
    """Enable mail (PLAIN password) through the mail-settings UI, reached by
    clicks, then make sure the deployment-wide switch is on
    (:func:`ensure_deployment_mail_on`). Returns True when this call minted the
    admin's credential, False when one already existed — the switch is checked
    either way: a credential says nothing about the switch, and an off switch
    keeps every mail port closed (`mail-bridge-lifecycle.md` § Default-off on
    first claim). ``box`` is the nest the app drives, for the box record
    (None: the run's box — `helpers.box_actions`)."""
    app.mail_settings.open_by_click()
    if app.mail_settings.wait_for_credential_count_at_least(1, timeout=12.0):
        ensure_deployment_mail_on(app, box=box)
        return False  # the credential already existed
    app.mail_settings.enable_mail_plain(password, display_name="Default")
    assert app.mail_settings.wait_for_credential_count_at_least(1, timeout=40.0), (
        "enabling mail did not mint a credential. mail-page error: "
        f"{app.mail_settings.page_error_text(timeout=3.0)!r}; "
        f"app error: {app.error_text()!r}"
    )
    box_actions.record(box, "admin mail credential minted through the app")
    ensure_deployment_mail_on(app, box=box)
    return True


#: The display name of the PLAIN credential a destructive live mail module adds
#: when the mailbox already exists with a password it cannot know
#: (:func:`enable_mail_login`). Its credential id derives as ``e2e``.
E2E_CREDENTIAL = "E2E"


def sub_addressed_login(address: str, credential_id: str) -> str:
    """The MUA username of credential ``credential_id`` on ``address``'s
    mailbox — ``<local>+<credential_id>@<domain>`` (`mail-credentials.md`
    § MUA-username, RFC 5233 sub-addressing)."""
    local, _, domain = address.partition("@")
    return f"{local}+{credential_id}@{domain}"


def known_mail_logins(address: str) -> tuple[str, ...]:
    """Every username a module may log in as with the box's mailbox password,
    in the order to try them: the default credential (bare address), then the
    ``E2E`` credential :func:`enable_mail_login` adds when the default one's
    password is not the box's."""
    return (address, sub_addressed_login(address, "e2e"))


def enable_mail_login(app, address: str, password: str, *, box: str | None = None) -> str:
    """:func:`enable_mail`, then the username ``password`` logs in as.

    A re-claim of a factory-reset box by the same identity RESTORES the
    account's mailbox from its custody (`mail-credentials.md` § A nest that
    lost the mailbox) — and the first claim's serving enablement minted that
    mailbox with a GENERATED password (`onboarding.md` § 3b), so the default
    credential's password is not the box's. No surface resets a credential's
    password, so a PLAIN ``E2E`` credential carrying ``password`` is added
    through the add-credential form (once — an existing ``E2E`` row is
    reused), and its sub-addressed username is returned. When this call minted
    the default credential itself, the bare address is the login."""
    if enable_mail(app, password, box=box):
        return address
    ms = app.mail_settings
    ms.open_by_click()
    count = ms.credential_count()
    for index in range(count):
        if ms.credential_name(index) == E2E_CREDENTIAL:
            return ms.credential_username(index)
    ms.add_credential_plain(E2E_CREDENTIAL, password)
    assert ms.wait_for_credential_count_at_least(count + 1, timeout=40.0), (
        "adding the E2E mail credential did not land a row. mail-page error: "
        f"{ms.page_error_text(timeout=3.0)!r}; app error: {app.error_text()!r}"
    )
    for index in range(ms.credential_count()):
        if ms.credential_name(index) == E2E_CREDENTIAL:
            box_actions.record(box, "E2E mail credential added through the app")
            return ms.credential_username(index)
    pytest.fail(
        f"no {E2E_CREDENTIAL!r} row on the mail-settings roster after adding it; "
        f"rows: {[ms.credential_name(i) for i in range(ms.credential_count())]}"
    )


def bring_box_mail_up(app, password: str | None, *, box: str | None = None) -> bool:
    """A kept box's mail step: with a stored password, :func:`enable_mail`
    (credential, then the switch); without one — a resume whose admin
    credential this run did not mint — the deployment switch alone. Returns
    True only when this call minted the credential. The switch is checked on
    every path: it, not the credential, brings the bridges up (a resume that
    skipped it left test.fauna.build's mail ports shut, 2026-11-10)."""
    if password:
        return enable_mail(app, password, box=box)
    ensure_deployment_mail_on(app, box=box)
    return False


_MAIL_SWITCH = "admin-mail-enabled-toggle"
_MAIL_NOTICE = "admin-mail-unavailable-notice"


def ensure_deployment_mail_on(app, *, timeout: float = 60.0, box: str | None = None) -> bool:
    """Turn the deployment-wide mail switch (``admin-mail-enabled-toggle`` →
    ``set_mail_enabled``) on through the admin Mail page, reached by clicks.

    The switch is what brings the MTA/MDA bridge services up; an unset switch
    reads off, and the admin's own mail credential does not set it. Returns True
    when this call clicked it, False when it already read ``on``. A box that
    cannot enable mail (``unavailable``) fails with the page's notice. Each wait
    polls the toggle's ``state`` attribute (convention 14); the click is made
    once, never re-clicked into an overshoot."""
    app.admin.open_page_by_click("admin-mail", _MAIL_SWITCH)

    def _state():
        return app.driver.get_attr(_MAIL_SWITCH, "state") if app.driver.count(_MAIL_SWITCH) else None

    deadline = time.monotonic() + timeout
    state = _state()
    while state not in ("on", "off", "unavailable") and time.monotonic() < deadline:
        time.sleep(0.5)
        state = _state()
    if state == "on":
        return False
    if state == "unavailable":
        notice = (app.driver.get_text(_MAIL_NOTICE)
                  if app.driver.count(_MAIL_NOTICE) else "")
        pytest.fail(f"this box cannot enable mail: {notice!r}")
    assert state == "off", (
        f"the deployment mail switch never hydrated (state={state!r}); "
        f"app error: {app.error_text()!r}"
    )
    app.driver.click(_MAIL_SWITCH)
    while time.monotonic() < deadline:
        state = _state()
        if state == "on":
            box_actions.record(box, "mail enabled (the deployment switch) through the app")
            return True
        time.sleep(0.5)
    pytest.fail(
        f"turning the deployment mail switch on did not take (state={state!r}); "
        f"app error: {app.error_text()!r}"
    )


def approve_pending_bridges(app, *, timeout: float = 150.0, box: str | None = None) -> int:
    """Approve the co-located mail bridge(s) through the admin UI; returns how
    many approve clicks landed.

    The MDA/MTA cold-boot and ``request_enrollment`` **asynchronously** — the
    pending row can appear tens of seconds after mail is enabled. So poll
    (re-opening the page by its rail row each round to refresh the list) until a pending row
    appears, approve every pending row, and return only once the list has
    drained *after* at least one approval — a late-enrolling bridge is still
    caught. Returns 0 at the deadline if nothing ever enrolled; the caller's
    own serving wait is the real assertion."""
    deadline = time.monotonic() + timeout
    approved = 0
    while time.monotonic() < deadline:
        app.admin.open_bridges_pending_by_click()
        n = app.driver.count("admin-bridges-pending-pubkey-hex")
        if n == 0:
            if approved:
                box_actions.record(box, "mail bridges approved through the app",
                                   detail={"approvals": approved})
                return approved  # approved + the pending list has drained
            time.sleep(3.0)
            continue  # bridge hasn't enrolled yet — keep waiting
        for i in range(n):
            try:
                app.driver.click("admin-bridges-pending-approve-button", index=i)
                approved += 1
            except Exception:
                pass
        time.sleep(3.0)
    if approved:
        box_actions.record(box, "mail bridges approved through the app",
                           detail={"approvals": approved})
    return approved


def wait_port_open(host: str, port: int, timeout: float = 150.0) -> None:
    """Poll until ``host:port`` accepts a TCP connection."""
    import socket

    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        try:
            with socket.create_connection((host, port), timeout=4.0):
                return
        except OSError as e:
            last = str(e)
            time.sleep(3.0)
    pytest.fail(
        f"{host}:{port} never accepted a connection within {timeout:.0f}s "
        f"(last: {last})."
    )


# ── strict-TLS mail-port probes (stdlib, default trust store) ──────────────
# Lifted from test_live_box_bootstrap.py so the staging-box provisioning
# test drives the same probes.


def strict_tls_greets(host: str, port: int) -> tuple[bool, str]:
    """Implicit-TLS port (993/465): strict handshake for SNI ``host``, then the
    protocol greeting (``* OK`` / ``220``)."""
    try:
        with socket.create_connection((host, port), timeout=10) as raw:
            with ssl.create_default_context().wrap_socket(raw, server_hostname=host) as tls:
                tls.settimeout(15)
                banner = tls.recv(512).decode("utf-8", "replace").strip()
    except (OSError, ssl.SSLError) as e:
        return False, f"{type(e).__name__}: {e}"
    ok = banner.startswith("* OK") if port == 993 else banner.startswith("220")
    return ok, banner[:120]


def strict_starttls_587(host: str) -> tuple[bool, str]:
    try:
        with smtplib.SMTP(host, 587, timeout=15) as smtp:
            smtp.ehlo()
            code, msg = smtp.starttls(context=ssl.create_default_context())
            smtp.ehlo()
            return code == 220, f"STARTTLS {code} {msg!r}"
    except (OSError, ssl.SSLError, smtplib.SMTPException) as e:
        return False, f"{type(e).__name__}: {e}"


def strict_mail_ports(host: str) -> dict[int, tuple[bool, str]]:
    return {
        993: strict_tls_greets(host, 993),
        465: strict_tls_greets(host, 465),
        587: strict_starttls_587(host),
    }
