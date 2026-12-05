"""A run's failed tests, by node id, for the reading's retry alone.

A red-finding release reading ends by running each test that failed once more, alone, at the
same tip and against the same image (`docs/goal/architecture/release-attempt.md` § The release
attempt, *A failed test is retried alone before it is a red*). The ids it retries are the ones
pytest itself reported failed: with `FAUNA_E2E_FAILED_OUT` naming a file, every test whose
report failed in any phase (setup, call, teardown) appends its node id there as it is reported,
so a run that dies late still leaves the ids of what failed before. An `xfailed` test is not a
failure here (pytest reports it skipped) and is never retried. With the variable unset this
plugin does nothing. The reading's retry reads the file, dropping repeats.

An id is written as pytest takes it from the directory the run was started in, never pytest's own
rootdir-relative node id: the reading starts at the repository root on `tests/e2e-unified/tests/`,
whose rootdir is `tests/e2e-unified`, and the retry runs where the part ran — so a bare node id named
no file there, and every retry died on its usage, a red each (0.1.7's candidate reading).
"""

from __future__ import annotations

import os
from pathlib import Path

ENV = "FAUNA_E2E_FAILED_OUT"

#: What turns a rootdir-relative node id into one runnable from where the run was started.
_prefix = ""


def pytest_configure(config):
    global _prefix
    root = Path(config.rootpath).resolve()
    here = Path(config.invocation_params.dir).resolve()
    try:
        rel = root.relative_to(here).as_posix()
    except ValueError:  # started below the rootdir or beside it: the absolute path runs anywhere
        rel = root.as_posix()
    _prefix = "" if rel == "." else rel + "/"


def pytest_runtest_logreport(report):
    path = os.environ.get(ENV)
    if not path or not report.failed:
        return
    try:
        with open(path, "a", encoding="utf-8") as fh:
            fh.write(_prefix + report.nodeid + "\n")
    except OSError as exc:  # never fatal: the retry then runs nothing and the red stands
        print(f"\n[failed-out] could not append {report.nodeid} to {path}: {exc}", flush=True)
