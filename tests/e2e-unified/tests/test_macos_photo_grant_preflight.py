"""tier_1: the photo-library grant helper's preflight-only mode raises no dialog and
refuses a missing or stale build with a fleet-addressed message.

Owner: ``helpers/photo_library_grant.py``; ``e2e-conventions.md`` convention 12 → *The
macOS arm*. Every subprocess is faked: no keychain, no Photos, no build is touched.
"""

import subprocess
import sys
from pathlib import Path

import pytest

pytestmark = [pytest.mark.tier_1]

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "helpers"))
import photo_library_grant as grant  # noqa: E402


def _fake(monkeypatch, *, vm="1", session="Aqua", commit_ts="0"):
    def run(argv, *a, **k):
        out = {"sysctl": vm, "launchctl": session, "git": commit_ts}[argv[0]]
        return subprocess.CompletedProcess(argv, 0, out + "\n", "")

    monkeypatch.setattr(grant.subprocess, "run", run)

    def no_identity():
        raise AssertionError("the keychain identity must not be read")

    monkeypatch.setattr(grant.macos, "apple_development_identity", no_identity)


def _build(tmp_path):
    b = tmp_path / "apps/fauna-apple/.build/debug/FaunaMacOS"
    b.parent.mkdir(parents=True)
    b.write_bytes(b"\0")
    return b


def test_preflight_only_is_ready_and_never_reads_the_keychain(tmp_path, monkeypatch, capsys):
    _fake(monkeypatch)
    b = _build(tmp_path)
    assert grant.main(["--preflight-only", "--binary", str(b)]) == 0
    assert "ready (preflight only; no dialog raised)" in capsys.readouterr().out


def test_a_missing_build_is_a_fleet_matter(tmp_path, monkeypatch, capsys):
    _fake(monkeypatch)
    missing = tmp_path / "apps/fauna-apple/.build/debug/FaunaMacOS"
    assert grant.main(["--preflight-only", "--binary", str(missing)]) == 1
    err = capsys.readouterr().err
    assert "The fleet builds it, never you" in err and "run `just mac-debug` first" not in err


def test_a_build_older_than_its_checkouts_apple_sources_is_refused(tmp_path, monkeypatch, capsys):
    _fake(monkeypatch, commit_ts="99999999999")
    b = _build(tmp_path)
    assert grant.main(["--preflight-only", "--binary", str(b)]) == 1
    assert "older than its checkout" in capsys.readouterr().err


def test_not_a_vm_and_not_aqua_are_refused(tmp_path, monkeypatch):
    b = _build(tmp_path)
    _fake(monkeypatch, vm="0")
    assert grant.main(["--preflight-only", "--binary", str(b)]) == 1
    _fake(monkeypatch, session="Background")
    assert grant.main(["--preflight-only", "--binary", str(b)]) == 1


def test_the_recipes_own_interpreter_line_runs_the_preflight_and_prints_ascii(tmp_path):
    """The recipe resolves its interpreter from the `pytest` shim's shebang; the helper
    died at `import pytest` on the bare uv interpreter once. Run that exact line."""
    import shutil

    if sys.platform != "darwin" or shutil.which("pytest") is None:
        pytest.skip("the recipe is macOS-only and resolves its interpreter from the pytest shim")
    helper = Path(grant.__file__)
    missing = tmp_path / "apps/fauna-apple/.build/debug/FaunaMacOS"
    line = ('"$(sed -n \'1s/^#!//p\' "$(command -v pytest)")" '
            f'{helper} --preflight-only --binary {missing}')
    r = subprocess.run(["bash", "-c", line], capture_output=True, text=True)
    out = r.stdout + r.stderr
    assert "ModuleNotFoundError" not in out and "Traceback" not in out, out
    assert r.returncode == 1 and out.isascii(), out


def _staged(tmp_path):
    app = tmp_path / "stage/Fauna E2E Photos.app"
    (app / "Contents/MacOS").mkdir(parents=True)
    (app / "Contents/MacOS/FaunaMacOS").write_bytes(b"\0")
    return app


def test_a_resign_that_waits_on_the_keychain_is_named_not_called_unattended(tmp_path, monkeypatch):
    """A reused staged bundle proves nothing about 'Always Allow'; the forced re-sign of
    a scratch copy does — and a timeout there names the answer that was given."""
    seen = []

    def run(argv, *a, **k):
        seen.append(argv)
        raise subprocess.TimeoutExpired(argv, k.get("timeout"))

    monkeypatch.setattr(grant.subprocess, "run", run)
    monkeypatch.setattr(grant.macos, "apple_development_identity", lambda: "HASH")
    app = _staged(tmp_path)
    why = grant.prove_silent_resign(app)
    assert why and "Always Allow" in why
    assert seen[0][:3] == ["codesign", "--force", "--timestamp=none"]
    assert seen[0][-1] != str(app), "the proof signs a scratch copy, never the staged bundle"


def test_a_silent_resign_is_the_proof(tmp_path, monkeypatch):
    monkeypatch.setattr(grant.subprocess, "run",
                        lambda argv, *a, **k: subprocess.CompletedProcess(argv, 0, "", ""))
    monkeypatch.setattr(grant.macos, "apple_development_identity", lambda: "HASH")
    assert grant.prove_silent_resign(_staged(tmp_path)) is None
