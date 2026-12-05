"""A file another cloud service keeps online-only in a bound folder is left
where it is: it does not upload, it is not handed to your other devices, and it
stays in the folder's set — until its bytes are back on this computer.

Owner: ``docs/goal/behavior/on-demand-files.md`` § A placeholder is
present-but-unreadable (reported by the scan, never read, never taken for
absent) and, for the apple binding, ``docs/goal/behavior/on-demand-files-apple.md``
§ Apple File Provider binding (a bound always-resident location inside ANOTHER
provider's tree: a *dataless* file there is reported, never read — it does not
upload and is not served to a peer until opened on this device, and evicting it
never deletes it from the set).

**What this pins that the tier below cannot.** The predicate
(``fauna_sync_engine::placeholder::is_cloud_placeholder``) is pinned by its
unit tests over a synthetic flags value. What they cannot answer is whether
every caller's guard holds between real seats — the watcher and the scan that
would upload the file, the serve door a sibling asks, the reconcile that would
read a file it cannot read as a delete.

**The seam.** Userland cannot set ``SF_DATALESS`` (``chflags`` refuses it), so
on macOS the test marks the file through the agent's test-only
``SetDatalessForTest`` request, which answers *dataless* ABOVE the flag read
(``placeholder::dataless_witness``) — every guard runs exactly as for a real
evicted file, and no release build carries the seam (convention 15). The mark
names the file's inode, so a NEW file is marked where it is staged and then
renamed into the bound folder: the watcher never sees it local.

**The journey.** Two seats of one account, no operator (convention 16), each
the platform's pair mode (tui's macOS leg, then the macOS app):

1. seat a writes ``kept`` and it lands on seat b byte for byte; b's probe of
   a's peer leg for it is admitted and served (the control);
2. ``kept`` is evicted on a — b's same probe is now served NOTHING, every key
   answered missing (a peer's ask declined, never hydrated to serve);
3. a new file ``online`` arrives in a's folder already online-only, beside a
   plain file ``plain`` written at the same moment: ``plain`` reaches b, and
   ``online`` never does — b's engine takes up no row for it and a's agent
   logs no upload of it, so its absence is not a slow sync;
4. ``kept`` is still in the set on both seats — on b's disk with b's synced
   row, so nothing read the eviction as a delete;
5. the bytes come back (the mark lifted, then the write the provider's
   download makes): ``online`` reaches b, and b's probe of ``kept`` is served
   again.

Every wait is a deadline poll on state (convention 14).

**Which hosts.** macOS alone for now (``host_platform``): the seam is the
apple one; windows sets the real ``FILE_ATTRIBUTE_OFFLINE`` instead and widens
this witness there. A linux bound folder carries no per-file attribute to read
(``on-demand-files-linux.md`` § Linux FUSE binding), so the linux column is
left to its own ruling.
"""

import contextlib
import os
import secrets
import shutil
import sys
import tempfile
from pathlib import Path

import pytest

from common import user_create_folder
from helpers import sync_seats
from helpers.folder_content import _log_path, atomic_write
from helpers.waiting import wait_until
from tests.test_device_direct_path_admits_only_your_devices import _dial_target, _folder_id
from tests.test_device_to_device_file_transfer import (
    SIBLING_WINDOW,
    STARTUP_WINDOW,
    WINDOW,
    _account,
    _await_bytes,
    _await_siblings,
    seat_pairs,
)

pytestmark = [
    pytest.mark.tier_3,
    # tui leads on its macOS leg; the macOS app runs its native pair through
    # the same seat seam — the guard lives in the one sync agent each spawns.
    pytest.mark.tui,
    pytest.mark.macos,
    # The seam is the apple dataless one (module docstring, *Which hosts*).
    pytest.mark.host_platform("macos"),
]

_SEAT_PAIRS = [
    pytest.param(pair, id=sync_seats.seat_set_param_id(pair))
    for pair in seat_pairs(sys.platform)
]

# Under one chunk, so each file crosses as one sealed body.
BODY_BYTES = 64 * 1024 + 7


def _seat_factory(nest_instance, request, account, folder, tmp, run_token, seat_pair):
    from tests.test_filesync_seats import harness_sign_in

    port, url, secret_key, actor_id, handle = account
    modes = dict(zip(sync_seats.seat_names(len(seat_pair)), seat_pair))

    def seat(seat_name: str):
        return sync_seats.make_seat(
            modes[seat_name],
            name=seat_name,
            run_token=run_token,
            root=tmp / seat_name,
            node_url=url,
            node_port=port,
            folder=folder,
            sign_in=harness_sign_in(url, secret_key, actor_id, handle),
            request=request,
        )

    return seat


def _set_dataless(seat, path: Path, dataless: bool) -> None:
    client = seat.agent_client()
    assert client is not None, f"seat {seat.name} has no agent to mark {path}\n{seat.diagnostics()}"
    client.set_dataless(path, dataless)


def _uploaded(seat, name: str) -> bool:
    logged = _log_path(name)
    return any("file uploaded" in line and logged in line for line in seat.agent_log_lines())


@pytest.mark.timeout(int(2 * STARTUP_WINDOW + SIBLING_WINDOW + 5 * WINDOW + 180))
@pytest.mark.parametrize("seat_pair", _SEAT_PAIRS)
@pytest.mark.feature("local-folder-sync")
def test_an_online_only_file_is_not_uploaded_served_or_deleted_until_its_bytes_are_back(
    nest_instance, request, seat_pair
):
    """A file another provider keeps online-only on seat ``a`` neither uploads
    nor is served to seat ``b``, and stays in the set, until its bytes are back
    on ``a``; a plain file beside it syncs throughout."""
    account = _account(nest_instance)
    port, url, secret_key = account[0], account[1], account[2]
    folder = f"online-only-{secrets.token_hex(4)}"
    user_create_folder(port, folder, secret_key=secret_key, base_url=url)

    run_token = sync_seats.new_run_token(seats=2)
    kept, online, plain = (f"{run_token}-{n}.bin" for n in ("kept", "online", "plain"))
    bodies = {n: secrets.token_bytes(BODY_BYTES) for n in (kept, online, plain)}
    tmp = Path(tempfile.mkdtemp(prefix=f"fauna-{folder}-"))
    # Beside the seats, on the same volume: a rename from here keeps the inode
    # the mark names.
    stage = tmp / "stage"
    stage.mkdir()
    seat = _seat_factory(nest_instance, request, account, folder, tmp, run_token, seat_pair)

    try:
        with contextlib.ExitStack() as stack:
            a = stack.enter_context(seat("a"))
            b = stack.enter_context(seat("b"))
            a.await_ready(STARTUP_WINDOW)
            b.await_ready(STARTUP_WINDOW)
            where = lambda: (  # noqa: E731
                f"\n--- seat a ---\n{a.diagnostics()}\n--- seat b ---\n{b.diagnostics()}"
            )
            _await_siblings(b, a, "before the probes")

            # ── 1. the control: kept syncs, and a serves it to b ──
            (a.path / kept).write_bytes(bodies[kept])
            _await_bytes(b, kept, bodies[kept], "the kept file", a)
            target = _dial_target(a)
            folder_id = _folder_id(a, folder)
            probe = lambda: b.agent_client(timeout=60.0).probe_peer_leg(  # noqa: E731
                target, folder_id, relative_path=kept
            )
            control = probe()
            assert control.get("dialed") and control.get("admitted"), (
                f"[control] seat b was not admitted by seat a — the probes below "
                f"prove nothing until it is: {control!r}{where()}"
            )
            assert control.get("store_keys") and control.get("bodies") and not control.get("missing"), (
                f"[control] seat a did not serve b every chunk of {kept!r} while its "
                f"bytes were local: {control!r}{where()}"
            )

            # ── 2. kept is evicted on a: a peer's ask is declined ──
            _set_dataless(a, a.path / kept, True)
            evicted = probe()
            assert evicted.get("admitted") and not evicted.get("bodies"), (
                f"seat a served {len(evicted.get('bodies') or [])} chunk(s) of {kept!r} "
                f"after it was evicted — an online-only file must never be read to "
                f"serve a peer: {evicted!r}{where()}"
            )
            assert set(evicted.get("missing") or []) == set(control["store_keys"]), (
                f"seat a did not answer every key of the evicted {kept!r} as missing: "
                f"{evicted!r}{where()}"
            )

            # ── 3. a new online-only file arrives beside a plain one ──
            staged = stage / online
            staged.write_bytes(bodies[online])
            _set_dataless(a, staged, True)
            os.rename(staged, a.path / online)
            atomic_write(a.path / plain, bodies[plain])
            _await_bytes(b, plain, bodies[plain], "the plain file beside the online-only one", a)
            wait_until(
                lambda: _uploaded(a, plain), WINDOW, interval=1.0,
                diagnose=lambda: f"seat a never logged the upload of {plain!r}{where()}",
            )
            assert not _uploaded(a, online), (
                f"seat a uploaded {online!r} although its bytes were online-only{where()}"
            )
            assert not (b.path / online).exists() and online not in b.sync_entry_paths(), (
                f"{online!r} reached seat b while it was online-only on seat a "
                f"(on b's disk: {(b.path / online).exists()}){where()}"
            )

            # ── 4. kept is still in the set on both seats ──
            assert (a.path / kept).exists(), f"{kept!r} vanished from seat a{where()}"
            assert (b.path / kept).read_bytes() == bodies[kept], (
                f"the evicted {kept!r} was deleted or changed on seat b — the eviction "
                f"was read as a delete{where()}"
            )
            assert (b.sync_entry_states().get(kept) or ("",))[0] == "synced", (
                f"seat b's row for {kept!r} is {b.sync_entry_states().get(kept)!r}, not "
                f"synced{where()}"
            )

            # ── 5. the bytes come back, and both sync again ──
            _set_dataless(a, a.path / online, False)
            _set_dataless(a, a.path / kept, False)
            # The provider's download writes the bytes in place (same inode).
            for name in (online, kept):
                with open(a.path / name, "r+b") as f:
                    f.write(bodies[name])
            _await_bytes(b, online, bodies[online], "the online-only file once its bytes are back", a)
            last: list = []

            def served_again() -> bool:
                last[:] = [probe()]
                return bool(last[0].get("bodies")) and not last[0].get("missing")

            wait_until(
                served_again, WINDOW, interval=2.0,
                diagnose=lambda: (
                    f"seat a never served {kept!r} again after its bytes were back: "
                    f"{last!r}{where()}"
                ),
            )
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
