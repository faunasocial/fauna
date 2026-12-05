"""A candidate reading's selection by node id: a re-read runs only its touched set's tests.

A fix tip's re-read names its touched set's node ids in the file `FAUNA_READING_TESTS` points
at. The reading hands pytest those ids' FILES, never the ids: an id inside a module that
skips itself at import (`pytest.skip(..., allow_module_level=True)`, the web tests on a run that
does not select web) is a target pytest cannot resolve, so the whole run ended "found no
collectors", exit 4, with nothing of the set read (0.1.7 attempt 2, 2026-11-24). This plugin then
keeps only the listed ids — a parametrized test's every case under its listed function — and
deselects the rest of each file. With the variable unset it does nothing.

Ids are written repo-relative (`tests/e2e-unified/tests/…`) and pytest's are relative to its
rootdir; an id is matched on its path's tail from `tests/` on, so either spelling selects.
"""

from __future__ import annotations

import os
from pathlib import Path

ENV = "FAUNA_READING_TESTS"


def _key(nodeid: str) -> str:
    """`tests/…::name` with no parameter part, from either the repo or the rootdir spelling."""
    path, sep, rest = nodeid.partition("::")
    parts = Path(path).as_posix().split("/")
    if "tests" in parts:
        parts = parts[len(parts) - 1 - parts[::-1].index("tests"):]
    return "/".join(parts) + sep + rest.split("[", 1)[0]


def listed(path: str) -> set[str]:
    """The keys of the ids the file lists, blank lines skipped."""
    lines = Path(path).read_text(encoding="utf-8").splitlines()
    return {_key(line.strip()) for line in lines if line.strip()}


def pytest_collection_modifyitems(config, items):
    path = os.environ.get(ENV)
    if not path:
        return
    keep = listed(path)
    kept, dropped = [], []
    for item in items:
        (kept if _key(item.nodeid) in keep else dropped).append(item)
    if dropped:
        config.hook.pytest_deselected(items=dropped)
        items[:] = kept
