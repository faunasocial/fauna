"""The macOS photo-library venue's ONE human step — the Photos grant — in under a minute.

Run by a person at the macOS VM's screen: `just mac-photos-e2e-grant`. Everything
that needs no human happens first (preflight, finding the build and the signing
identity); only then does it print the "input needed now" line, and the two dialogs
follow within seconds of each other:

1. the keychain asking whether `codesign` may use the Apple Development key — only
   when the staged bundle has to be (re)signed, i.e. after a rebuild; answer with
   the login password and **Always Allow** so later rebuilds sign unattended;
2. Photos access for "Fauna E2E Photos" — **Allow**. Given once: TCC keys it on the
   bundle's designated requirement, which survives rebuilds.

No nest, no pytest, no e2e slot queue: those are what made a pytest-driven grant
wait an unpredictable time before asking for anything. Already granted, it answers
in seconds with no dialog at all. Mechanism and rationale:
`tests/e2e-unified/drivers/macos.py` § the photo-library venue; owner
`docs/goal/architecture/e2e-conventions.md` convention 12 → *The macOS arm*.
"""
from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

E2E = Path(__file__).resolve().parents[1]           # tests/e2e-unified
REPO = E2E.parents[1]
sys.path.insert(0, str(E2E))
# `tests/` too: the driver's teardown imports `common.cred_store`, which pytest
# gets from conftest's own path insert and a bare run of this file does not.
sys.path.insert(0, str(E2E.parent))

import pytest  # noqa: E402  # the real run needs it: imported up front so --preflight-only fails on a wrong interpreter

from drivers import macos  # noqa: E402

BINARY = REPO / "apps/fauna-apple/.build/debug/FaunaMacOS"  # SwiftPM's symlink, either build system
#: How long the Photos dialog may stay unanswered once it is on screen.
ANSWER_WAIT_S = 300


def _refuse(msg: str) -> int:
    print(f"mac-photos-e2e-grant: {msg}", file=sys.stderr)
    return 1


def _checkout_of(binary: Path) -> Path | None:
    """The checkout a `.../apps/fauna-apple/.build/debug/FaunaMacOS` belongs to (the
    unresolved path: SwiftPM's `debug` is a symlink), or None for any other shape."""
    parts = binary.parts
    if len(parts) > 5 and parts[-5:-3] == ("apps", "fauna-apple"):
        return Path(*parts[:-5])
    return None


def preflight(binary: Path = BINARY, *, check_identity: bool = True) -> str | None:
    """Everything that needs no human and raises no dialog. Returns the refusal, or None
    when ready. `check_identity=False` skips the keychain identity read, which can raise
    a keychain dialog: it belongs to the person's run, never to a session's."""
    if subprocess.run(["sysctl", "-n", "kern.hv_vmm_present"], capture_output=True,
                      text=True).stdout.strip() != "1":
        return ("this Mac is not a VM; the venue is approved only for the dev "
                "VM's own disposable photo library")
    if subprocess.run(["launchctl", "managername"], capture_output=True,
                      text=True).stdout.strip() != "Aqua":
        return ("not inside the logged-in GUI session; run this from a Terminal "
                "window on the Mac itself")
    if not binary.exists():
        return (f"no macOS debug build at {binary}. The fleet builds it, never you "
                "(a session runs `just mac-debug` in a build slot): "
                "stop, change nothing, and tell the fleet this line is what you saw")
    checkout = _checkout_of(binary)
    if checkout is not None:
        head = subprocess.run(
            ["git", "-C", str(checkout), "log", "-1", "--format=%ct", "--", "apps/fauna-apple"],
            capture_output=True, text=True).stdout.strip()
        if head.isdigit() and binary.stat().st_mtime < int(head):
            return (f"the macOS debug build at {binary} is older than its checkout's "
                    "last change to apps/fauna-apple. The fleet rebuilds it, never you: "
                    "stop, change nothing, and tell the fleet this line is what you saw")
    if check_identity:
        try:
            macos.apple_development_identity()
        except RuntimeError as exc:
            return str(exc)
    return None


#: How long the proving re-sign may take before it reads as the keychain asking.
RESIGN_PROOF_WAIT_S = 180


def prove_silent_resign(app: Path) -> str | None:
    """Re-sign a scratch copy of the staged bundle with `--force` and return the
    refusal when that signature does not finish on its own, or None when it does.

    The staged bundle is reused while its binary is unchanged, so a second grant run
    that raised no dialog proves only that nothing needed signing — never that
    'Always Allow' was recorded. Measured 2026-11-22: such a run printed "runs
    unattended", and the next session's rebuild sat 120 s on the keychain dialog.
    Every rebuild re-signs, so the only proof is a forced signature, made here while
    the person is still at the screen to answer it if it asks.
    """
    import shutil
    import tempfile

    with tempfile.TemporaryDirectory(prefix="fauna-e2e-photos-resign-row-386-") as tmp:
        copy = Path(tmp) / app.name
        shutil.copytree(app, copy, symlinks=True)
        try:
            signed = subprocess.run(
                ["codesign", "--force", "--timestamp=none", "--sign",
                 macos.apple_development_identity(), str(copy)],
                capture_output=True, text=True, timeout=RESIGN_PROOF_WAIT_S)
        except subprocess.TimeoutExpired:
            return ("Photos is granted, but re-signing still asks the keychain: the "
                    "'codesign wants to use key' dialog was answered with 'Allow', not "
                    "'Always Allow', so every rebuild would stop on it. Run this again "
                    "and click 'Always Allow' when it appears")
    if signed.returncode != 0:
        return (f"the proving re-sign failed (rc={signed.returncode}): "
                f"{signed.stderr.strip()[-400:]}")
    return None


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--binary", type=Path, default=BINARY,
                    help="the macOS debug build to stage (default: this checkout's)")
    ap.add_argument("--preflight-only", action="store_true",
                    help="check readiness and exit; raises no dialog (a session's mode)")
    args = ap.parse_args(argv)
    binary: Path = args.binary
    refusal = preflight(binary, check_identity=not args.preflight_only)
    if refusal:
        return _refuse(refusal)
    if args.preflight_only:
        print(f"mac-photos-e2e-grant: ready (preflight only; no dialog raised) - binary {binary}")
        return 0

    print("\n=== Ready. INPUT NEEDED NOW - up to two dialogs in the next ~30 seconds: ===")
    print("  1. Keychain (only after a rebuild): 'codesign wants to use key' - type the")
    print("     login password and click 'Always Allow'.")
    print("  2. Photos: '\"Fauna E2E Photos\" would like to access your photos' - 'Allow'.")
    print("  (A notifications prompt for the same app may also appear; either answer.)\n",
          flush=True)

    driver = macos.MacosInProcessDriver()
    try:
        driver.launch({"app_path": str(binary), "launch_mode": "photo-library",
                       "environment": {}})
        answer = driver.request_photos_access(timeout=ANSWER_WAIT_S)
    except pytest.skip.Exception as exc:  # the driver's unanswered-keychain skip
        return _refuse(f"{exc.msg} - the keychain dialog was not answered in time; "
                       "run this again and answer it")
    finally:
        driver.teardown()

    if answer in ("authorized", "limited"):
        print(f"Photos access for {macos.PHOTO_LIBRARY_BUNDLE_ID}: {answer}.")
        print("Proving a rebuild signs silently: if the keychain asks 'codesign wants to "
              "use key' now, type the login password and click 'Always Allow'.", flush=True)
        unsilent = prove_silent_resign(macos._PHOTO_LIBRARY_STAGE_DIR
                                       / macos._PHOTO_LIBRARY_APP_NAME)
        if unsilent:
            return _refuse(unsilent)
        print("Done - re-signing is silent and Photos is granted: "
              "`just e2e-macos-photo-library-test` now runs unattended.")
        return 0
    return _refuse(
        f"Photos access is {answer!r}. If an earlier prompt was refused, re-enable "
        "'Fauna E2E Photos' under System Settings > Privacy & Security > Photos, "
        "then run this again.")


if __name__ == "__main__":
    sys.exit(main())
