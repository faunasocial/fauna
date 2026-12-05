"""The pytest process's scheduling state, and the guard that keeps a test from changing it.

testing.md § The four-tier taxonomy, tier_1: a tier_1 test leaves its process's
scheduling state as it found it. Such a test runs in the pytest process itself,
so a process-wide priority call it makes lasts for every test after it, and
nothing fails: on 2026-11-20 one Windows test entered background mode in the gate's
pytest (memory priority 1, a hard 32 MB working-set cap), every later test ran
2.6–7.8 times slower and two runs were abandoned at the gate's ceiling, and only
a live read of the process named the test (merge-gate-check-win.md, the 28th
gate's win arm, class (9)).

**The state** (`read`): on Windows the priority class, the memory priority and
whether the working set has a hard maximum — background mode sets the last two,
and each can be set on its own; on POSIX the nice. Each is one syscall, so the
guard reads them around every phase of every test on every machine.

**The guard** (this module's phase wrappers, registered as a plugin by conftest's
`pytest_configure` under `PLUGIN_NAME`, the prior art `helpers/app_deaths.py`)
reads the state before and after each setup, call and teardown. A change fails
that phase, naming the test, the phase and the change, and on Windows `restore` puts
the process back before the next test, so the rest of the run is unharmed. On
POSIX a raised nice cannot be lowered without privilege: the guard tries, and
otherwise the failure is the signal.

**A priority class moved from outside is not the test's.** On Windows build-slot.py
moves a running grant's whole job between idle and normal class — the tier_1
lane's raise at the end of its deference budget, the hurry's raise and lowering
(`_wait_deferring`) — and the pytest process is in that job. So a class change
counts only when the phase itself called one of the process-setting functions
through ctypes, which an audit hook on `ctypes.call_function` sees by the
function's address; without such a call the move stands and is not undone. The
memory priority and the working-set cap have no outside mover in the fleet, so
any change to them counts. A class set by a C extension rather than through
ctypes reads as an outside move: not caught.
"""

from __future__ import annotations

import functools
import os
import sys
from typing import NamedTuple

import pytest

#: The name conftest registers this module under.
PLUGIN_NAME = "fauna-process-sched-guard"

_WIN = sys.platform == "win32"

PROCESS_MODE_BACKGROUND_END = 0x00200000
QUOTA_LIMITS_HARDWS_MAX_ENABLE = 0x4
QUOTA_LIMITS_HARDWS_MAX_DISABLE = 0x8
_PROCESS_MEMORY_PRIORITY = 0  # PROCESS_INFORMATION_CLASS.ProcessMemoryPriority


class SchedState(NamedTuple):
    """A process's scheduling state: the Windows fields on Windows, `nice` elsewhere;
    a field this platform does not have, or that could not be read, is None."""

    priority_class: int | None = None
    memory_priority: int | None = None
    hard_ws_max: bool | None = None
    nice: int | None = None


_LABELS = {
    "priority_class": ("priority class", lambda v: f"0x{v:x}"),
    "memory_priority": ("memory priority", str),
    "hard_ws_max": ("hard working-set maximum", lambda v: "on" if v else "off"),
    "nice": ("nice", str),
}


def describe(state: SchedState) -> str:
    """`state` in words, the fields this platform has."""
    return ", ".join(f"{_LABELS[f][0]} {_LABELS[f][1](v)}"
                     for f, v in state._asdict().items() if v is not None)


def describe_change(before: SchedState, after: SchedState) -> str:
    """The fields that differ, `<field> <before> → <after>` each; empty when
    none does. A field either side could not read is not compared."""
    parts = []
    for field, label in _LABELS.items():
        old, new = getattr(before, field), getattr(after, field)
        if old is not None and new is not None and old != new:
            parts.append(f"{label[0]} {label[1](old)} → {label[1](new)}")
    return ", ".join(parts)


@functools.cache
def _api():
    """kernel32, our own instance with the prototypes set, and the current
    process's pseudo handle."""
    import ctypes
    from ctypes import wintypes

    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.GetCurrentProcess.restype = wintypes.HANDLE
    k32.GetPriorityClass.argtypes = [wintypes.HANDLE]
    k32.GetPriorityClass.restype = wintypes.DWORD
    k32.SetPriorityClass.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    k32.SetPriorityClass.restype = wintypes.BOOL
    for name in ("GetProcessInformation", "SetProcessInformation"):
        fn = getattr(k32, name)
        fn.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
        fn.restype = wintypes.BOOL
    k32.GetProcessWorkingSetSizeEx.argtypes = [
        wintypes.HANDLE, ctypes.POINTER(ctypes.c_size_t), ctypes.POINTER(ctypes.c_size_t),
        ctypes.POINTER(wintypes.DWORD)]
    k32.GetProcessWorkingSetSizeEx.restype = wintypes.BOOL
    k32.SetProcessWorkingSetSizeEx.argtypes = [
        wintypes.HANDLE, ctypes.c_size_t, ctypes.c_size_t, wintypes.DWORD]
    k32.SetProcessWorkingSetSizeEx.restype = wintypes.BOOL
    return k32, k32.GetCurrentProcess()


def _working_set(k32, me) -> tuple[int, int, int] | None:
    import ctypes
    from ctypes import wintypes

    lo, hi, flags = ctypes.c_size_t(), ctypes.c_size_t(), wintypes.DWORD()
    if not k32.GetProcessWorkingSetSizeEx(me, ctypes.byref(lo), ctypes.byref(hi), ctypes.byref(flags)):
        return None
    return lo.value, hi.value, flags.value


def read() -> SchedState:
    """This process's scheduling state."""
    if not _WIN:
        return SchedState(nice=os.getpriority(os.PRIO_PROCESS, 0))
    import ctypes
    from ctypes import wintypes

    k32, me = _api()
    priority_class = k32.GetPriorityClass(me) or None
    memory = wintypes.ULONG()
    ok = k32.GetProcessInformation(me, _PROCESS_MEMORY_PRIORITY, ctypes.byref(memory), ctypes.sizeof(memory))
    ws = _working_set(k32, me)
    return SchedState(priority_class=priority_class,
                      memory_priority=memory.value if ok else None,
                      hard_ws_max=None if ws is None else bool(ws[2] & QUOTA_LIMITS_HARDWS_MAX_ENABLE))


def restore(target: SchedState) -> SchedState:
    """Put this process back at `target` as far as it can be -> the state it
    is in now. Windows: leave background mode, then the priority class, the hard
    working-set maximum and the memory priority each set back on its own (a
    cap or a memory priority set directly outlives the leaving). POSIX: the
    nice set back, which only a privileged process can lower."""
    if not _WIN:
        if target.nice is not None and read().nice != target.nice:
            try:
                os.setpriority(os.PRIO_PROCESS, 0, target.nice)
            except OSError:
                pass
        return read()
    import ctypes
    from ctypes import wintypes

    k32, me = _api()
    now = read()
    if now.memory_priority != target.memory_priority or now.hard_ws_max != target.hard_ws_max:
        k32.SetPriorityClass(me, PROCESS_MODE_BACKGROUND_END)  # refused outside background mode
        now = read()
    if target.priority_class is not None and now.priority_class != target.priority_class:
        k32.SetPriorityClass(me, target.priority_class)
        now = read()
    if target.hard_ws_max is not None and now.hard_ws_max != target.hard_ws_max:
        ws = _working_set(k32, me)
        if ws is not None:
            flag = QUOTA_LIMITS_HARDWS_MAX_ENABLE if target.hard_ws_max else QUOTA_LIMITS_HARDWS_MAX_DISABLE
            k32.SetProcessWorkingSetSizeEx(me, ws[0], ws[1], flag)
        now = read()
    if target.memory_priority is not None and now.memory_priority != target.memory_priority:
        value = wintypes.ULONG(target.memory_priority)
        k32.SetProcessInformation(me, _PROCESS_MEMORY_PRIORITY, ctypes.byref(value), ctypes.sizeof(value))
        now = read()
    return now


# ── The guard ────────────────────────────────────────────────────────────────

#: A process-setting function was called through ctypes since the phase began.
_touched = False
_armed = False

#: The process-setting functions a phase may call (Windows), by address.
_SETTERS = {
    "kernel32": ("SetPriorityClass", "SetProcessInformation", "SetProcessWorkingSetSize",
                 "SetProcessWorkingSetSizeEx"),
    "kernelbase": ("SetPriorityClass", "SetProcessInformation", "SetProcessWorkingSetSizeEx"),
    "ntdll": ("NtSetInformationProcess", "ZwSetInformationProcess"),
}


def _setter_addresses() -> frozenset[int]:
    import ctypes

    found = set()
    for dll, names in _SETTERS.items():
        try:
            lib = ctypes.WinDLL(dll)
        except OSError:
            continue
        for name in names:
            try:
                found.add(ctypes.cast(lib[name], ctypes.c_void_p).value)
            except (AttributeError, OSError):
                continue
    return frozenset(found)


def _arm() -> None:
    """Windows, once per process: the audit hook that sees a phase call a
    process-setting function (an audit hook cannot be removed, so it is
    added once, and it never raises)."""
    global _armed
    if _armed:
        return
    _armed = True
    if not _WIN:
        return
    watched = _setter_addresses()

    def _on_audit(event, args):
        global _touched
        if event == "ctypes.call_function":
            try:
                if args[0] in watched:
                    _touched = True
            except Exception:  # noqa: BLE001 — an audit hook that raises aborts the call
                pass

    sys.addaudithook(_on_audit)


class ProcessSchedStateChanged(AssertionError):
    """A test changed its own pytest process's scheduling state.

    An `AssertionError`, because it is the test's failure: what it did lasts
    for every test after it."""


def _read_or_none() -> SchedState | None:
    try:
        return read()
    except Exception:  # noqa: BLE001 — a state that cannot be read is not compared
        return None


def _check(item, phase: str, before: SchedState | None, cause: BaseException | None = None) -> None:
    __tracebackhide__ = True
    after = _read_or_none() if before is not None else None
    if after is None:
        return
    target = before
    if not _touched and after.priority_class != before.priority_class:
        target = before._replace(priority_class=after.priority_class)  # moved from outside: it stands
    change = describe_change(target, after)
    if not change:
        return
    now = restore(target)
    if now == target:
        outcome = "The guard restored the process, so the tests after it are unharmed."
    elif not _WIN:
        outcome = (f"A raised nice cannot be lowered without privilege: the rest of this run "
                   f"stays at {describe(now)}.")
    else:
        outcome = f"The guard could not undo all of it: {describe_change(target, now)} remains."
    message = (
        f"{item.nodeid} changed this pytest process's scheduling state in its {phase}: {change}. "
        f"A tier_1 test runs in the pytest process itself, so every test after it inherits that "
        f"state (testing.md § The four-tier taxonomy, tier_1): make such a call in a child "
        f"process, or replace it in the test. {outcome}"
    )
    if cause is not None:
        raise ProcessSchedStateChanged(message) from cause
    raise ProcessSchedStateChanged(message)


def _phase(item, phase: str):
    """The body of each phase wrapper: read, run the phase, compare. A phase
    that already failed keeps its failure as the change's cause; a session
    exit or an interrupt is never replaced."""
    global _touched
    __tracebackhide__ = True
    _arm()
    before = _read_or_none()
    _touched = False
    try:
        result = yield
    except (KeyboardInterrupt, SystemExit, pytest.exit.Exception):
        raise
    except BaseException as exc:
        _check(item, phase, before, exc)
        raise
    _check(item, phase, before)
    return result


@pytest.hookimpl(wrapper=True, tryfirst=True)
def pytest_runtest_setup(item):
    return (yield from _phase(item, "setup"))


@pytest.hookimpl(wrapper=True, tryfirst=True)
def pytest_runtest_call(item):
    return (yield from _phase(item, "call"))


@pytest.hookimpl(wrapper=True, tryfirst=True)
def pytest_runtest_teardown(item, nextitem):
    return (yield from _phase(item, "teardown"))
