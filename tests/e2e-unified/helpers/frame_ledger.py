"""The frame ledger: every e2e test's frame record, kept for every run.

Owner: `docs/goal/behavior/main-use-cases.md` § The journeys, point 2 (the frame
record), and the design record of 2026-11-19 § 2.4: the record is kept for every
e2e run, not only the journeys', keyed by the test's `feature` and `use_case`
markers, so the fact index can say which elements each feature's
tests touched and which no test ever showed.

One JSON line per test, written at its teardown (`conftest.py::
pytest_runtest_teardown`), into one file per pytest run under the harness's own
gitignored directory `.frame-record/` (``FAUNA_E2E_FRAME_LEDGER=<dir>``
redirects it, an off-token switches it off). The line holds the test's node id,
its outcome, its markers, the app and the entries since the test began, in
order: a gesture with its method, element, setup flag and frame (the sorted
visible ids, or ``null`` where unobserved, and beside an observed frame the
sorted ids present but out of view, ``out_of_view`` — the present ids are the
two lists together) and the layout class the app answered at it,
``layout_class`` (``null`` where the driver answers none); a read with its method, element and
what it found. The directory keeps the newest `KEEP_RUNS` run files.

Like the frame invariants it rides beside, it never fails the run it records:
every error here is swallowed.
"""

from __future__ import annotations

import json
import os
import time
from pathlib import Path

DIR_NAME = ".frame-record"
#: Run files kept; older ones are removed when a run opens its own.
KEEP_RUNS = 40
_OFF = frozenset({"", "0", "off", "no", "false", "none"})

_run_file: Path | None = None


def resolve_dir(env_value: str | None, harness_dir) -> Path | None:
    if env_value is None:
        return Path(harness_dir) / DIR_NAME
    if env_value.strip().lower() in _OFF:
        return None
    return Path(env_value)


def _open_run(directory: Path) -> Path:
    global _run_file
    if _run_file is None:
        directory.mkdir(parents=True, exist_ok=True)
        stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
        _run_file = directory / f"{stamp}-{os.getpid()}.jsonl"
        runs = sorted(directory.glob("*.jsonl"))
        for old in runs[: max(0, len(runs) - KEEP_RUNS + 1)]:
            try:
                old.unlink()
            except OSError:
                pass
    return _run_file


def entry_json(e) -> dict:
    if e.kind == "read":
        return {"read": e.method, "element": e.element, "seen": e.seen,
                **({"setup": True} if e.setup else {})}
    out = {"gesture": e.method, "element": e.element,
           **({"setup": True} if e.setup else {}),
           "visible": None if e.visible is None else sorted(e.visible)}
    if e.visible is not None:
        out["out_of_view"] = sorted((e.present or e.visible) - e.visible)
    out["layout_class"] = getattr(e, "layout_class", None)
    return out


def line(nodeid: str, outcome: str | None, markers: dict, app: str | None,
         entries) -> str:
    return json.dumps({"test": nodeid, "outcome": outcome, "app": app,
                       "markers": markers, "entries": [entry_json(e) for e in entries]},
                      separators=(",", ":")) + "\n"


def _markers(item) -> dict:
    out: dict = {}
    for name in ("feature", "use_case"):
        values = [str(a) for m in item.iter_markers(name) for a in m.args]
        if values:
            out[name] = values
    return out


def write(item, driver, harness_dir) -> None:
    """Append `item`'s record to this run's ledger file. Never raises."""
    try:
        directory = resolve_dir(os.environ.get("FAUNA_E2E_FRAME_LEDGER"), harness_dir)
        if directory is None or driver is None:
            return
        from drivers.gesture_record import entries_since_test_start

        entries = entries_since_test_start(driver)
        if not entries:
            return
        report = getattr(item, "_e2e_rep_call", None)
        # The driver's class names the app (`TuiDriver` → `tui`).
        app = type(driver).__name__.removesuffix("Driver").lower()
        text = line(item.nodeid, getattr(report, "outcome", None), _markers(item),
                    app, entries)
        with open(_open_run(directory), "a", encoding="utf-8") as fh:
            fh.write(text)
    except Exception:  # pragma: no cover - a recorder must never fail a run
        pass
