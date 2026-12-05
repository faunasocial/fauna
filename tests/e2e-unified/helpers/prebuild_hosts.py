"""Which host OS can run each prebuild job — the e2e host check's table.

The prebuild (`conftest.py::_prebuild_jobs`) schedules a job per binary, app and
device the collected tests reach. Some of those jobs only one host OS can run:
an `xcodebuild` or a simulator boot only macOS, the FlaUI bridge only Windows,
the SPA only Linux (`build-system.md` § The Deno build sandbox). A job scheduled
on a host that cannot run it fails on both tries, and every whole-suite warm
pass on that host fails with it — from 2026-11-09 the simulator FFI slice of
the iOS File Provider suites was scheduled on Linux, and it was first read as
infra twelve days later, inside a release attempt.

`unrunnable(jobs, platform)` names every such job; the e2e host check
(`just e2e-host-check`, the merge-gate check's `e2e-host-check` gate on each
machine; `e2e-warm-pass.md` § The host check) runs it over the whole suite's
job list and reds on any. Nothing here builds or probes anything: a job's host
is read off its builder's name (and, for an app build, the app).

EVERY builder `_prebuild_jobs` / `_web_spa_jobs` can schedule has a row in
`BUILDER_HOSTS` — `ANY` included — so a new builder is classified when it is
added: `test_prebuild_hosts.py` fails on a builder named in `conftest.py` that
the table does not hold.
"""

from __future__ import annotations

import sys
from collections.abc import Iterable

LINUX = "linux"
MACOS = "darwin"
WINDOWS = "win32"
#: Every host OS a dev machine runs (`sys.platform` values).
HOSTS = frozenset({LINUX, MACOS, WINDOWS})
ANY = HOSTS

#: The hosts that can build and launch each app (`_ensure_app_built(app)`,
#: `_ensure_release_app_built(app, …)`): the apple apps on macOS, the windows
#: app on Windows, web, linux and android on Linux (web: the Deno build
#: sandbox; android: its Gradle build is Linux's), the tui on every host.
APP_HOSTS: dict[str, frozenset[str]] = {
    "ios": frozenset({MACOS}),
    "macos": frozenset({MACOS}),
    "windows": frozenset({WINDOWS}),
    "web": frozenset({LINUX}),
    "linux": frozenset({LINUX}),
    "android": frozenset({LINUX}),
    "android-kids": frozenset({LINUX}),
    "tui": ANY,
}

#: Builders whose host is the app named by their first argument.
APP_BUILDERS = frozenset({"_ensure_app_built", "_ensure_release_app_built"})

_APPLE = frozenset({MACOS})

#: Every other builder's hosts.
BUILDER_HOSTS: dict[str, frozenset[str]] = {
    # cargo builds of workspace binaries: every host.
    "_ensure_nest_built": ANY,
    "_ensure_ap_nest_built": ANY,
    "_ensure_bluesky_nest_built": ANY,
    "_ensure_bridges_nest_built": ANY,
    "_ensure_mail_bridge_built": ANY,
    "_ensure_mail_bridge_e2e_built": ANY,
    "_ensure_atproto_bridge_built": ANY,
    "_ensure_atproto_bridge_e2e_built": ANY,
    "_ensure_seal_helper_built": ANY,
    "_ensure_sync_agent_built": ANY,
    "_ensure_cli_built": ANY,
    "_ensure_fauna_ffi_built": ANY,
    "_ensure_fauna_ffi_loaded": ANY,
    "_ensure_helper_bin_built": ANY,
    # the SPA and its witness chunks: Linux only (the Deno build sandbox).
    "_ensure_web_spa_built": frozenset({LINUX}),
    "_ensure_wasm_panic_witness_built": frozenset({LINUX}),
    # xcodebuild, the xcframework and the simulators: macOS only.
    "_ensure_ios_app_built": _APPLE,
    "_ensure_ios_fp_app_built": _APPLE,
    "_ensure_fp_host_app_built": _APPLE,
    "_ensure_macos_pkg_built": _APPLE,
    "_restore_full_apple_ffi": _APPLE,
    "_get_ios_setup": _APPLE,
    "_prewarm_ios_seat": _APPLE,
    "_prewarm_ios_fp_seat": _APPLE,
    "_prewarm_ios_ipad_seat": _APPLE,
    "_prewarm_ios_device_seat": _APPLE,
    "_recheck_ios_simulators": _APPLE,
    # the FlaUI bridge and the MSI's release ffi: Windows only.
    "_ensure_windows_flaui_bridge_built": frozenset({WINDOWS}),
    "_ensure_windows_release_ffi_built": frozenset({WINDOWS}),
}

#: The prefix of every host-check line — what a grade greps for.
PREFIX = "[e2e-host]"


def host_of(platform: str = sys.platform) -> str:
    """The table's name for `platform` (`sys.platform`, e.g. `linux`, `darwin`, `win32`)."""
    for host in HOSTS:
        if platform.startswith(host):
            return host
    return platform


def job_hosts(builder: str, args: tuple = ()) -> frozenset[str] | None:
    """The hosts that can run one job, or None for a builder or app the table does
    not know (the host check reds on it: an unclassified job is unproven, never
    presumed runnable)."""
    if builder in APP_BUILDERS:
        app = args[0] if args else None
        return APP_HOSTS.get(app)
    return BUILDER_HOSTS.get(builder)


def unrunnable(jobs: Iterable[tuple], platform: str = sys.platform) -> list[tuple[str, str]]:
    """`(label, why)` for every job of `jobs` — `(label, builder name, args)` each, as
    `_prebuild_jobs` returns them — that `platform` cannot run, in job order."""
    host = host_of(platform)
    found = []
    for label, builder, args in jobs:
        hosts = job_hosts(builder, tuple(args))
        if hosts is None:
            what = f"app {args[0]!r}" if builder in APP_BUILDERS and args else f"builder {builder}"
            found.append((label, f"{what} has no row in helpers/prebuild_hosts.py"))
        elif host not in hosts:
            found.append((label, f"{builder}{tuple(args)!r} runs only on "
                                 f"{', '.join(sorted(hosts))}, not {host}"))
    return found


def report(jobs: list[tuple], platform: str = sys.platform) -> tuple[int, list[str]]:
    """The host check's verdict over `jobs`: (exit code, lines). Exit 0 when every job
    can run on `platform`, else 1 with one `UNRUNNABLE` line per job."""
    host = host_of(platform)
    bad = unrunnable(jobs, platform)
    lines = [f"{PREFIX} UNRUNNABLE {label}: {why}" for label, why in bad]
    if bad:
        lines.append(f"{PREFIX} RED: {len(bad)} of {len(jobs)} prebuild job(s) cannot run on {host}")
        return 1, lines
    lines.append(f"{PREFIX} GREEN: all {len(jobs)} prebuild job(s) can run on {host}")
    return 0, lines
