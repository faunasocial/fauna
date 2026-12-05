#!/usr/bin/env python3
"""The artifacts this tree's version builds (stdlib only).

A train builds and ships every release artifact. A patch release builds only the
artifacts its hole reaches, and every other artifact keeps the version it has
(docs/goal/architecture/patch-release.md § What is built and what is read). The
patch release's version bump writes `installer/patch-artifacts.json`, which names
each artifact's version:

    {"schema": 1, "version": "0.1.8", "base_version": "0.1.7",
     "versions": {"image": "0.1.8", "linux-packages": "0.1.7", ...}}

The same file, with `"kind": "train"`, is a train that leaves an app out on the
owner's word: its artifacts are outside the set at the version they keep, each
below the train's, and every other artifact is built at the train's version
(docs/goal/architecture/release-attempt.md § The release attempt, *An app is left
out of a train only on the owner's word*). A file with no `kind`, or `"patch"`, is
a patch release's set.

The file is read only when its `version` is this tree's product version (the root
Cargo.toml's `[workspace.package] version`): it stays on `main` after its release,
and the next version's tree reads every artifact at that version again.

    release-set.py [<root>]               print `<artifact>=true|false` per artifact (`-` as `_`)
                                          (a release workflow appends it to
                                          $GITHUB_OUTPUT), plus the groups below
    release-set.py [<root>] --version-of <artifact>
                                          print the version the artifact is at

The release workflows' jobs read these outputs, so a job outside the set is skipped,
never failed; the downloads check and the site read each cell's artifact's version.
"""

import json
import re
import sys
from pathlib import Path

#: The release artifacts, as the release table names them (`release_attempt.PATCH_ARTIFACTS`).
ARTIFACTS = ("image", "linux-packages", "darwin-servers", "windows-msi", "windows-store",
             "android-app", "macos-app", "ios-app")
#: The output names a workflow's `if:` reads for groups of artifacts that share a job.
GROUPS = {
    "rust": ("linux-packages", "darwin-servers"),
    "release_files": ("linux-packages", "darwin-servers", "windows-msi"),
    "release_yml": ("linux-packages", "darwin-servers", "windows-msi", "windows-store",
                    "android-app"),
    "release_macos_yml": ("macos-app", "ios-app"),
}
SET_FILE = "installer/patch-artifacts.json"
#: A set file's kinds: a patch release's set (the default), or a train's leave-out.
KINDS = ("patch", "train")
_PLAIN = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+$")
_VERSION = re.compile(r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([0-9]+\.[0-9]+\.[0-9]+)\"",
                      re.M | re.S)


class SetError(Exception):
    pass


def tree_version(root: Path) -> str:
    m = _VERSION.search((root / "Cargo.toml").read_text(encoding="utf-8"))
    if not m:
        raise SetError("Cargo.toml carries no [workspace.package] version")
    return m.group(1)


def check_set(data: dict) -> list[str]:
    """Why a set file is malformed (empty: well-formed)."""
    errors = []
    if data.get("schema") != 1:
        errors.append(f"schema {data.get('schema')!r} is not 1")
    version = data.get("version")
    versions = data.get("versions")
    if not isinstance(versions, dict):
        return errors + ["`versions` is not a table of artifact → version"]
    unknown = sorted(set(versions) - set(ARTIFACTS))
    missing = [a for a in ARTIFACTS if a not in versions]
    if unknown:
        errors.append(f"unknown artifact(s) {', '.join(unknown)}")
    if missing:
        errors.append(f"no version for {', '.join(missing)}")
    kind = data.get("kind", "patch")
    if kind not in KINDS:
        errors.append(f"kind {kind!r} is none of {', '.join(KINDS)}")
    if not any(v == version for v in versions.values()):
        errors.append(f"no artifact is at {version}: a release builds at least one")
    if kind == "train":
        kept = {a: v for a, v in versions.items() if v != version}
        if not kept:
            errors.append("a train's set file that leaves nothing out is no set: drop the file")
        for a, v in sorted(kept.items()):
            if not (isinstance(v, str) and _PLAIN.match(v) and _key_of(v) < _key_of(version)):
                errors.append(f"{a} is left out at {v!r}, not a version below the train's {version}: "
                              "a left-out app keeps an earlier version's release")
    return errors


def _key_of(version) -> tuple[int, ...]:
    """A plain X.Y.Z as a sortable key; (-1,) for anything else."""
    return tuple(int(p) for p in version.split(".")) if isinstance(version, str) and _PLAIN.match(version) else (-1,)


def versions(root: Path) -> dict[str, str]:
    """{artifact: version} at this tree: the set file's when it is this version's, else
    every artifact at the tree's version. A malformed file of this version refuses."""
    version = tree_version(root)
    path = root / SET_FILE
    if path.is_file():
        data = json.loads(path.read_text(encoding="utf-8"))
        if data.get("version") == version:
            errors = check_set(data)
            if errors:
                raise SetError(f"{SET_FILE}: " + "; ".join(errors))
            return {a: data["versions"][a] for a in ARTIFACTS}
    return {a: version for a in ARTIFACTS}


def built(root: Path) -> list[str]:
    """The artifacts this tree's version builds, in `ARTIFACTS` order."""
    version = tree_version(root)
    at = versions(root)
    return [a for a in ARTIFACTS if at[a] == version]


def _key(artifact: str) -> str:
    """An artifact's output name: `-` read as `_`, so an `if:` reads it with a dot."""
    return artifact.replace("-", "_")


def outputs(root: Path) -> list[str]:
    """The `$GITHUB_OUTPUT` lines: one per artifact (`linux_packages=true`), one per group."""
    got = set(built(root))
    lines = [f"{_key(a)}={'true' if a in got else 'false'}" for a in ARTIFACTS]
    lines += [f"{g}={'true' if got & set(members) else 'false'}" for g, members in GROUPS.items()]
    lines.append(f"built={','.join(a for a in ARTIFACTS if a in got)}")
    # A patch release: its body is the fixed form `fauna-publish tag` wrote, which lists
    # fields only, so the publisher generates no change list (patch-release.md § The owner's
    # part, *The fixed form*).
    lines.append(f"patch={'true' if is_patch(root) else 'false'}")
    return lines


def is_patch(root: Path) -> bool:
    """The tree's version is a patch release: its set file is of this version and is a patch
    release's (no `kind`, or `"patch"`) — a train's leave-out is no patch release."""
    path = root / SET_FILE
    if not path.is_file():
        return False
    data = json.loads(path.read_text(encoding="utf-8"))
    return data.get("version") == tree_version(root) and data.get("kind", "patch") == "patch"


def main(argv: list[str]) -> int:
    args = argv[1:]
    of = None
    if "--version-of" in args:
        i = args.index("--version-of")
        if i + 1 >= len(args):
            print("usage: release-set.py [<root>] [--version-of <artifact>]", file=sys.stderr)
            return 2
        of = args[i + 1]
        del args[i:i + 2]
    root = Path(args[0]) if args else Path(__file__).resolve().parents[1]
    try:
        if of is not None:
            if of not in ARTIFACTS:
                raise SetError(f"{of!r} is no release artifact ({', '.join(ARTIFACTS)})")
            print(versions(root)[of])
            return 0
        for line in outputs(root):
            print(line)
    except (SetError, OSError, json.JSONDecodeError) as e:
        print(f"release-set: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
