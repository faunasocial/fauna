#!/usr/bin/env -S uv run --quiet --no-project
"""Run a build command only if any source is newer than the oldest target.

Usage:
    build-if-stale.py --target T [--target T2 ...] \
                      --source S [--source S2 ...] \
                      [-q] -- <build-cmd...>

Each --target may be a file or a directory. For a directory, freshness is the
mtime of its newest file (which is what a fresh build produces). Each --source
may be a file or a directory (recursively scanned). --exclude takes glob
pattern(s) matched against each source file's path; matching files are ignored
(e.g. `--exclude '*/pkg/*'` to skip wasm-pack build outputs when watching a
whole crate tree).

Rebuild is triggered when:
  - any target is missing, OR
  - the newest source mtime is greater than the OLDEST target's freshness signal
    (so a single stale target file in a multi-target generator forces a rerun).

Exits 0 silently if up-to-date. Otherwise runs <cmd> and exits with its rc.

--stamp: freshness for commands whose outputs don't move on a no-op (cargo).
    A `cargo build` that concludes "nothing to do" leaves its artifact's mtime
    untouched, so keying freshness on the artifact goes PERMANENTLY stale the
    first time a source's mtime churns without a semantic change (a rebase does
    this to the whole tree) — and if the command is slot-wrapped, every such run
    queues for a machine-wide build slot to do nothing. With `--stamp PATH`:
      * the stamp is THE freshness signal (its mtime vs the newest source);
      * `--target` entries become EXISTENCE checks only (`cargo clean -p`
        removes the artifact but not the stamp — a missing target forces a run);
      * on success the stamp is committed with the instant the command STARTED
        as its mtime — the build-slot GRANT when the command is slot-wrapped
        (build-slot.py hands it back via FAUNA_SLOT_GRANT_FILE; see
        run_for_stamp), else the pre-run instant — so a source edited while the
        build ran stays newer than the stamp and the next run picks it up (a
        post-run mtime would silently absorb it), while one edited while the
        build only QUEUED was compiled by it and counts as fresh;
      * a failed command commits nothing.
    Spec: docs/goal/architecture/build-system.md § How the gate works →
    "Gating a cargo step".

--content-key (with --stamp only): a stamp the mtimes call stale is still fresh
    when the CONTENT it was built from is unchanged. Before the command runs,
    the HEAD tree id of every --source is recorded in the stamp — only when
    each one resolves in HEAD and `git status` shows nothing under them (no
    edit, no untracked file). A later check that finds the same ids on a
    clean tree, and no git-ignored, non-excluded file under a source newer
    than the stamp (an ignored file has no tree id, so its mtime is still the
    only signal), reports up-to-date. Anything else — a dirty tree, a source
    outside the repository, git unavailable — leaves the mtime verdict
    standing. The converse also holds: a clean tree whose ids DIFFER from the
    recorded ones is stale even when every mtime reads older than the stamp
    (mtimes moved backwards, observed on macOS 2026-11-09). What it buys: a
    rebase, checkout or seed that touches every file without changing a byte
    no longer sends a cargo no-op into the build-slot queue, and a mtime
    rewrite can no longer hide a content change from the gate.
    Spec: docs/goal/architecture/build-system.md § How the gate works →
    "Gating a cargo step".

--check: report freshness via exit code (0 fresh / 1 stale-or-missing) WITHOUT
    running <cmd>. `cmd` and the `--` separator become optional — a probe has
    nothing to run. Lets a caller decide "is there ANY work?" across several
    gates before acquiring a shared resource (a build slot, an out-dir mutex)
    that a fully warm invocation would otherwise queue for needlessly. Same
    --target/--source/--exclude/--stamp semantics as normal mode; -q silences
    the status line for either outcome (normal mode's -q only silences the
    up-to-date line, since the stale/missing lines there also announce that a
    build is about to run).

Warmth (2026-11-01): when the gate runs <cmd> it hands the command its verdict
    in FAUNA_BUILD_WARMTH — `cold` when a --target is missing (or, with no
    --target, the stamp is), so the build starts from nothing; `warm` when
    every target is there and only stale, so it builds incrementally. A
    slot-wrapped command's build-slot.py copies it onto its grant line, which
    is what `slot-waits.py --needs --json` splits the demand profile by
    (delayed-testing.md § The verify queue → *The demand profile*). The gate is
    read once: the verdict it already reached is the one handed on.
"""
from __future__ import annotations
import argparse
import fnmatch
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def _target_freshness(path: Path) -> float:
    """Mtime signal for a single target. Files: own mtime. Dirs: newest file inside."""
    if path.is_file():
        return path.stat().st_mtime
    if path.is_dir():
        mtimes = [p.stat().st_mtime for p in path.rglob("*") if p.is_file()]
        return max(mtimes) if mtimes else 0.0
    return 0.0


def _excluded(p: Path, excludes: list[str]) -> bool:
    s = p.as_posix()
    return any(fnmatch.fnmatch(s, pat) for pat in excludes)


def _source_newest(path: Path, excludes: list[str]) -> float:
    """Newest mtime across a source path. Files: own mtime. Dirs: newest file
    inside, skipping files whose path matches any --exclude glob."""
    if path.is_file():
        return path.stat().st_mtime
    if path.is_dir():
        return max(
            (
                p.stat().st_mtime
                for p in path.rglob("*")
                if p.is_file() and not _excluded(p, excludes)
            ),
            default=0.0,
        )
    raise SystemExit(f"build-if-stale: source not found: {path}")


#: The gate's verdict handed to the command it runs (module docstring §
#: Warmth); build-slot.py's `_log_grant` reads it onto the grant line.
WARMTH_ENV = "FAUNA_BUILD_WARMTH"


#: The rebuild-reason log (e2e-warm-pass.md, *The warm pass names every
#: rebuild*): when set, every stamp gate that decides to BUILD appends one
#: `<gate label>\t<reason>` line to the file it names, the reason in the gate's
#: own words. A warm gate, and a `--check` probe, write nothing. The e2e
#: prebuild sets it around each job and prints `[prebuild] rebuilt …` from it.
REASON_LOG_ENV = "FAUNA_BUILD_REASON_LOG"


def note_rebuild(label: str, reason: str, env=None) -> None:
    """Append one rebuild reason to the `REASON_LOG_ENV` file, if one is named.
    Never fails the gate: an unwritable log loses the line, not the build."""
    path = (os.environ if env is None else env).get(REASON_LOG_ENV)
    if not path:
        return
    try:
        with open(path, "a", encoding="utf-8") as fh:
            fh.write(f"{label}\t{' '.join(reason.split())}\n")
    except OSError:
        pass


#: build-slot.py writes the instant it granted the slot into the file this
#: variable names (build-slot.py's module docstring § Grant instant).
GRANT_FILE_ENV = "FAUNA_SLOT_GRANT_FILE"


def resolve_program(name: str, *, nt: bool = os.name == "nt", path: str | None = None,
                    system_root: str | None = None, which=shutil.which) -> str:
    """The program a build command's bare `bash` names, never Windows' WSL launcher.

    On Windows a bare name goes through CreateProcess, which searches the system
    directory BEFORE PATH, so `bash` reached C:\\Windows\\System32\\bash.exe — WSL,
    with no distribution on GitHub's runners — whatever PATH said: the Store
    workflow's recipe-calling runs died at their first `-- bash -c` command
    (2026-11-06). Resolve it over PATH with the Windows directory left out (Git's
    bash), and leave every other name, a path, and every other OS alone.
    """
    if not nt or os.path.dirname(name) or Path(name).stem.lower() != "bash":
        return name
    root = (system_root or os.environ.get("SystemRoot") or r"C:\Windows").rstrip("\\").lower()
    dirs = [d for d in (os.environ.get("PATH", "") if path is None else path).split(";")
            if d and d.rstrip("\\").lower() != root and not d.lower().startswith(root + "\\")]
    return which(name, path=";".join(dirs)) or name


def run_for_stamp(cmd: list[str], run=subprocess.call, **kwargs):
    """Run `cmd` and return `(run's result, freshness instant)` — the ONE place
    a cargo freshness stamp's instant is decided (this script's `--stamp` and
    tests/common/nest.py's builders share it).

    The instant is when the build STARTED reading its inputs: the build-slot
    grant when `cmd` is slot-wrapped, else the pre-run instant (with no slot
    to wait for the two coincide — a solo checkout, an unwrapped command, or
    a slot script too old to know the handoff). An input edited while the
    build queued was compiled by it, so dating the stamp at the request would
    send the next freshness check back into the `build` queue for nothing.
    `run` is subprocess.call or subprocess.run; `kwargs` pass through.
    """
    pre = time.time()
    with tempfile.TemporaryDirectory(prefix="fauna-grant-") as d:
        grant = Path(d) / "instant"
        env = dict(kwargs.pop("env", None) or os.environ)
        outer = env.get(GRANT_FILE_ENV)
        env[GRANT_FILE_ENV] = str(grant)
        result = run(cmd, env=env, **kwargs)
        try:
            text = grant.read_text()
            granted = float(text)
        except (OSError, ValueError):
            granted, text = pre, ""
    if outer and text:
        forward_grant(outer, text)
    return result, max(pre, granted)


def forward_grant(path: str, text: str) -> None:
    """Hand a grant instant on to the caller that asked for it before this script took the
    variable over (a release attempt's `run-step` dates its step at the grant): written as
    build-slot.py writes it, exclusively, so the earliest grant of a sequence wins."""
    try:
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
    except OSError:
        return
    with os.fdopen(fd, "w") as f:
        f.write(text)


def commit_stamp(stamp: Path, instant: float, text: str) -> None:
    """Write a freshness stamp whose mtime is `instant` (from run_for_stamp)."""
    stamp.parent.mkdir(parents=True, exist_ok=True)
    stamp.write_text(text)
    os.utime(stamp, (instant, instant))


#: The stamp line carrying the content key (`--content-key`).
CONTENT_KEY_PREFIX = "content-key: "


def _git_out(*args: str) -> str | None:
    try:
        r = subprocess.run(["git", *args], capture_output=True, text=True)
    except OSError:
        return None
    return r.stdout if r.returncode == 0 else None


def content_key(sources: list[Path]) -> str | None:
    """The HEAD tree ids of `sources`, or None when the tree under them is not
    exactly HEAD's (an edit, an untracked file) or a source is not in HEAD."""
    paths = [s.as_posix() for s in sources]
    status = _git_out("status", "--porcelain", "--", *paths)
    if status is None or status.strip():
        return None
    ids = []
    for p in paths:
        out = _git_out("rev-parse", "--verify", "-q", f"HEAD:./{p}")
        if out is None:
            return None
        ids.append(f"{p}={out.strip()}")
    return " ".join(ids)


def _ignored_newest(sources: list[Path], excludes: list[str]) -> float | None:
    """Newest mtime over the git-ignored, non-excluded files under `sources`."""
    out = _git_out("ls-files", "-z", "--others", "--ignored", "--exclude-standard",
                   "--", *(s.as_posix() for s in sources))
    if out is None:
        return None
    newest = 0.0
    for name in filter(None, out.split("\0")):
        p = Path(name)
        if not _excluded(p, excludes) and p.is_file():
            newest = max(newest, p.stat().st_mtime)
    return newest


def _recorded_key(stamp: Path) -> str | None:
    try:
        lines = stamp.read_text().splitlines()
    except OSError:
        return None
    for line in lines:
        if line.startswith(CONTENT_KEY_PREFIX):
            return line[len(CONTENT_KEY_PREFIX):]
    return None


def content_changed(stamp: Path, sources: list[Path]) -> bool:
    """`--content-key`'s other verdict: the stamp recorded a key and the tree
    under the sources is clean at a DIFFERENT one — stale whatever the mtimes
    say. A missing record or a dirty tree (no key to compare) says nothing."""
    recorded = _recorded_key(stamp)
    if not recorded:
        return False
    current = content_key(sources)
    return current is not None and current != recorded


def content_fresh(stamp: Path, sources: list[Path], excludes: list[str]) -> bool:
    """`--content-key`'s verdict: same tree ids on a clean tree, and no ignored
    source newer than the stamp."""
    recorded = _recorded_key(stamp)
    if not recorded or content_key(sources) != recorded:
        return False
    ignored = _ignored_newest(sources, excludes)
    return ignored is not None and ignored <= stamp.stat().st_mtime


def main() -> int:
    if "--" in sys.argv:
        sep = sys.argv.index("--")
        parser_args = sys.argv[1:sep]
        cmd = sys.argv[sep + 1:]
        if cmd:
            cmd[0] = resolve_program(cmd[0])
    else:
        parser_args = sys.argv[1:]
        cmd = []

    parser = argparse.ArgumentParser()
    parser.add_argument("--target", action="append", default=[])
    parser.add_argument("--source", action="append", default=[], required=True)
    parser.add_argument("--exclude", action="append", default=[],
                        help="Glob(s) matched against source file paths; matches ignored")
    parser.add_argument("-q", "--quiet", action="store_true",
                        help="Suppress the status line (normal mode: up-to-date only; "
                             "--check mode: either outcome)")
    parser.add_argument("--label", default=None,
                        help="Short name shown in log lines (defaults to first target)")
    parser.add_argument("--stamp", default=None,
                        help="Freshness stamp for no-op-friendly commands (cargo): the "
                             "stamp's mtime is the freshness signal, --target entries are "
                             "existence checks, and success commits the build's start "
                             "instant (the slot grant) "
                             "(see module docstring)")
    parser.add_argument("--check", action="store_true",
                        help="Report freshness via exit code without running <cmd> "
                             "(see module docstring)")
    parser.add_argument("--content-key", action="store_true",
                        help="With --stamp: a clean tree at the HEAD tree ids the stamp "
                             "recorded is fresh whatever the mtimes (see module docstring)")
    args = parser.parse_args(parser_args)
    if args.content_key and args.stamp is None:
        parser.error("--content-key needs --stamp (the key is recorded in the stamp)")

    if not args.check and not cmd:
        print("build-if-stale: missing build command after --", file=sys.stderr)
        print(__doc__, file=sys.stderr)
        return 2
    if not args.target and not args.stamp:
        parser.error("at least one --target (or --stamp) is required")

    targets = [Path(t) for t in args.target]
    sources = [Path(s) for s in args.source]
    label = args.label or (args.target[0] if args.target else args.stamp)

    def run_and_commit(warmth: str) -> int:
        env = {**os.environ, WARMTH_ENV: warmth}
        if args.stamp is None:
            return subprocess.call(cmd, env=env)
        # Taken BEFORE the run, like the stamp's instant: an edit or commit
        # landing while the build runs leaves a tree this key no longer names.
        key = content_key(sources) if args.content_key else None
        rc, instant = run_for_stamp(cmd, env=env)
        if rc == 0:
            text = "build-if-stale freshness stamp; mtime = build start (slot grant)\n"
            if key:
                text += f"{CONTENT_KEY_PREFIX}{key}\n"
            commit_stamp(Path(args.stamp), instant, text)
        return rc

    missing = [t for t in targets if not t.exists()]
    # Cold when an artifact is absent (nothing to build on); a missing stamp
    # beside present targets is a lost record, not a cold tree.
    warmth = "cold" if missing or not targets else "warm"
    if args.stamp is not None and not Path(args.stamp).exists():
        missing.insert(0, Path(args.stamp))
    if missing:
        if args.check:
            if not args.quiet:
                print(f"[build-if-stale] {label}: missing {missing[0]} → stale", flush=True)
            return 1
        print(f"[build-if-stale] {label}: missing {missing[0]} → building", flush=True)
        note_rebuild(label, f"missing {missing[0]}")
        return run_and_commit(warmth)

    if args.stamp is not None:
        # Stamp mode: the stamp alone carries freshness — an existing target
        # OLDER than the sources is the cargo-no-op signature, not staleness.
        target_freshness = Path(args.stamp).stat().st_mtime
    else:
        target_freshness = min(_target_freshness(t) for t in targets)
    source_newest = max(_source_newest(s, args.exclude) for s in sources)

    if (source_newest > target_freshness and args.content_key
            and content_fresh(Path(args.stamp), sources, args.exclude)):
        if not args.quiet:
            print(f"[build-if-stale] {label}: up-to-date (content key unchanged)", flush=True)
        return 0

    if (source_newest <= target_freshness and args.content_key
            and content_changed(Path(args.stamp), sources)):
        # Mtimes moved backwards past the stamp (a pass rewriting checkout
        # mtimes to a rounded past instant) while the content changed.
        if args.check:
            if not args.quiet:
                print(f"[build-if-stale] {label}: stale (content key changed)", flush=True)
            return 1
        print(f"[build-if-stale] {label}: stale (content key changed) → building", flush=True)
        note_rebuild(label, "stale (content key changed)")
        return run_and_commit("warm")

    if source_newest > target_freshness:
        if args.check:
            if not args.quiet:
                print(f"[build-if-stale] {label}: stale", flush=True)
            return 1
        print(f"[build-if-stale] {label}: stale → building", flush=True)
        note_rebuild(label, "stale (a source newer than the stamp)")
        return run_and_commit("warm")

    if not args.quiet:
        print(f"[build-if-stale] {label}: up-to-date", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
