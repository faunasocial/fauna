"""The e2e host check (`helpers/prebuild_hosts.py`; `e2e-warm-pass.md` § The host check):
a prebuild job a host cannot run reds the check on that host, naming the job.

The replay is the job set `_prebuild_jobs` scheduled on Linux from 2026-11-09 to the
fix: the iOS File Provider suites' fixtures sat in a whole-suite run's
closure, so the simulator FFI slice (`_ensure_app_built("ios")`, `just
apple-ffi-test-sim`, target `aarch64-apple-ios-sim`) and the File Provider apps and
seats were scheduled on Linux, and every whole-suite warm pass there failed.
"""

import re
import types
from pathlib import Path

import pytest

import conftest  # noqa: E402  (tests/e2e-unified is on sys.path via conftest)
from helpers import prebuild_hosts as ph

pytestmark = pytest.mark.tier_1

_CONFTEST = Path(conftest.__file__)

#: The File Provider tail of a Linux whole-suite run's job list between 2026-11-09 and
#: the fix, after the ordinary Linux jobs (app set web, linux, tui).
_JOBS_2026_11_09 = [
    ("nest_binary", "_ensure_nest_built", ()),
    ("fauna-ffi cdylib (build)", "_ensure_fauna_ffi_built", ()),
    ("fauna-ffi cdylib", "_ensure_fauna_ffi_loaded", ()),
    ("app[linux]", "_ensure_app_built", ("linux",)),
    ("app[tui]", "_ensure_app_built", ("tui",)),
    ("app[web]", "_ensure_app_built", ("web",)),
    ("ios simulator ffi slice (file-provider app)", "_ensure_app_built", ("ios",)),
    ("ios file-provider app (xcodebuild)", "_ensure_ios_fp_app_built", ()),
    ("ios file-provider seat 0 (create + finish booting)", "_prewarm_ios_fp_seat", (0,)),
    ("ios simulators (still booted?)", "_recheck_ios_simulators", ()),
    ("macos file-provider app (xcodebuild)", "_ensure_fp_host_app_built", ()),
]


def test_the_2026_11_09_job_set_is_red_on_linux_naming_the_simulator_slice():
    rc, lines = ph.report(_JOBS_2026_11_09, platform="linux")
    assert rc == 1
    text = "\n".join(lines)
    assert "UNRUNNABLE ios simulator ffi slice (file-provider app):" in text
    assert "runs only on darwin, not linux" in text
    named = [ln for ln in lines if "UNRUNNABLE" in ln]
    assert len(named) == 5, named  # the slice, both apps, the seat, the recheck
    assert lines[-1].startswith(f"{ph.PREFIX} RED: 5 of {len(_JOBS_2026_11_09)}")
    # Not one of the Linux jobs is named.
    for label in ("app[linux]", "app[tui]", "app[web]", "nest_binary"):
        assert f"UNRUNNABLE {label}:" not in text


def test_the_same_job_set_is_green_on_mac_but_for_the_linux_apps():
    bad = dict(ph.unrunnable(_JOBS_2026_11_09, platform="darwin"))
    assert set(bad) == {"app[linux]", "app[web]"}


def test_windows_jobs_run_only_on_windows():
    jobs = [("windows flaui bridge", "_ensure_windows_flaui_bridge_built", ()),
            ("app[windows]", "_ensure_app_built", ("windows",))]
    assert ph.report(jobs, platform="win32")[0] == 0
    assert [lb for lb, _ in ph.unrunnable(jobs, platform="linux")] == [
        "windows flaui bridge", "app[windows]"]


def test_an_unclassified_builder_or_app_is_red_never_presumed_runnable():
    jobs = [("new thing", "_ensure_new_thing_built", ()),
            ("app[kiosk]", "_ensure_app_built", ("kiosk",))]
    bad = ph.unrunnable(jobs, platform="linux")
    assert [lb for lb, _ in bad] == ["new thing", "app[kiosk]"]
    assert all("has no row in helpers/prebuild_hosts.py" in why for _, why in bad)


def test_every_builder_conftest_names_has_a_row():
    """A builder added to `_prebuild_jobs` without a host row would red every host's
    check at its first collection; this catches it at the edit instead."""
    text = _CONFTEST.read_text(encoding="utf-8")
    named = set(re.findall(r'"(_(?:ensure|prewarm|restore|recheck|get)_[a-z0-9_]+)"', text))
    assert named, "the scan found no builder names: its pattern is stale"
    missing = sorted(n for n in named
                     if n not in ph.BUILDER_HOSTS and n not in ph.APP_BUILDERS)
    assert not missing, missing
    # And every app the suite can name an app build for.
    for app in conftest.APP_PATHS:
        assert app in ph.APP_HOSTS, app


def test_todays_prebuild_of_a_file_provider_closure_is_green_off_macos(monkeypatch):
    """The 2026-11-21 fix, read through the host check: the same closure on Linux
    and Windows schedules nothing either host cannot run."""
    seat = {"fauna_ios_fp_app", "fp_device", "fauna_fp_host_app"}
    monkeypatch.setattr(conftest, "_real_fixture_closure", lambda item: item.closure)
    monkeypatch.setattr(conftest, "_helper_bin_jobs", lambda s, r: [])
    monkeypatch.setattr(conftest, "_macos_spawns_a_real_sync_agent", lambda items: False)
    monkeypatch.setattr(conftest, "_ios_seats_needed", lambda s: 1)
    items = [types.SimpleNamespace(closure=set(seat), get_closest_marker=lambda name: None)]
    session = type("S", (), {"items": items})()
    for detected, platform, apps in (("ubuntu", "linux", {"linux", "web", "tui"}),
                                     ("windows", "win32", {"windows", "tui"})):
        monkeypatch.setattr(conftest, "detect_platform", lambda d=detected: d)
        monkeypatch.setattr(conftest, "_prebuild_app_set", lambda s, r, a=apps: set(a))
        rc, lines = ph.report(conftest._prebuild_jobs(session), platform=platform)
        assert rc == 0, lines


def test_host_of_reads_sys_platform_prefixes():
    assert ph.host_of("linux") == "linux"
    assert ph.host_of("darwin") == "darwin"
    assert ph.host_of("win32") == "win32"
