"""The Local Network prompt on a real iPhone shows the approved string, and a
sibling device converges once the prompt is allowed.

Owner: ``docs/goal/architecture/account-sync-plane.md`` § Implementation status
today, the 2026-11-15 record of the iOS local-network usage string: both
Fauna-iOS property lists hold ``NSLocalNetworkUsageDescription`` (pinned
headlessly by ``test_apple_identifier_pins.py``), and what is owed is a real
iPhone showing that string at the peer leg's first LAN dial, with a sibling
converging after the grant. A simulator never counts: simulators do not enforce
the permission. The approved wording is the public-texts inventory's
(``helpers.public_texts.local_network_usage_string``, the same source as the
plist pin).

**The alert is a SpringBoard alert, so a mechanism reads it, not an eye.** The
store driver (``apps/fauna-apple/StoreDriver/``, host half
``helpers/ios_store_driver.py``) is an XCUITest runner on the paired phone. Its
``testLocalNetworkAlert`` reads the alert through
``XCUIApplication(bundleIdentifier: "com.apple.springboard")``, reports its
title and texts on ``STORE-DRIVER local_network_alert`` lines, and taps Allow.
The host compares the texts with the approved string
(``ios_store_driver.judge_alert``).

**Order, so that a missing alert means something.** iOS asks only when the app
first dials a private-range address, and the leg dials only the candidates its
siblings published in the account's replica. So:

1. the tui sibling signs in to the account on this machine and is ready, so its
   candidates are in the replica before the phone's leg ever runs;
2. the phone's app is deleted (which resets iOS's record of the grant) and
   TestFlight installs it again, through the store driver's own obtain step —
   never a developer install; if the delete cannot be done, the run skips as
   the environment, never passes;
3. the phone signs in and the alert is read. With the sibling already on the
   account, no alert is a failure, not the environment.

**Convergence after the grant.** tui's agent must then admit the phone over
the peer leg (its ``peer_files`` reading counts a sibling), and a muted word
added on tui must be listed on the phone. **The nest stays up:** the store build
signs in to the live staging box (``test.fauna.build``), which this run shares
with others and never stops. What proves the direct path is tui's own reading
that the phone is an admitted sibling, which only the peer leg produces; that
the nest-down convergence holds is the harness's tui+phone case
(``test_devices_in_step_without_the_nest.py``), run against a nest the harness
can stop.

**Environment.** It needs ``ios_store_driver.DEVICE_NEED`` and the account
``test_ios_store_install.py`` signs in with; the tui sibling drives the shared
box, so the test is ``live_box`` (``FAUNA_E2E_LIVE=1``). The tui sibling must be
on the phone's network: the phone's Wi-Fi must reach this machine's address.
Without a paired phone every test here skips as ``skip_environment``.
"""

from __future__ import annotations

import secrets
import tempfile
from pathlib import Path

import pytest

from helpers import ios_store_driver as store
from helpers import sync_seats
from helpers.app_surface import skip_environment
from helpers.public_texts import local_network_usage_string
from helpers.store_install_account import APP_STORE_ACCOUNT, STORE_BOX, witness_account
from helpers.waiting import wait_until
from tests.artifact.test_ios_store_install import (  # noqa: F401 — fixtures
    _environment_or_fail,
    _runner_env,
    device,
    repo,
)
from tests.test_device_to_device_file_transfer import SIBLING_WINDOW, STARTUP_WINDOW, WINDOW
from tests.test_filesync_seats import live_sign_in

pytestmark = [
    pytest.mark.tier_4,
    pytest.mark.ios,
    pytest.mark.tui,
    pytest.mark.live_box,
    pytest.mark.live_nest,
]

#: The set the tui sibling binds on the tester's account, adopted on every run.
SIBLING_SET = "lan-alert"


def _reset_install(device, repo) -> dict:
    """Delete the app and have TestFlight install it again (step 2)."""
    if store.is_installed(device):
        why = store.uninstall(device)
        if why:
            skip_environment(
                f"the app could not be deleted from {device.name or device.udid}, so iOS's "
                f"Local Network record is not reset: {why} ({store.DEVICE_NEED})"
            )
    outcome = store.run_test(repo, device, store.OBTAIN_TEST, _runner_env())
    _environment_or_fail(outcome)
    install = store.install_classification(device)
    assert install["installed"], f"TestFlight showed the app installed, but devicectl lists none: {install}"
    assert not install["listed_as_developer_app"] and install["built_by_developer"] is not True, (
        f"the device classes the reinstall as a developer app ({install}), not TestFlight's delivery"
    )
    return install


def test_the_local_network_alert_shows_the_approved_string_and_a_sibling_converges(
    device, repo, request
):
    approved = local_network_usage_string()
    account = witness_account(APP_STORE_ACCOUNT)
    tmp = Path(tempfile.mkdtemp(prefix="fauna-row-5817-lan-alert-"))
    sibling = sync_seats.make_seat(
        "tui",
        name="a",
        run_token=sync_seats.new_run_token(seats=2),
        root=tmp / "a",
        node_url=f"https://{STORE_BOX}",
        node_port=None,
        folder=SIBLING_SET,
        sign_in=live_sign_in(account.secret_hex, account.handle),
        request=request,
    )
    word = f"lanalert{secrets.token_hex(3)}"
    with sibling as a:
        # Step 1: the sibling is on the account before the phone's leg runs.
        a.await_ready(STARTUP_WINDOW)

        # Step 2: a fresh install, so iOS asks again.
        install = _reset_install(device, repo)

        # Step 3: sign in and read the alert.
        env = _runner_env(account)
        alert = store.run_test(repo, device, store.LOCAL_NETWORK_ALERT_TEST, env,
                               secrets=(account.secret_hex,))
        verdict = store.judge_alert(alert, approved, sibling_in_reach=True,
                                    version=install.get("version"))
        if verdict.kind == "environment":
            skip_environment(f"{verdict.reason} ({store.DEVICE_NEED})")
        assert verdict.kind == "pass", verdict.reason

        # Convergence: tui admits the phone over the peer leg …
        wait_until(
            lambda: (a.peer_files() or {}).get("siblings", 0) >= 1,
            SIBLING_WINDOW, interval=2.0,
            diagnose=lambda: (
                f"after the grant, tui's agent never admitted the phone over the peer leg "
                f"(last reading {a.peer_files()!r}); is the phone's Wi-Fi on this machine's "
                f"network?\n{a.diagnostics()}"
            ),
        )
        # … and the word added on tui is listed on the phone.
        a.app.muted_words.navigate()
        a.app.muted_words.add(word)
        try:
            assert a.app.muted_words.wait_for_word(word, timeout=WINDOW), (
                f"tui's own add of {word!r} never listed (words {a.app.muted_words.words()!r}, "
                f"error {a.app.error_text()!r})"
            )
            env["FAUNA_STORE_MUTED_WORD"] = word
            listed = store.run_test(repo, device, store.MUTED_WORD_TEST, env,
                                    secrets=(account.secret_hex,))
            _environment_or_fail(listed)
        finally:
            # The tester's account is shared by every run: take the word back.
            words = a.app.muted_words.words()
            if word in words:
                a.app.muted_words.remove(words.index(word))
