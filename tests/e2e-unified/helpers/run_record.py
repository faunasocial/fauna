"""The run record: a pytest run cut into legs that resume (merge-gate-check-win.md
§ Merge-gate check (win), gate 10, *The whole run in legs*, points (1), (4), (5)).

`pytest --run-record <file>` appends one JSON line per event, flushed as it is
written, so a leg that dies mid-test leaves everything it finished on disk:

- ``header``   — the tip, the selected count and a digest of the sorted selected
  node ids; written when a record starts whole;
- ``leg-start`` / ``leg-end`` — each leg, the end with the reason it ended;
- ``start``    — a test about to run; ``not-run`` cancels one the run ceiling
  stopped before any phase of it ran;
- ``outcome``  — a test's outcome, its wall, whether it is final, and the gap
  inside it if the machine did not run for a while;
- ``gap``      — the ticker saw more than :data:`GAP_SECS` between two ticks;
- ``prep``     — the prep step's wall, appended by ``tier1-run.py prep``.

``--resume`` deselects every node id holding a final outcome, but only when the
header's tip and digest match the run's own; a record of another tip or
selection is renamed aside and the run starts whole.

One reader for the record, for the harness and the fleet's run reader (``tier1-run.py``) alike:
:func:`read_events` and :class:`RecordState`. The module imports no pytest at
the top level, so the script can load it with a bare interpreter.
"""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
import threading
import time
from pathlib import Path

try:  # the harness side; the script side loads this module without pytest
    import pytest

    _hookimpl = pytest.hookimpl
except ImportError:  # pragma: no cover - exercised by the run reader
    pytest = None

    def _hookimpl(**_kw):
        return lambda f: f


#: The ticker's period and the gap it reports (point (5)).
TICK_SECS = 30.0
GAP_SECS = 120.0

#: Outcomes that make a whole record red.
FAILURES = frozenset({"failed", "error"})

#: The plugin's registered name.
PLUGIN_NAME = "fauna_run_record"

TWICE_ENDED = "ended its leg twice"


def selection_digest(nodeids) -> str:
    """sha256 over the sorted node ids, one per line."""
    h = hashlib.sha256()
    for nodeid in sorted(nodeids):
        h.update(nodeid.encode("utf-8"))
        h.update(b"\n")
    return h.hexdigest()


def read_events(path) -> list[dict]:
    """Every whole JSON line of the record; a torn last line (a leg killed while
    writing) and anything not an object are skipped."""
    try:
        text = Path(path).read_text(encoding="utf-8", errors="replace")
    except FileNotFoundError:
        return []
    events = []
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if isinstance(ev, dict) and isinstance(ev.get("event"), str):
            events.append(ev)
    return events


class RecordState:
    """What a record says, read from its LAST header on (the lines before a header
    — a prep written before the first leg — are kept as ``preamble``)."""

    def __init__(self, events: list[dict]):
        last_header = None
        for i, ev in enumerate(events):
            if ev["event"] == "header":
                last_header = i
        if last_header is None:
            self.header = None
            self.preamble = list(events)
            self.events = []
        else:
            self.header = events[last_header]
            self.preamble = events[:last_header]
            self.events = events[last_header + 1:]
        self.final: dict[str, dict] = {}  # nodeid -> its final outcome event
        self.interrupted: dict[str, dict] = {}  # nodeid -> its non-final outcome
        self.dangling: dict[str, int] = {}  # nodeid -> starts that saw no outcome
        self.legs = 0
        pending: set[str] = set()
        for ev in self.events:
            kind = ev["event"]
            nodeid = ev.get("nodeid")
            if kind == "leg-start":
                self.legs += 1
            elif kind == "start":
                if nodeid in pending:
                    self.dangling[nodeid] = self.dangling.get(nodeid, 0) + 1
                pending.add(nodeid)
            elif kind == "not-run":
                pending.discard(nodeid)
            elif kind == "outcome":
                pending.discard(nodeid)
                if ev.get("final", True):
                    self.final[nodeid] = ev
                else:
                    self.interrupted[nodeid] = ev
        # A start left open when the record ends: its leg is over (a reader runs
        # between legs, never inside one).
        for nodeid in pending:
            self.dangling[nodeid] = self.dangling.get(nodeid, 0) + 1

    def matches(self, tip: str, digest: str) -> bool:
        return (
            self.header is not None
            and self.header.get("tip") == tip
            and self.header.get("digest") == digest
        )

    @property
    def count(self) -> int:
        return int(self.header.get("count", 0)) if self.header else 0

    def is_whole(self) -> bool:
        if self.header is None or len(self.final) != self.count:
            return False
        return selection_digest(self.final) == self.header.get("digest")

    def failures(self) -> list[str]:
        return sorted(n for n, ev in self.final.items() if ev.get("outcome") in FAILURES)

    def verdict(self, tip: str) -> tuple[str, int]:
        """The one line and exit code of ``tier1-run.py verdict`` (the doc's
        *How a whole-run verdict is read from legs*)."""
        if self.header is None or self.header.get("tip") != tip:
            have = self.header.get("tip") if self.header else None
            why = f"the record is of {have}" if have else "no header in the record"
            return f"NO RECORD of {tip} ({why})", 4
        n, k = self.count, len(self.final)
        fails = self.failures()
        named = ""
        if fails:
            shown = ", ".join(fails[:5]) + (f", +{len(fails) - 5} more" if len(fails) > 5 else "")
            named = f", {len(fails)} failed: {shown}"
        if self.is_whole():
            if fails:
                return f"WHOLE RED ({k} of {n}{named})", 1
            return f"WHOLE GREEN ({k} of {n})", 0
        if fails:
            return f"PARTIAL RED ({k} of {n}{named})", 1
        return f"PARTIAL ({k} of {n}) — no verdict", 3


def walls(events: list[dict]) -> list[str]:
    """The run's cost as text lines: the prep, each leg, each file, each test,
    each gap (``tier1-run.py walls``)."""
    state = RecordState(events)
    out = []
    for ev in state.preamble + state.events:
        if ev["event"] == "prep":
            out.append(f"prep {float(ev.get('wall', 0)):.1f}s exit {ev.get('exit')}")
    leg = None
    last_at = None
    for ev in state.events:
        at = ev.get("at")
        if ev["event"] == "leg-start":
            if leg is not None:
                out.append(f"leg {leg['leg']} {float(last_at - leg['at']):.1f}s ended: died")
            leg = ev
        elif ev["event"] == "leg-end" and leg is not None:
            out.append(f"leg {leg['leg']} {float(at - leg['at']):.1f}s ended: {ev.get('reason')}")
            leg = None
        if isinstance(at, (int, float)):
            last_at = at
    if leg is not None and last_at is not None:
        out.append(f"leg {leg['leg']} {float(last_at - leg['at']):.1f}s ended: died")
    per_file: dict[str, float] = {}
    tests = []
    for ev in state.events:
        if ev["event"] == "outcome":
            wall = float(ev.get("wall", 0.0))
            per_file[ev["nodeid"].split("::", 1)[0]] = per_file.get(ev["nodeid"].split("::", 1)[0], 0.0) + wall
            tests.append((wall, ev["nodeid"], ev.get("outcome")))
    for f, w in sorted(per_file.items(), key=lambda kv: -kv[1]):
        out.append(f"file {w:.1f}s {f}")
    for w, nodeid, outcome in sorted(tests, key=lambda t: -t[0]):
        out.append(f"test {w:.1f}s {outcome} {nodeid}")
    for ev in state.events:
        if ev["event"] == "gap":
            out.append(f"gap {float(ev.get('secs', 0)):.1f}s")
    return out


def _boot_clock() -> float:
    """A clock that keeps counting while the machine is suspended where the OS
    has one (CLOCK_BOOTTIME); monotonic elsewhere."""
    if hasattr(time, "CLOCK_BOOTTIME"):
        return time.clock_gettime(time.CLOCK_BOOTTIME)
    return time.monotonic()


class Ticker:
    """Point (5)'s ticker: a tick every :data:`TICK_SECS`; two ticks more than
    :data:`GAP_SECS` apart are a gap the machine did not run. The clock is
    injectable (and ``offset`` lets a test move it), so a gap is planted, never
    slept."""

    def __init__(self, on_gap=None, clock=_boot_clock, interval=TICK_SECS, threshold=GAP_SECS):
        self.clock = clock
        self.offset = 0.0
        self.interval = interval
        self.threshold = threshold
        self.on_gap = on_gap
        self.gaps: list[tuple[float, float]] = []  # (start, end) on this clock
        self._lock = threading.Lock()
        self._last = None
        self._stop = threading.Event()
        self._thread = None

    def now(self) -> float:
        return self.clock() + self.offset

    def tick(self) -> None:
        with self._lock:
            now = self.now()
            last, self._last = self._last, now
            if last is not None and now - last > self.threshold:
                self.gaps.append((last, now))
                gap = (last, now)
            else:
                gap = None
        if gap and self.on_gap:
            self.on_gap(gap[1] - gap[0])

    def gap_within(self, start: float, end: float) -> float:
        """Seconds of gap overlapping [start, end]."""
        with self._lock:
            return sum(
                max(0.0, min(g1, end) - max(g0, start)) for g0, g1 in self.gaps
                if g1 > start and g0 < end
            )

    def start(self) -> None:
        self.tick()

        def loop():
            while not self._stop.wait(self.interval):
                self.tick()

        self._thread = threading.Thread(target=loop, name="run-record-ticker", daemon=True)
        self._thread.start()

    def stop(self) -> None:
        self._stop.set()


def classify(outcome: str, gap_secs: float, was_interrupted: bool) -> tuple[str, bool]:
    """(recorded outcome, final) for a test's outcome (point (5)): a failure with
    a gap inside it is `interrupted` and not final, once; a pass stands."""
    if outcome in FAILURES and gap_secs > 0 and not was_interrupted:
        return "interrupted", False
    return outcome, True


def _git_tip(cwd) -> str:
    try:
        out = subprocess.run(
            ["git", "rev-parse", "HEAD"], cwd=cwd, capture_output=True, text=True, timeout=30,
        )
        return out.stdout.strip() or "unknown"
    except (OSError, subprocess.SubprocessError):
        return "unknown"


_EXIT_REASONS = {0: "complete", 1: "complete", 2: "interrupted", 3: "ceiling", 4: "usage error",
                 5: "no tests"}


def add_options(parser) -> None:
    group = parser.getgroup("run record")
    group.addoption("--run-record", action="store", default=None, metavar="FILE",
                    help="Append one flushed JSON line per event of this run to FILE (a header "
                         "with the tip and the selection's digest, each test's start and outcome, "
                         "each leg's start and end) — the whole run in legs "
                         "(merge-gate-check-win.md, gate 10). Read it with the run reader (tier1-run.py). "
                         "Spell it `--run-record=FILE`: pytest's early rootdir scan reads a "
                         "separate value that names an existing file as a test path, which moves "
                         "the rootdir — and with it every node id — on the second leg.")
    group.addoption("--resume", action="store_true", default=False,
                    help="With --run-record: deselect every test the record holds a final outcome "
                         "for, when its tip and selection digest are this run's; a record of "
                         "another tip or selection is set aside and the run starts whole.")


def configure(config) -> None:
    """Register the plugin when ``--run-record`` is given."""
    path = config.getoption("run_record", None)
    if path and not config.pluginmanager.has_plugin(PLUGIN_NAME):
        config.pluginmanager.register(RunRecordPlugin(config, Path(path)), PLUGIN_NAME)


class RunRecordPlugin:
    def __init__(self, config, path: Path, tip: str | None = None, ticker: Ticker | None = None):
        self.config = config
        self.path = path
        self.resume = bool(config.getoption("resume", False))
        self.tip = tip or os.environ.get("FAUNA_RUN_RECORD_TIP") or _git_tip(str(config.rootpath))
        self.state: RecordState | None = None
        self.leg = 0
        self.ticker = ticker or Ticker(on_gap=self._on_gap)
        if self.ticker.on_gap is None:
            self.ticker.on_gap = self._on_gap
        self._fh = None
        self._lock = threading.Lock()
        self._current: dict[str, dict] = {}  # nodeid -> {t0, w0, reports}
        self._nothing_left = False

    # -- writing ---------------------------------------------------------
    def _write(self, event: str, **fields) -> None:
        line = json.dumps({"at": time.time(), **fields, "event": event}, sort_keys=True)
        with self._lock:
            if self._fh is None:
                self.path.parent.mkdir(parents=True, exist_ok=True)
                self._fh = open(self.path, "a", encoding="utf-8")
            self._fh.write(line + "\n")
            self._fh.flush()
            try:
                os.fsync(self._fh.fileno())
            except OSError:
                pass

    def _on_gap(self, secs: float) -> None:
        self._write("gap", secs=round(secs, 1))

    def _set_aside(self) -> None:
        aside = self.path.with_name(f"{self.path.name}.aside-{time.strftime('%Y%m%d-%H%M%S')}")
        n = 1
        while aside.exists():
            aside = aside.with_name(f"{aside.name}.{n}")
            n += 1
        os.replace(self.path, aside)

    # -- collection: header or resume ------------------------------------
    @_hookimpl(trylast=True)
    def pytest_collection_modifyitems(self, session, config, items):
        nodeids = [it.nodeid for it in items]
        digest = selection_digest(nodeids)
        existing = RecordState(read_events(self.path))
        if self.resume and existing.matches(self.tip, digest):
            self.state = existing
            done = set(existing.final)
            for nodeid, n in existing.dangling.items():
                if n >= 2 and nodeid not in done:
                    self._write("outcome", nodeid=nodeid, outcome="error", final=True,
                                wall=0.0, reason=TWICE_ENDED)
                    done.add(nodeid)
            self.state = RecordState(read_events(self.path))
            keep = [it for it in items if it.nodeid not in done]
            dropped = [it for it in items if it.nodeid in done]
            if dropped:
                config.hook.pytest_deselected(items=dropped)
                items[:] = keep
            self._nothing_left = not keep
        else:
            if existing.header is not None:
                # A prep written for THIS run after the old record's last leg is
                # carried into the new one, ahead of its header.
                events = read_events(self.path)
                trailing = []
                while events and events[-1]["event"] == "prep":
                    trailing.insert(0, events.pop())
                self._set_aside()
                for ev in trailing:
                    self._write("prep", **{k: v for k, v in ev.items() if k not in ("event", "at")})
            self._write("header", tip=self.tip, count=len(nodeids), digest=digest)
            self.state = RecordState(read_events(self.path))
        self.leg = self.state.legs + 1
        self._write("leg-start", leg=self.leg, selected=len(items))
        self.ticker.start()

    # -- per test --------------------------------------------------------
    @_hookimpl(tryfirst=True)
    def pytest_runtest_logstart(self, nodeid, location):
        self._current[nodeid] = {"t0": self.ticker.now(), "w0": time.monotonic(), "reports": []}
        self._write("start", nodeid=nodeid)

    def pytest_runtest_logreport(self, report):
        cur = self._current.get(report.nodeid)
        if cur is not None:
            cur["reports"].append(report)

    def pytest_runtest_logfinish(self, nodeid, location):
        cur = self._current.pop(nodeid, None)
        if cur is None:
            return
        self.ticker.tick()  # a gap that ends inside this test is seen now, not 30 s on
        outcome = _outcome_of(cur["reports"])
        gap = self.ticker.gap_within(cur["t0"], self.ticker.now())
        was = nodeid in (self.state.interrupted if self.state else {})
        recorded, final = classify(outcome, gap, was)
        fields = {"nodeid": nodeid, "outcome": recorded, "final": final,
                  "wall": round(time.monotonic() - cur["w0"], 3)}
        if gap:
            fields["gap"] = round(gap, 1)
        if recorded == "interrupted":
            fields["failed_as"] = outcome
            if self.state is not None:
                self.state.interrupted[nodeid] = fields
        self._write("outcome", **fields)

    # -- the leg's end ---------------------------------------------------
    @_hookimpl(trylast=True)
    def pytest_sessionfinish(self, session, exitstatus):
        self.ticker.stop()
        for nodeid, cur in list(self._current.items()):
            if not cur["reports"]:  # stopped before any phase ran (the run ceiling)
                self._write("not-run", nodeid=nodeid)
        status = int(getattr(session, "exitstatus", exitstatus))
        if self._nothing_left and status == 5:
            session.exitstatus = 0
            reason = "already whole"
        else:
            reason = _EXIT_REASONS.get(status, f"exit {status}")
        self._write("leg-end", leg=self.leg, reason=reason, exitstatus=status)
        with self._lock:
            if self._fh is not None:
                self._fh.close()
                self._fh = None


def _outcome_of(reports) -> str:
    """One outcome over a test's phase reports: an error in setup or teardown is
    `error`, a failed call `failed`, xfail/xpass named, a skip `skipped`."""
    outcome = "passed"
    for r in reports:
        if r.when == "call":
            if getattr(r, "wasxfail", None) is not None:
                outcome = "xfailed" if r.outcome == "skipped" else "xpassed"
            elif r.outcome == "failed":
                outcome = "failed"
            elif r.outcome == "skipped":
                outcome = "skipped"
        elif r.outcome == "failed":
            return "error"
        elif r.outcome == "skipped" and r.when == "setup":
            outcome = "xfailed" if getattr(r, "wasxfail", None) is not None else "skipped"
    if not reports:
        return "error"
    return outcome
