"""The Microsoft Store install witness (scripts/msstore-install-witness.py) over recorded answers.

Owner: docs/goal/architecture/installers/store-review.md § The store legs, *The install
reading*. Pins the three verdicts and nothing between them: SERVING only for the exact
build on this arch, Store-signed; NOT-LISTED for a listing that serves nothing, another
build, another arch or a package the Store did not sign; INFRA whenever the positive control
did not install — and the package catalogue's answer read narrowly (bounded, JSON, the
identity's packages only).
"""

import importlib.util
import json
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location("msstore_install_witness",
                                               ROOT / "scripts" / "msstore-install-witness.py")
w = importlib.util.module_from_spec(_spec)
sys.modules["msstore_install_witness"] = w
_spec.loader.exec_module(w)

BUILD = "0.1.7.0"
HASH = "hra91aebets7r"


def _row(build=BUILD, arch="x64", kind="Store", status="Ok", name=w.IDENTITY_NAME, hash_=HASH) -> dict:
    """One package as `Get-AppxPackage … | ConvertTo-Json` spells it (the enums stringified)."""
    return {"Name": name, "PackageFullName": f"{name}_{build}_{arch}__{hash_}",
            "SignatureKind": kind, "Status": status}


def _raw(*rows: dict) -> bytes:
    if not rows:
        return b""
    return json.dumps(rows[0] if len(rows) == 1 else list(rows)).encode()


def _pkg(build=BUILD, arch="x64", kind="Store", status="Ok") -> w.Package:
    return w.Package(build, arch, kind, status)


CONTROL_OK = w.Install(0, (w.Package("11.2405.2.0", "x64", "Store", "Ok"),))


def _say(target: w.Install, control: w.Install | None = CONTROL_OK, arch="x64") -> str:
    return w.verdict(control, target, BUILD, arch)[0]


def test_serving_only_for_the_exact_build_on_this_arch_signed_by_the_store() -> None:
    assert _say(w.Install(0, (_pkg(),))) == "SERVING"
    assert _say(w.Install(0, (_pkg(arch="arm64"),)), arch="arm64") == "SERVING"
    # Already installed from an earlier attempt: winget's rc is not the reading, the package is.
    assert _say(w.Install(0x8A15002B, (_pkg(),))) == "SERVING"


def test_not_listed_is_the_listing_serving_nothing_or_something_else() -> None:
    assert _say(w.Install(w.WINGET_NOT_FOUND, ())) == "NOT-LISTED", "the private audience today"
    assert _say(w.Install(0, (_pkg(build="0.1.6.0"),))) == "NOT-LISTED", "another build"
    assert _say(w.Install(0, (_pkg(arch="arm64"),)), arch="x64") == "NOT-LISTED", "another arch"
    assert _say(w.Install(0, (_pkg(kind="Developer"),))) == "NOT-LISTED", "not a Store delivery"
    assert _say(w.Install(0, (_pkg(status="Tampered"),))) == "NOT-LISTED", "a package not Ok"
    assert _say(w.Install(0x80070005, ())) == "NOT-LISTED", "a failed install, nothing installed"


def test_infra_whenever_the_control_did_not_install_whatever_the_target_says() -> None:
    serving = w.Install(0, (_pkg(),))
    assert _say(serving, control=w.Install(w.WINGET_NOT_FOUND, ())) == "INFRA"
    assert _say(serving, control=w.Install(0, ())) == "INFRA", "winget said yes, nothing installed"
    assert _say(serving, control=w.Install(0, (w.Package("11.2405.0.9", "x64", "Developer", "Ok"),))) == "INFRA"
    assert _say(serving, control=w.Install(0x80070005, CONTROL_OK.packages)) == "INFRA"
    assert w.verdict(None, None, BUILD, "x64")[0] == "INFRA", "no winget on the runner"
    assert set(w.EXIT) == {"SERVING", "NOT-LISTED", "INFRA"} and w.EXIT["SERVING"] == 0


def test_the_catalogue_answer_is_read_for_the_identity_alone() -> None:
    got = w.packages(_raw(_row(), _row(arch="arm64", kind="Developer"),
                          _row(name="Other.App"), _row(hash_="8wekyb3d8bbwe")), w.IDENTITY_NAME)
    assert got == (_pkg(), _pkg(arch="arm64", kind="Developer"), _pkg()), (
        "the identity's packages only, whatever their publisher hash")
    assert w.packages(_raw(_row()), w.IDENTITY_NAME) == (_pkg(),), "one package is an object"
    assert w.packages(b"", w.IDENTITY_NAME) == (), "nothing installed is empty output"
    assert w.packages(_raw({**_row(), "PackageFullName": "garbage"}), w.IDENTITY_NAME) == ()
    calc = {"Name": w.CONTROL_NAME, "SignatureKind": "Store", "Status": "Ok",
            "PackageFullName": f"{w.CONTROL_NAME}_11.2405.2.0_arm64__8wekyb3d8bbwe"}
    assert w.packages(_raw(calc), w.CONTROL_NAME) == (w.Package("11.2405.2.0", "arm64", "Store", "Ok"),)


@pytest.mark.parametrize("raw", [b"<html>", b"[1, 2]", b'"text"',
                                 pytest.param(b" " * (w.MAX_BYTES + 1), id="oversize")])
def test_a_catalogue_answer_off_its_shape_is_refused(raw) -> None:
    with pytest.raises(w.WitnessError):
        w.packages(raw, w.IDENTITY_NAME)


@pytest.mark.parametrize("argv", [
    ["--build", "0.1.7", "--arch", "x64"],
    ["--build", BUILD, "--arch", "x64", "--store-id", "9plwnb0dj0v7; rm"],
    ["--build", BUILD, "--arch", "x64", "--identity-name", "a b"],
])
def test_inputs_off_their_shape_are_refused_before_anything_runs(argv, monkeypatch, capsys) -> None:
    monkeypatch.setattr(w, "install", lambda *a, **k: pytest.fail("installed on a refused input"))
    assert w.main(argv) == 3
    assert "refused" in capsys.readouterr().out


def test_main_prints_one_verdict_line_and_exits_with_its_code(monkeypatch, capsys) -> None:
    monkeypatch.setattr(w.shutil, "which", lambda tool: f"C:/tools/{tool}.exe")
    answers = {w.CONTROL_ID: CONTROL_OK, w.APP_ID: w.Install(w.WINGET_NOT_FOUND, ())}
    monkeypatch.setattr(w, "install", lambda store_id, *a: answers[store_id])
    assert w.main(["--build", BUILD, "--arch", "arm64"]) == 1
    lines = [ln for ln in capsys.readouterr().out.splitlines() if ln.startswith("STORE-INSTALL ")]
    assert lines == [f"STORE-INSTALL arm64 {w.APP_ID} {BUILD}: NOT-LISTED — "
                     "the Store lists no such product for an anonymous machine"]
    monkeypatch.setattr(w.shutil, "which", lambda tool: None)
    assert w.main(["--build", BUILD, "--arch", "x64"]) == 2
