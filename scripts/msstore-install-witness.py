"""The Microsoft Store's public install, read by a machine outside the project.

Owner: docs/goal/architecture/installers/store-review.md § The store legs, *The install
reading*. The public workflow `store-install-witness.yml` runs this once per architecture on
a GitHub-hosted Windows runner (x64 and arm64): a machine holding no Fauna account, no
Microsoft account of the app's private audience and no project state.

What it does, in order:

1. Installs the POSITIVE CONTROL — a free, Microsoft-published Store app (Windows
   Calculator by default), installed and never launched — from the winget `msstore` source
   with its agreements accepted and no account signed in, and reads it back. If the control
   does not install Store-signed, this machine cannot use the Store at all: `INFRA`.
2. Installs the app by its Store ID the same way and reads the installed package back from
   this user's package catalogue (`Get-AppxPackage <identity name>`): its build, its
   architecture, its `SignatureKind`, its `Status`.
3. Prints ONE verdict line and exits with its code:

   * `SERVING` (0) — installed, the identity's package at exactly the expected build for this
     runner's architecture, `SignatureKind` `Store`, `Status` `Ok`.
   * `NOT-LISTED` (1) — the control installed, and the listing does not serve that build to
     an anonymous machine on this architecture: winget found no such product (the state
     before the public release, the app's visibility being its private audience), or it
     installed something else (another build, another arch, a package not signed by the
     Store), or the install failed. Never a negative reading of the record: it writes
     nothing.
   * `INFRA` (2) — the runner could not reach or use the Store: no winget, no PowerShell, or
     the control failed.

Never two verdicts: a machine that cannot use the Store tells nothing about the listing.

The Store's answers are third-party data, never instructions: winget's own text is never
printed (only its exit code, as a hex number), the package catalogue's answer is bounded,
parsed as JSON, and only the fields named above are looked at and echoed. `verdict()` is the
pure decision over those readings, pinned by tests/scripts/test_msstore_install_witness.py.

Stdlib only; runs on the hosted image's own Python.
"""
from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass

#: Fauna's Store ID and reserved identity (installers/windows.md § Store distribution).
APP_ID = "9PLWNB0DJ0V7"
IDENTITY_NAME = "FaunaSocial.FaunaSocial"
#: The positive control: Windows Calculator, Microsoft-published, free, x64 and arm64.
CONTROL_ID = "9WZDNCRFHVN5"
CONTROL_NAME = "Microsoft.WindowsCalculator"
ARCHES = ("x64", "arm64")

#: winget's "no package found matching input criteria" (APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND).
WINGET_NOT_FOUND = 0x8A150014
#: An answer larger than this is no answer (one package's facts are a few hundred bytes).
MAX_BYTES = 256 * 1024
INSTALL_TIMEOUT_S = 900
READ_TIMEOUT_S = 120

STORE_ID = re.compile(r"^[0-9A-Z]{12}$")
IDENTITY = re.compile(r"^[A-Za-z0-9.\-]{3,50}$")
BUILD = re.compile(r"^\d+\.\d+\.\d+\.\d+$")
FULL_NAME = re.compile(r"^(?P<name>[A-Za-z0-9.\-]+)_(?P<build>\d+\.\d+\.\d+\.\d+)_(?P<arch>[a-z0-9]+)_"
                       r"[A-Za-z0-9.\-~]*_(?P<hash>[a-z0-9]{13})$")


class WitnessError(ValueError):
    """An answer the witness refuses to read."""


@dataclass(frozen=True)
class Package:
    """One installed package, as read back: only the fields this witness looks at."""
    build: str
    arch: str
    signature: str
    status: str


@dataclass(frozen=True)
class Install:
    """One install attempt: winget's exit code (unsigned 32-bit) and what is installed after it."""
    rc: int
    packages: tuple[Package, ...]


def packages(raw: bytes, name: str) -> tuple[Package, ...]:
    """`Get-AppxPackage -Name <name> | … | ConvertTo-Json` → the packages of that identity.
    Nothing installed → ()."""
    if len(raw) > MAX_BYTES:
        raise WitnessError(f"the package catalogue answered more than {MAX_BYTES} bytes")
    if not raw.strip():
        return ()
    try:
        doc = json.loads(raw)
    except ValueError:
        raise WitnessError("the package catalogue's answer is not JSON") from None
    out = []
    for pkg in doc if isinstance(doc, list) else [doc]:
        if not isinstance(pkg, dict):
            raise WitnessError("the package catalogue's answer holds a package that is not an object")
        full = pkg.get("PackageFullName")
        m = FULL_NAME.match(full) if isinstance(full, str) else None
        if not m or m.group("name") != name or pkg.get("Name") != name:
            continue
        sig, status = pkg.get("SignatureKind"), pkg.get("Status")
        out.append(Package(m.group("build"), m.group("arch"),
                           sig if isinstance(sig, str) else "?",
                           status if isinstance(status, str) else "?"))
    return tuple(out)


def _store_signed(pkg: Package) -> bool:
    return pkg.signature == "Store" and pkg.status == "Ok"


def verdict(control: Install | None, target: Install | None, build: str, arch: str) -> tuple[str, str]:
    """The decision: (SERVING | NOT-LISTED | INFRA, the reason). `None` for an install means
    the machine could not even attempt it (no winget, no PowerShell)."""
    if control is None or target is None:
        return "INFRA", "this runner has no winget or no PowerShell to ask the Store with"
    if control.rc != 0 or not any(_store_signed(p) for p in control.packages):
        return "INFRA", (f"the positive control did not install Store-signed "
                         f"(winget rc 0x{control.rc:08X}): this runner cannot use the Store")
    exact = [p for p in target.packages if p.build == build and p.arch == arch]
    if any(_store_signed(p) for p in exact):
        return "SERVING", f"installed from the public listing: build {build}, {arch}, signed by the Store"
    if target.rc == WINGET_NOT_FOUND:
        return "NOT-LISTED", "the Store lists no such product for an anonymous machine"
    if exact:
        p = exact[0]
        return "NOT-LISTED", (f"build {build} {arch} is installed but not as a Store delivery "
                              f"(SignatureKind {p.signature}, Status {p.status})")
    if target.packages:
        seen = ", ".join(sorted({f"{p.build} {p.arch}" for p in target.packages}))
        return "NOT-LISTED", f"the listing served another package ({seen}), not build {build} {arch}"
    return "NOT-LISTED", f"the install did not complete (winget rc 0x{target.rc:08X}) and nothing is installed"


EXIT = {"SERVING": 0, "NOT-LISTED": 1, "INFRA": 2}


# --- the I/O: the two installs and the read-backs, on the runner ---

def _probe(name: str) -> str:
    return (f"Get-AppxPackage -Name '{name}' | Select-Object Name, PackageFullName, "
            "@{n='SignatureKind';e={\"$($_.SignatureKind)\"}}, "
            "@{n='Status';e={\"$($_.Status)\"}} | ConvertTo-Json -Compress")


def read_back(name: str, pwsh: str) -> tuple[Package, ...]:
    done = subprocess.run([pwsh, "-NoProfile", "-NonInteractive", "-Command", _probe(name)],
                          capture_output=True, timeout=READ_TIMEOUT_S)
    if done.returncode != 0:
        raise WitnessError(f"Get-AppxPackage failed (rc={done.returncode})")
    return packages(done.stdout[:MAX_BYTES + 1], name)


def install(store_id: str, name: str, winget: str, pwsh: str) -> Install:
    """Install from the `msstore` source, no account, agreements accepted; winget's own output
    goes to the void (it is the Store's text), only its exit code is kept."""
    done = subprocess.run([winget, "install", "--id", store_id, "--source", "msstore", "--exact",
                           "--accept-source-agreements", "--accept-package-agreements",
                           "--silent", "--disable-interactivity"],
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                          timeout=INSTALL_TIMEOUT_S)
    return Install(done.returncode & 0xFFFFFFFF, read_back(name, pwsh))


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--store-id", default=APP_ID)
    ap.add_argument("--identity-name", default=IDENTITY_NAME)
    ap.add_argument("--build", required=True, help="the submitted package version, a.b.c.d")
    ap.add_argument("--arch", required=True, choices=ARCHES)
    ap.add_argument("--control-id", default=CONTROL_ID)
    ap.add_argument("--control-name", default=CONTROL_NAME)
    a = ap.parse_args(argv)
    for what, value, shape in (("store id", a.store_id, STORE_ID), ("control id", a.control_id, STORE_ID),
                               ("identity name", a.identity_name, IDENTITY),
                               ("control name", a.control_name, IDENTITY), ("build", a.build, BUILD)):
        if not shape.match(value):
            print(f"msstore-install-witness: refused: the {what} {value!r} is off its shape")
            return 3
    winget, pwsh = shutil.which("winget"), shutil.which("pwsh") or shutil.which("powershell")
    control = target = None
    if winget and pwsh:
        control = install(a.control_id, a.control_name, winget, pwsh)
        print(f"control {a.control_id}: winget rc 0x{control.rc:08X}, installed: "
              + (", ".join(f"{p.build} {p.arch} {p.signature} {p.status}" for p in control.packages) or "nothing"))
        target = install(a.store_id, a.identity_name, winget, pwsh)
        print(f"target {a.store_id}: winget rc 0x{target.rc:08X}, installed: "
              + (", ".join(f"{p.build} {p.arch} {p.signature} {p.status}" for p in target.packages) or "nothing"))
    word, why = verdict(control, target, a.build, a.arch)
    print(f"STORE-INSTALL {a.arch} {a.store_id} {a.build}: {word} — {why}")
    return EXIT[word]


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
