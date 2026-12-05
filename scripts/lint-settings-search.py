#!/usr/bin/env -S uv run --quiet
# /// script
# requires-python = ">=3.10"
# dependencies = ["pyyaml"]
# ///
"""Lint: every settings-tier control is findable by Settings search.

Settings search is the home of the long tail (docs/goal/ui/README.md
§ Placement, cost and explanation, rule 9): it finds every settings-tier
element by label and by the words of its explanation. Its index is one data
file, libs/fauna-client-settings-search/src/index.txt, which every app's search
reads. This lint holds ui.yaml to it, so a control placed in Settings without
an index line is a red here rather than a setting nobody can find:

  1. every Settings sub-page — a ui.yaml page listing `settings-nav-back` — has
     a `page` line;
  2. every interactive element (lint-ui-presentation's `INTERACTIVE_TYPES`) a
     page lists, directly or through one of its components, whose `placement`
     resolves to tier `settings` has a `setting` or a `within` line on that
     page. The tier is resolved as `lint-ui-presentation.py::Node.resolve` does
     (the element, its component or `"*"`, on the node and then its page); a
     per-layout-class tier counts when any class names `settings`. A display
     element is owed no line: it is what a hit's label and explanation are made
     of, not a place search goes to;
  3. every index line names a ui.yaml page, and its element is a registered id
     the page lists (directly or through one of its components);
  4. every `setting` element the Apple apps paint takes the focus a result owes
     it (docs/goal/ui/settings.md § Layout & flow item 0): a Swift file under
     apps/fauna-apple (generated code and tests aside) that names the element's
     `Ids.<name>` constant (from FaunaKit's generated UiIds.swift) also carries
     `.settingsSearchTarget(Ids.<name>` — the FaunaKit modifier that lands the
     owed focus. An element no Apple file names is owed nothing here;
  5. the same on android: a Kotlin file under apps/fauna-android/app/src (the
     `test`, `androidTest` and `generated` trees aside) that names a `setting`
     element's `Ids.<NAME>` constant (from the generated UiIds.kt) also carries
     `.settingsSearchTarget(Ids.<NAME>` — the modifier in SettingsSearch.kt.

Usage: uv run scripts/lint-settings-search.py [--ui-yaml PATH] [--index PATH]
Exit 0 clean, 1 with findings.
"""

from __future__ import annotations

import argparse
import importlib.util
import re
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent
UI_YAML = ROOT / "tests/e2e-unified/ui.yaml"
INDEX = ROOT / "libs/fauna-client-settings-search/src/index.txt"
LIST_KEYS = ("elements", "optional_elements", "platform_elements")
APPLE = ROOT / "apps/fauna-apple"
APPLE_IDS = APPLE / "FaunaKit/Sources/FaunaKit/Generated/UiIds.swift"
# Path parts whose Swift is not a painted view: generated code, tests, build output.
APPLE_SKIP = {"Generated", "generated", "Tests", ".build", "build", "DerivedData"}
ANDROID = ROOT / "apps/fauna-android/app/src"
ANDROID_IDS = ANDROID / "main/kotlin/social/fauna/generated/UiIds.kt"
# Android source sets / dirs that are not a painted view: tests and generated code.
ANDROID_SKIP = {"test", "androidTest", "generated"}


def _presentation():
    """lint-ui-presentation.py, for its `Node` (the placement resolver) and types."""
    spec = importlib.util.spec_from_file_location(
        "lint_ui_presentation", ROOT / "scripts" / "lint-ui-presentation.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


_P = _presentation()


def is_settings_tier(entry) -> bool:
    """A resolved placement entry puts its element in tier `settings`."""
    if not isinstance(entry, dict):
        return False
    tier = entry.get("tier")
    tiers = tier.values() if isinstance(tier, dict) else [tier]
    return "settings" in tiers


def _ids(node) -> list[str]:
    """The ids an element list holds (plain strings, or one-key mappings)."""
    out: list[str] = []
    if isinstance(node, dict):
        for value in node.values():
            out += _ids(value)
    elif isinstance(node, list):
        for item in node:
            if isinstance(item, str):
                out.append(item)
            elif isinstance(item, dict) and item:
                out.append(next(iter(item)))
    return out


def page_ids(page: dict) -> list[str]:
    out: list[str] = []
    for key in LIST_KEYS:
        out += _ids(page.get(key) or [])
    return out


def read_index(path: Path) -> list[dict]:
    entries = []
    for n, raw in enumerate(path.read_text().splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        cols = line.split()
        if len(cols) != 6:
            raise SystemExit(f"{path}:{n}: expected six columns")
        kind, nav, page, element, label, explanation = cols
        entries.append({"line": n, "kind": kind, "nav": nav, "page": page,
                        "element": None if element == "-" else element,
                        "file": path.name})
    return entries


def lint(ui: dict, entries: list[dict]) -> list[str]:
    pages = ui.get("pages") or {}
    registry = ui.get("elements") or {}
    components = ui.get("components") or {}
    findings: list[str] = []

    indexed_pages = {e["page"] for e in entries if e["kind"] == "page"}
    covered = {(e["page"], e["element"]) for e in entries if e["kind"] in ("setting", "within")}

    def reachable(page_key: str) -> set[str]:
        page = pages.get(page_key) or {}
        ids = set(page_ids(page))
        for comp in _ids(page.get("components") or []):
            ids |= set(page_ids(components.get(comp) or {}))
        return ids

    sub_pages = [k for k, p in pages.items()
                 if isinstance(p, dict) and "settings-nav-back" in page_ids(p)]
    for key in sub_pages:
        if key not in indexed_pages:
            findings.append(f"Settings sub-page `{key}` has no `page` line in the search index")

    for key, page in pages.items():
        if not isinstance(page, dict):
            continue
        node = _P.Node(key, page, components)
        seen: set[str] = set()
        for element, component in node.ids:
            spec = registry.get(element)
            if element in seen or not isinstance(spec, dict):
                continue
            seen.add(element)
            if spec.get("type") not in _P.INTERACTIVE_TYPES:
                continue
            if not is_settings_tier(node.resolve(element, component)):
                continue
            if (key, element) not in covered:
                findings.append(
                    f"`{element}` ({spec.get('type')}) on page `{key}` is settings-tier and has "
                    "no search index line: add a `setting` line (findable) or a `within` line "
                    "(reached through a flow or a row), or move its `placement` off tier `settings`")

    for e in entries:
        where = f"{e.get('file', 'index.txt')}:{e['line']}"
        if e["page"] not in pages:
            findings.append(f"{where}: page `{e['page']}` is not a ui.yaml page")
            continue
        if e["element"] is None:
            continue
        if e["element"] not in registry:
            findings.append(f"{where}: `{e['element']}` is not a registered ui.yaml element")
        elif e["element"] not in reachable(e["page"]):
            findings.append(f"{where}: `{e['element']}` is not listed on page `{e['page']}`")
    return findings


def apple_constants(ui_ids_swift: str) -> dict[str, str]:
    """element id → its FaunaKit `Ids.<name>` constant, from UiIds.swift."""
    return {m.group(2): m.group(1)
            for m in re.finditer(r'static let (\w+) = "([^"]+)"', ui_ids_swift)}


def apple_sources(root: Path = APPLE) -> dict[str, str]:
    """The hand-written Swift the Apple apps paint from: path → text."""
    out: dict[str, str] = {}
    for path in sorted(root.rglob("*.swift")):
        rel = path.relative_to(root).as_posix()
        if any(part in APPLE_SKIP for part in rel.split("/")):
            continue
        out[rel] = path.read_text()
    return out


def lint_apple(entries: list[dict], constants: dict[str, str],
               sources: dict[str, str]) -> list[str]:
    """Rule 4: an Apple file naming a `setting` element carries its target."""
    findings: list[str] = []
    for e in entries:
        if e["kind"] != "setting" or e["element"] is None:
            continue
        name = constants.get(e["element"])
        if name is None:
            continue
        uses = re.compile(r"\bIds\." + re.escape(name) + r"\b")
        target = f".settingsSearchTarget(Ids.{name}"
        for rel, text in sources.items():
            if uses.search(text) and target not in text:
                findings.append(
                    f"apps/fauna-apple/{rel}: paints `{e['element']}` (a `setting` line, "
                    f"{e.get('file', 'index.txt')}:{e['line']}) with no `{target})`: a search result opening it "
                    "could not land the focus on it — add the modifier beside its "
                    "`.accessibilityIdentifier`, inside its `.faunaPossible`")
    return findings


def android_constants(ui_ids_kt: str) -> dict[str, str]:
    """element id → its android `Ids.<NAME>` constant, from the generated UiIds.kt."""
    return {m.group(2): m.group(1)
            for m in re.finditer(r'const val (\w+)\s*=\s*"([^"]+)"', ui_ids_kt)}


def android_sources(root: Path = ANDROID) -> dict[str, str]:
    """The hand-written Kotlin the android app paints from: path → text."""
    out: dict[str, str] = {}
    for path in sorted(root.rglob("*.kt")):
        rel = path.relative_to(root).as_posix()
        if any(part in ANDROID_SKIP for part in rel.split("/")):
            continue
        out[rel] = path.read_text()
    return out


def lint_android(entries: list[dict], constants: dict[str, str],
                 sources: dict[str, str]) -> list[str]:
    """Rule 5: an android file naming a `setting` element carries its target."""
    findings: list[str] = []
    for e in entries:
        if e["kind"] != "setting" or e["element"] is None:
            continue
        name = constants.get(e["element"])
        if name is None:
            continue
        uses = re.compile(r"\bIds\." + re.escape(name) + r"\b")
        target = re.compile(r"\.settingsSearchTarget\(\s*Ids\." + re.escape(name) + r"\b")
        for rel, text in sources.items():
            if uses.search(text) and not target.search(text):
                findings.append(
                    f"apps/fauna-android/app/src/{rel}: paints `{e['element']}` (a `setting` "
                    f"line, {e.get('file', 'index.txt')}:{e['line']}) with no `.settingsSearchTarget(Ids.{name}, "
                    "…)`: a search result opening it could not land the focus on it — add the "
                    "modifier right after its `testTag`, with the control's own enabled answer")
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--ui-yaml", type=Path, default=UI_YAML)
    parser.add_argument("--index", type=Path, default=INDEX)
    args = parser.parse_args(argv)
    ui = yaml.safe_load(args.ui_yaml.read_text())
    entries = read_index(args.index)
    # The gated-feature registry members' own lines (`index-<member>.txt`, each
    # compiled in under its member's crate feature) belong to the same index.
    for gated in sorted(args.index.parent.glob("index-*.txt")):
        entries += read_index(gated)
    findings = lint(ui, entries)
    findings += lint_apple(entries, apple_constants(APPLE_IDS.read_text()), apple_sources())
    findings += lint_android(entries, android_constants(ANDROID_IDS.read_text()),
                             android_sources())
    for f in findings:
        print(f"settings-search-lint: {f}")
    if findings:
        print(f"settings-search-lint: FAIL — {len(findings)} finding(s)")
        return 1
    print("settings-search-lint: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
