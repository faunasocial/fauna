"""A test that changes its own pytest process's scheduling state fails at that test.

testing.md § The four-tier taxonomy, tier_1: a tier_1 test runs in the pytest
process itself, so whatever it does to that process's priority lasts for every
test after it. On 2026-11-20 one Windows test put the gate's pytest into background
mode (memory priority 1, a hard 32 MB working-set cap) and every later test ran
2.6–7.8 times slower, with nothing naming the test that did it
(merge-gate-check-win.md, the 28th gate's win arm, class (9)). The guard
(`helpers/process_sched_state.py`, armed by conftest) fails the phase that made
the change, names it, and on Windows puts the process back.

Each case runs in a scratch pytest of its own, so a change the guard misses
cripples that child and never this run.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import textwrap
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest

from helpers import process_sched_state as pss

pytestmark = pytest.mark.tier_1

_WIN = sys.platform == "win32"
_E2E = Path(__file__).resolve().parents[1]

_CONFTEST = f"""
import sys

sys.path.insert(0, {str(_E2E)!r})
pytest_plugins = ["helpers.process_sched_state"]
"""

_RECORD = """
import json
import os

from helpers import process_sched_state as pss


def _record(name):
    with open(os.environ["SCHED_GUARD_READS"], "a", encoding="utf-8") as fh:
        fh.write(json.dumps([name, list(pss.read())]) + "\\n")


def test_0_start():
    _record("start")
"""

_WIN_CASES = _RECORD + """
import ctypes
import subprocess
import sys
from ctypes import wintypes

k32 = ctypes.WinDLL("kernel32", use_last_error=True)
k32.GetCurrentProcess.restype = wintypes.HANDLE
k32.SetPriorityClass.argtypes = [wintypes.HANDLE, wintypes.DWORD]
k32.SetPriorityClass.restype = wintypes.BOOL
k32.GetProcessWorkingSetSizeEx.argtypes = [
    wintypes.HANDLE, ctypes.POINTER(ctypes.c_size_t), ctypes.POINTER(ctypes.c_size_t),
    ctypes.POINTER(wintypes.DWORD)]
k32.SetProcessWorkingSetSizeEx.argtypes = [
    wintypes.HANDLE, ctypes.c_size_t, ctypes.c_size_t, wintypes.DWORD]
k32.SetProcessWorkingSetSizeEx.restype = wintypes.BOOL
k32.SetProcessInformation.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
k32.SetProcessInformation.restype = wintypes.BOOL
ME = k32.GetCurrentProcess()

MOVER = '''
import ctypes, sys
from ctypes import wintypes
k32 = ctypes.WinDLL("kernel32", use_last_error=True)
k32.OpenProcess.restype = wintypes.HANDLE
k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
k32.SetPriorityClass.argtypes = [wintypes.HANDLE, wintypes.DWORD]
k32.CloseHandle.argtypes = [wintypes.HANDLE]
h = k32.OpenProcess(0x0200 | 0x1000, False, int(sys.argv[1]))
assert h and k32.SetPriorityClass(h, 0x40), ctypes.get_last_error()
k32.CloseHandle(h)
'''


def test_1_background_mode():
    assert k32.SetPriorityClass(ME, 0x00100000)  # PROCESS_MODE_BACKGROUND_BEGIN


def test_2_after_background_mode():
    _record("after background mode")


def test_3_hard_cap():
    lo, hi, flags = ctypes.c_size_t(), ctypes.c_size_t(), wintypes.DWORD()
    assert k32.GetProcessWorkingSetSizeEx(ME, ctypes.byref(lo), ctypes.byref(hi), ctypes.byref(flags))
    assert k32.SetProcessWorkingSetSizeEx(ME, lo.value, hi.value, 0x4)  # QUOTA_LIMITS_HARDWS_MAX_ENABLE


def test_4_after_hard_cap():
    _record("after hard cap")


def test_5_below_normal():
    assert k32.SetPriorityClass(ME, 0x4000)  # BELOW_NORMAL_PRIORITY_CLASS


def test_6_after_below_normal():
    _record("after below normal")


def test_7_memory_priority():
    low = wintypes.ULONG(2)  # MEMORY_PRIORITY_LOW
    assert k32.SetProcessInformation(ME, 0, ctypes.byref(low), ctypes.sizeof(low))  # ProcessMemoryPriority


def test_8_after_memory_priority():
    _record("after memory priority")


def test_9_moved_from_outside():
    # build-slot.py's grant mover: another process sets this one's class,
    # mid-test (the tier_1 lane's raise, the hurry's raise and lowering).
    subprocess.run([sys.executable, "-c", MOVER, str(os.getpid())], check=True, timeout=60)


def test_z_after_outside_move():
    _record("after outside move")
"""

_POSIX_CASES = _RECORD + """

def test_1_renice():
    os.nice(1)


def test_2_after_renice():
    _record("after renice")
"""


def _run_scratch(tmp_path: Path, cases: str) -> tuple[dict[str, str | None], dict[str, list]]:
    """Run `cases` in a scratch pytest with the guard armed -> (each test's
    failure message, None when it passed; each `_record` read by its name)."""
    project = tmp_path / "project"
    project.mkdir()
    (project / "pytest.ini").write_text("[pytest]\n", encoding="utf-8")
    (project / "conftest.py").write_text(_CONFTEST, encoding="utf-8")
    (project / "test_sched_cases.py").write_text(textwrap.dedent(cases), encoding="utf-8")
    reads = tmp_path / "reads.jsonl"
    report = tmp_path / "report.xml"
    env = dict(os.environ, SCHED_GUARD_READS=str(reads))
    proc = subprocess.run(
        [sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", "-p", "no:randomly",
         f"--junitxml={report}", str(project)],
        cwd=project, env=env, capture_output=True, text=True, timeout=300,
    )
    assert report.is_file(), proc.stdout + proc.stderr
    outcomes: dict[str, str | None] = {}
    for case in ET.parse(report).getroot().iter("testcase"):
        bad = case.find("failure")
        if bad is None:
            bad = case.find("error")
        outcomes[case.get("name")] = None if bad is None else (bad.get("message") or "") + (bad.text or "")
    recorded = {}
    for line in reads.read_text(encoding="utf-8").splitlines():
        name, state = json.loads(line)
        recorded[name] = state
    return outcomes, recorded


@pytest.mark.skipif(not _WIN, reason="background mode, the priority class and the working-set cap are Windows'")
def test_a_win_test_that_changes_its_process_fails_and_the_next_finds_it_restored(tmp_path):
    outcomes, reads = _run_scratch(tmp_path, _WIN_CASES)
    start = reads["start"]
    for changer, words, reader, after in [
        ("test_1_background_mode", "memory priority", "test_2_after_background_mode",
         "after background mode"),
        ("test_3_hard_cap", "hard working-set maximum off → on", "test_4_after_hard_cap",
         "after hard cap"),
        ("test_5_below_normal", "priority class 0x", "test_6_after_below_normal",
         "after below normal"),
        ("test_7_memory_priority", "memory priority", "test_8_after_memory_priority",
         "after memory priority"),
    ]:
        message = outcomes[changer]
        assert message is not None, f"{changer} changed its process and passed"
        assert "scheduling state" in message and words in message, message
        assert "restored" in message, message
        assert outcomes[reader] is None, outcomes[reader]
        assert reads[after] == start, f"{after}: {reads[after]}, was {start} — not restored"
    # A class moved by ANOTHER process is the fleet's grant mover, not the test:
    # nothing fails, and the move stands.
    assert outcomes["test_9_moved_from_outside"] is None, outcomes["test_9_moved_from_outside"]
    moved = reads["after outside move"]
    assert moved[0] == 0x40 and moved[1:3] == start[1:3], (moved, start)


@pytest.mark.skipif(_WIN or os.getpriority(os.PRIO_PROCESS, 0) >= 19,
                    reason="the nice is POSIX's, and a process already at 19 cannot be reniced")
def test_a_posix_test_that_renices_its_process_fails_naming_the_nice(tmp_path):
    outcomes, reads = _run_scratch(tmp_path, _POSIX_CASES)
    message = outcomes["test_1_renice"]
    assert message is not None, "test_1_renice reniced its process and passed"
    assert "scheduling state" in message and "nice" in message, message
    start, after = reads["start"], reads["after renice"]
    if after == start:  # a privileged run can lower it again
        assert "restored" in message, message
    else:
        assert after[3] == start[3] + 1, (after, start)
        assert "cannot be lowered" in message, message
    assert outcomes["test_2_after_renice"] is None


def test_the_change_is_named_field_by_field():
    before = pss.SchedState(priority_class=0x20, memory_priority=5, hard_ws_max=False)
    after = pss.SchedState(priority_class=0x20, memory_priority=1, hard_ws_max=True)
    assert pss.describe_change(before, after) == (
        "memory priority 5 → 1, hard working-set maximum off → on")
    assert pss.describe_change(pss.SchedState(nice=0), pss.SchedState(nice=10)) == "nice 0 → 10"
    assert pss.describe_change(before, before) == ""


def test_the_e2e_conftest_arms_the_guard(request):
    assert request.config.pluginmanager.has_plugin(pss.PLUGIN_NAME)
