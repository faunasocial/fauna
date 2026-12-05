#!/usr/bin/env -S uv run --quiet
# /// script
# requires-python = ">=3.10"
# dependencies = ["pyyaml"]
# ///
"""The presentation-field lint over ui.yaml (`docs/goal/ui/README.md`
§ Placement, cost and explanation → *The ui.yaml fields*, which owns what each
field means; § Offer only what is possible, rules 2 and 6).

ui.yaml carries five fields for the presentation answer:

* on an ``elements:`` registry row —
  ``possibility`` (the shared-Rust predicate the element's answer comes from,
  written ``<crate>::<path>::<fn>``, or ``always``; the offline gate is folded
  into every element by its wire kind and is never named here),
  ``kind`` (``premise``, ``trigger``, ``selection``, ``feedback``, ``content``,
  ``explanation``) and
  ``shown_when`` (the id of the switch that governs a hidden element, on the
  same node as it, or a key of the top-level ``relevance_conditions:``);
* on a page, a sub-page or an onboarding stage — ``placement:``, a map from an
  element id or a component name (or ``"*"`` for everything on the node) to
  ``{tier, surface}``. A sub-page without an entry for an id takes its page's.

Arms (each a ``--report`` name; all run by default):

* ``schema`` — every value present is well formed and resolves: the predicate
  is a ``pub fn`` of that crate under ``libs/``, the switch exists, a placement
  key is on its node, the surface fits the tier (a `settings`-tier surface names a
  Settings sub-page). Strict on every node.
* ``alleys`` — an interactive element (``INTERACTIVE_TYPES``) with no
  ``possibility``: the blind alley the static half of § Offer only what is
  possible exists to refuse (the calendar's *add event* with no calendar).
* ``kind`` — a display element (``DISPLAY_TYPES``) with no ``kind``.
* ``placement`` — an element its node places nowhere.
* ``explain`` — the explain component (rule 8): a page, sub-page or onboarding
  stage's ``explain:`` list names the elements whose explanation sits behind an
  explain control. Each must be an id on that node, and one node holds at most
  ``EXPLAIN_CAP`` of them: a fourth is refused, because a view over the cap needs
  rewording, not more explain controls. Each node is its own view.
* ``conformance`` — each app's ``ui-actual-<app>.yaml`` against the
  ``shown_when`` declarations. A snapshot node (a page, its sub-pages, an
  onboarding stage) that lists a governed element in any of its present-element
  lists (``PRESENT_KEYS``) must say how that app treats it, in a ``shown_when:``
  map on the node or on its page: the governing switch or condition id (the
  app hides it the same way ui.yaml does) or ``painted`` (the app still paints
  it whatever the switch: a declared parity gap, listed by ``hidden``). Listing
  a governed element with no entry is the claim that the app paints it
  unconditionally and is refused; so is an entry naming another switch, an
  entry for an element ui.yaml governs by nothing, and an entry for an element
  the node does not list.
* ``hidden`` — never refuses; lists every ``shown_when``-governed element by
  page and switch, and each app's conformance to it (the static half of the
  hide rule; its walk invariant is the tui walk's).
* ``strings`` — the string half of ``kind``: every string of
  ``i18n/strings/en.yaml`` has a line in ``i18n/string-kinds.yaml`` naming one
  of the six kinds, and every line there names a string. It reads no ui.yaml
  and prints the count per kind.

The three completeness arms (``alleys``, ``kind``, ``placement``) hold every
page and onboarding stage.

Exit 0 clean, 1 refused. Parse-only, libyaml's CSafeLoader: cheap merge tier.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

import yaml

_YAML_LOADER = getattr(yaml, "CSafeLoader", yaml.SafeLoader)

ROOT = Path(__file__).resolve().parent.parent
UI_YAML = ROOT / "tests" / "e2e-unified" / "ui.yaml"
LIBS = ROOT / "libs"
STRINGS = ROOT / "i18n" / "strings" / "en.yaml"
STRING_KINDS = ROOT / "i18n" / "string-kinds.yaml"

KINDS = frozenset({"premise", "trigger", "selection", "feedback", "content", "explanation"})
TIERS = frozenset({"first", "back", "settings"})
#: Each surface of the first two tiers and the tier it sits in (README.md
#: § Placement, cost and explanation → *The ui.yaml fields*). A `settings`-tier
#: element's surface is instead the key of the Settings sub-page it becomes a
#: row of: a ui.yaml page, or a sub-page of `settings`.
SURFACES = {
    "nav-bar": "first",
    "page": "first",
    "overflow": "back",
    "disclosure": "back",
}
#: The layout classes a per-class tier may name (the ratified reflow decision's
#: four; README.md § The presentation answer's `LayoutClass`), plus `default`.
LAYOUT_CLASSES = frozenset({"compact", "medium", "expanded", "large"})
#: Registry types a person acts on: each needs a possibility source.
INTERACTIVE_TYPES = frozenset({"button", "text_input", "input", "select", "toggle", "checkbox", "radio"})
#: Registry types a person reads: each needs a kind.
DISPLAY_TYPES = frozenset({"text", "view", "image", "label", "container"})
#: Types a `shown_when` switch may have.
SWITCH_TYPES = frozenset({"toggle", "checkbox", "radio", "select"})

ALWAYS = "always"
_PREDICATE = re.compile(r"^(fauna_[a-z0-9_]+)(::[A-Za-z_][A-Za-z0-9_]*)+$")
#: A `pub fn` (or `pub(crate)`, `pub const fn`, …) declaration, capturing its name.
_PUB_FN = re.compile(r"\bpub(?:\([a-z]+\))?\s+(?:const\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\b")

ARMS = ("schema", "alleys", "kind", "placement", "explain", "conformance", "hidden", "strings")
#: The explain component's cap per view (docs/goal/ui/README.md § Placement, cost and
#: explanation, rule 8): over it, the view needs rewording, not more explain controls.
EXPLAIN_CAP = 3

#: The seven ui.yaml apps, each with a ``ui-actual-<app>.yaml`` snapshot.
APPS = ("tui", "web", "linux", "windows", "macos", "ios", "android")
UI_ACTUAL_DIR = ROOT / "tests" / "e2e-unified"
#: Snapshot keys whose ids the app paints (in some state). The absent-id keys
#: (``missing``, ``not_implemented``, …) are deliberately not here: an app that
#: does not paint a governed element at all is a parity gap, ui-actual-lint's.
PRESENT_KEYS = (
    "elements", "optional_elements", "elements_optional", "conditional",
    "optional_present", "indexed_elements", "list_item_elements",
)
#: The ``shown_when`` value a snapshot writes while its app still paints a
#: governed element unconditionally (a declared gap, never a silent one).
PAINTED = "painted"


class Node:
    """A page, sub-page or onboarding stage: its own ids, components, placement."""

    def __init__(self, name: str, raw: dict, components: dict, parent: "Node | None" = None):
        self.name = name
        self.raw = raw
        self.parent = parent
        self.placement = raw.get("placement") or {}
        self.explain = raw.get("explain") or []
        self.own_ids: list[str] = []
        for key in ("elements", "optional_elements"):
            self.own_ids += [i for i in raw.get(key) or [] if isinstance(i, str)]
        for ids in (raw.get("platform_elements") or {}).values():
            self.own_ids += [i for i in ids or [] if isinstance(i, str)]
        self.components = [c for c in raw.get("components") or [] if isinstance(c, str)]
        # (id, component it came through or None)
        self.ids: list[tuple[str, str | None]] = [(i, None) for i in self.own_ids]
        for c in self.components:
            for i in _component_ids(components.get(c) or {}, components, set()):
                self.ids.append((i, c))
        self.children = [
            Node(f"{name}/{sub}", spec, components, self)
            for sub, spec in (raw.get("sub_pages") or {}).items()
            if isinstance(spec, dict)
        ]

    def resolve(self, element: str, component: str | None):
        """The placement entry for `element`, its own node first, then its page's."""
        node: Node | None = self
        while node is not None:
            for key in (element, component, "*"):
                if key is not None and key in node.placement:
                    return node.placement[key]
            node = node.parent
        return None

    def walk(self):
        yield self
        for child in self.children:
            yield from child.walk()


def _component_ids(spec: dict, components: dict, seen: set) -> list[str]:
    out: list[str] = []
    for key in ("elements", "optional_elements"):
        out += [i for i in spec.get(key) or [] if isinstance(i, str)]
    for ids in (spec.get("platform_elements") or {}).values():
        out += [i for i in ids or [] if isinstance(i, str)]
    for c in spec.get("components") or []:
        if isinstance(c, str) and c not in seen and c in components:
            seen.add(c)
            out += _component_ids(components[c], components, seen)
    return out


class SnapshotNode:
    """A page, sub-page or onboarding stage of one ``ui-actual-<app>.yaml``."""

    def __init__(self, name: str, raw: dict, parent: "SnapshotNode | None" = None):
        self.name = name
        self.parent = parent
        sw = raw.get("shown_when")
        self.shown_when: dict = sw if isinstance(sw, dict) else {}
        self.malformed = sw is not None and not isinstance(sw, dict)
        self.listed: set[str] = set()
        for key in PRESENT_KEYS:
            self.listed |= _str_ids(raw.get(key))
        platform = raw.get("platform_elements")
        for ids in platform.values() if isinstance(platform, dict) else ():
            self.listed |= _str_ids(ids)
        subs = raw.get("sub_pages")
        self.children = [
            SnapshotNode(f"{name}/{sub}", spec, self)
            for sub, spec in (subs.items() if isinstance(subs, dict) else ())
            if isinstance(spec, dict)
        ]

    def resolve(self, element: str):
        """This app's `shown_when` value for `element`: its own node first, then its page's."""
        node: SnapshotNode | None = self
        while node is not None:
            if element in node.shown_when:
                return node.shown_when[element]
            node = node.parent
        return None

    def walk(self):
        yield self
        for child in self.children:
            yield from child.walk()


def _str_ids(value) -> set[str]:
    return {i for i in value if isinstance(i, str)} if isinstance(value, list) else set()


def load_snapshots(directory: Path = UI_ACTUAL_DIR) -> dict[str, dict]:
    """Every app's parsed ``ui-actual-<app>.yaml`` that exists, by app."""
    out = {}
    for app in APPS:
        path = directory / f"ui-actual-{app}.yaml"
        if path.is_file():
            with path.open(encoding="utf-8") as fh:
                out[app] = yaml.load(fh, Loader=_YAML_LOADER) or {}
    return out


class Lint:
    def __init__(
        self,
        ui: dict,
        libs: Path = LIBS,
        snapshots: dict[str, dict] | None = None,
    ):
        self.ui = ui
        self.libs = libs
        self.registry: dict = ui.get("elements") or {}
        self.components: dict = ui.get("components") or {}
        self.conditions: dict = ui.get("relevance_conditions") or {}
        #: Where a settings-tier element can become a row: a page, or a sub-page of `settings`.
        pages = ui.get("pages") or {}
        self.settings_pages = set(pages) | set((pages.get("settings") or {}).get("sub_pages") or {})
        self.tops: list[Node] = []
        for section in ("pages", "onboarding"):
            for name, spec in (ui.get(section) or {}).items():
                if isinstance(spec, dict):
                    self.tops.append(Node(name, spec, self.components))
        self.snapshots = snapshots or {}
        self.findings: dict[str, list[str]] = {arm: [] for arm in ARMS}
        self._crate_fns_cache: dict[str, frozenset[str] | None] = {}

    # ── helpers ──
    def row(self, element: str) -> dict:
        r = self.registry.get(element)
        return r if isinstance(r, dict) else {}

    def _crate_fns(self, crate: str) -> frozenset[str] | None:
        """Every `pub fn` name in the crate's sources, scanned ONCE per crate.

        One regex per predicate over the whole crate's text cost 1.6 s of the
        gate's 2.3 s on Linux (337 searches); one `findall` per crate and a set
        lookup per predicate is the same question at a fraction of that."""
        if crate not in self._crate_fns_cache:
            src = self.libs / crate.replace("_", "-") / "src"
            if not src.is_dir():
                self._crate_fns_cache[crate] = None
            else:
                text = "\n".join(
                    p.read_text(encoding="utf-8", errors="replace") for p in sorted(src.rglob("*.rs"))
                )
                self._crate_fns_cache[crate] = frozenset(_PUB_FN.findall(text))
        return self._crate_fns_cache[crate]

    def predicate_problem(self, value) -> str | None:
        if value == ALWAYS:
            return None
        if not isinstance(value, str) or not _PREDICATE.match(value):
            return f"is {value!r}: write `always` or a shared-Rust path `fauna_<crate>::…::<fn>`"
        crate, fn = value.split("::")[0], value.split("::")[-1]
        fns = self._crate_fns(crate)
        if fns is None:
            return f"names crate `{crate}`, which is no crate under libs/ (a predicate lives in shared Rust)"
        if fn not in fns:
            return f"names `{fn}`, which is no `pub fn` of crate `{crate}`"
        return None

    # ── the arms ──
    def check_registry(self) -> None:
        for element, raw in self.registry.items():
            if not isinstance(raw, dict):
                continue
            if "possibility" in raw:
                problem = self.predicate_problem(raw["possibility"])
                if problem:
                    self.findings["schema"].append(f"elements.{element}.possibility {problem}")
            if "kind" in raw and raw["kind"] not in KINDS:
                self.findings["schema"].append(
                    f"elements.{element}.kind is {raw['kind']!r}: one of {', '.join(sorted(KINDS))}"
                )
            if "shown_when" in raw:
                sw = raw["shown_when"]
                if sw in self.conditions:
                    continue
                if not isinstance(sw, str) or sw not in self.registry:
                    self.findings["schema"].append(
                        f"elements.{element}.shown_when is {sw!r}: neither a registry id nor a "
                        "key of relevance_conditions"
                    )
                elif self.row(sw).get("type") not in SWITCH_TYPES:
                    self.findings["schema"].append(
                        f"elements.{element}.shown_when names `{sw}`, a "
                        f"{self.row(sw).get('type')!r}, not a switch ({', '.join(sorted(SWITCH_TYPES))})"
                    )

    def check_placement_schema(self, node: Node) -> None:
        known = {i for i, _ in node.ids} | set(node.components)
        for key, entry in node.placement.items():
            where = f"{node.name}.placement.{key}"
            if key != "*" and key not in known:
                self.findings["schema"].append(f"{where}: `{key}` is no element or component of this node")
            if not isinstance(entry, dict):
                self.findings["schema"].append(f"{where}: write {{tier, surface}}")
                continue
            tier, surface = entry.get("tier"), entry.get("surface")
            tiers = [tier]
            if isinstance(tier, dict):
                bad = set(tier) - LAYOUT_CLASSES - {"default"}
                if bad:
                    self.findings["schema"].append(
                        f"{where}.tier names layout class(es) {sorted(bad)}; "
                        + f"known: {', '.join(sorted(LAYOUT_CLASSES))} and default"
                    )
                tiers = list(tier.values())
            for t in tiers:
                if t not in TIERS:
                    self.findings["schema"].append(f"{where}.tier is {t!r}: one of {', '.join(sorted(TIERS))}")
            if surface in SURFACES:
                fits = SURFACES[surface]
            elif surface in self.settings_pages:
                fits = "settings"
            else:
                self.findings["schema"].append(
                    f"{where}.surface is {surface!r}: one of {', '.join(sorted(SURFACES))}, "
                    "or the key of a Settings sub-page"
                )
                continue
            wrong = sorted({t for t in tiers if t in TIERS and t != fits})
            if wrong:
                self.findings["schema"].append(
                    f"{where}: surface `{surface}` sits in tier `{fits}`, not `{'`, `'.join(wrong)}`"
                )

    def check_shown_when_locality(self, node: Node) -> None:
        ids = {i for i, _ in node.ids}
        for element in ids:
            sw = self.row(element).get("shown_when")
            if isinstance(sw, str) and sw in self.registry and sw not in self.conditions:
                top = node
                while top.parent is not None:
                    top = top.parent
                page_ids = {i for n in top.walk() for i, _ in n.ids}
                if sw not in page_ids:
                    self.findings["schema"].append(
                        f"{node.name}: `{element}` is shown when `{sw}`, which is not on this page "
                        "(a governing switch sits on the same surface)"
                    )
                self.findings["hidden"].append(f"{top.name}: {element} — shown when {sw}")
            elif isinstance(sw, str) and sw in self.conditions:
                self.findings["hidden"].append(f"{node.name}: {element} — shown when condition {sw}")

    def governed(self) -> dict[str, str]:
        """Every governed element and the switch or condition id governing it."""
        return {
            element: raw["shown_when"]
            for element, raw in self.registry.items()
            if isinstance(raw, dict) and isinstance(raw.get("shown_when"), str)
        }

    def check_conformance(self) -> None:
        governed = self.governed()
        out = self.findings["conformance"]
        for app, snap in sorted(self.snapshots.items()):
            file = f"ui-actual-{app}.yaml"
            for section in ("pages", "onboarding"):
                for name, raw in (snap.get(section) or {}).items():
                    if not isinstance(raw, dict):
                        continue
                    for node in SnapshotNode(name, raw).walk():
                        self._conform_node(app, f"{file} {section}.{node.name}", node, governed, out)

    def _conform_node(self, app: str, where: str, node: SnapshotNode, governed: dict, out: list) -> None:
        if node.malformed:
            out.append(f"{where}.shown_when: write a map from element id to its switch, or `{PAINTED}`")
        subtree = {i for n in node.walk() for i in n.listed}
        for element in node.shown_when:
            if element not in governed:
                out.append(
                    f"{where}.shown_when.{element}: ui.yaml governs `{element}` by nothing "
                    "(no shown_when on its registry row)"
                )
            elif element not in subtree:
                out.append(f"{where}.shown_when.{element}: the node lists no `{element}`")
        for element in sorted(node.listed & governed.keys()):
            sw = governed[element]
            value = node.resolve(element)
            if value is None:
                out.append(
                    f"{where}: lists `{element}`, which ui.yaml shows only when `{sw}`, with no "
                    f"shown_when entry — the claim that {app} paints it unconditionally. Write "
                    f"`shown_when: {{{element}: {sw}}}` once {app} hides it, or "
                    f"`{{{element}: {PAINTED}}}` while it still paints it"
                )
            elif value == sw:
                self.findings["hidden"].append(f"{app} {node.name}: {element} — hidden until {sw}")
            elif value == PAINTED:
                self.findings["hidden"].append(
                    f"{app} {node.name}: {element} — still painted whatever {sw} (gap)"
                )
            else:
                out.append(
                    f"{where}: `{element}` is shown when {value!r} here, but ui.yaml shows it "
                    f"only when `{sw}`"
                )

    def completeness(self, top: Node) -> dict[str, list[str]]:
        out: dict[str, list[str]] = {"alleys": [], "kind": [], "placement": []}
        for node in top.walk():
            for element, component in node.ids:
                raw = self.row(element)
                typ = raw.get("type")
                via = f" (via {component})" if component else ""
                if typ in INTERACTIVE_TYPES and "possibility" not in raw:
                    out["alleys"].append(
                        f"{node.name}: `{element}` ({typ}){via} names no possibility source — "
                        "its shared-Rust predicate, or `always`"
                    )
                if typ in DISPLAY_TYPES and "kind" not in raw:
                    out["kind"].append(f"{node.name}: `{element}` ({typ}){via} has no kind")
                if node.resolve(element, component) is None:
                    out["placement"].append(f"{node.name}: `{element}`{via} is placed nowhere")
        for arm in out:
            out[arm] = sorted(set(out[arm]))
        return out

    def check_explain(self, node: Node) -> None:
        """The ``explain`` arm on one view: every entry on the node, at most the cap."""
        out = self.findings["explain"]
        if not isinstance(node.explain, list):
            out.append(f"{node.name}: `explain:` must be a list of element ids")
            return
        on_node = {element for element, _ in node.ids}
        for element in node.explain:
            if element not in on_node:
                out.append(f"{node.name}: `{element}` is explained here but is not on this view")
        if len(node.explain) > EXPLAIN_CAP:
            out.append(
                f"{node.name}: {len(node.explain)} explain controls in one view, over the cap of "
                f"{EXPLAIN_CAP} — reword the view rather than add explain controls"
            )

    def run(self) -> None:
        self.check_registry()
        for top in self.tops:
            for node in top.walk():
                self.check_placement_schema(node)
                self.check_explain(node)
            self.check_shown_when_locality(top)
            for arm, items in self.completeness(top).items():
                self.findings[arm] += items
        self.check_conformance()
        self.findings["hidden"] = sorted(set(self.findings["hidden"]))


class _TextLoader(_YAML_LOADER):
    """en.yaml's own reading (i18n/generator/generate.py): yes/no stay text."""


_TextLoader.add_constructor("tag:yaml.org,2002:bool", lambda loader, node: loader.construct_scalar(node))


def _string_keys(tree: dict, prefix: str = "") -> list[str]:
    keys: list[str] = []
    for key, value in tree.items():
        full = f"{prefix}.{key}" if prefix else str(key)
        keys += _string_keys(value, full) if isinstance(value, dict) else [full]
    return keys


def string_kind_findings(strings_text: str, kinds_text: str) -> tuple[list[str], dict[str, int]]:
    """The ``strings`` arm: refusals, and the count of strings per kind."""
    strings = _string_keys(yaml.load(strings_text, Loader=_TextLoader) or {})
    kinds = yaml.load(kinds_text, Loader=_TextLoader) or {}
    out: list[str] = []
    if not isinstance(kinds, dict) or any(isinstance(v, dict) for v in kinds.values()):
        return ["i18n/string-kinds.yaml must be one flat map of dotted key to kind"], {}
    counts = {kind: 0 for kind in sorted(KINDS)}
    for key in strings:
        kind = kinds.get(key)
        if kind is None:
            out.append(f"`{key}` has no kind: add `{key}: <kind>` to i18n/string-kinds.yaml")
        elif kind not in KINDS:
            out.append(f"`{key}` has kind {kind!r}: one of {', '.join(sorted(KINDS))}")
        else:
            counts[kind] += 1
    for key in sorted(set(kinds) - set(strings)):
        out.append(f"i18n/string-kinds.yaml names `{key}`, which is no string of en.yaml")
    return out, counts


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--report", action="append", choices=ARMS,
                    help="print only these arms (repeatable); default every arm")
    ap.add_argument("--ui", type=Path, default=UI_YAML, help=argparse.SUPPRESS)
    ap.add_argument("--strings", type=Path, default=STRINGS, help=argparse.SUPPRESS)
    ap.add_argument("--string-kinds", type=Path, default=STRING_KINDS, help=argparse.SUPPRESS)
    args = ap.parse_args(argv)
    arms = args.report or list(ARMS)
    findings: dict[str, list[str]] = {}
    if any(arm != "strings" for arm in arms):
        with args.ui.open(encoding="utf-8") as fh:
            ui = yaml.load(fh, Loader=_YAML_LOADER)
        lint = Lint(ui, snapshots=load_snapshots(args.ui.parent))
        lint.run()
        findings = lint.findings
    counts: dict[str, int] = {}
    if "strings" in arms:
        findings["strings"], counts = string_kind_findings(
            args.strings.read_text(encoding="utf-8"), args.string_kinds.read_text(encoding="utf-8")
        )
    refused = 0
    for arm in arms:
        items = findings[arm]
        if arm == "strings":
            print(f"strings: {len(items)} finding(s); kinds: "
                  + ", ".join(f"{kind} {n}" for kind, n in counts.items()))
            for item in items:
                print(f"  {item}")
            refused += len(items)
            continue
        if arm == "hidden":
            print(f"hidden: {len(items)} element(s) governed by shown_when")
            for item in items:
                print(f"  {item}")
            continue
        print(f"{arm}: {len(items)} finding(s)")
        for item in items:
            print(f"  {item}")
        refused += len(items)
    if refused:
        print("ui-presentation-lint: REFUSED — see docs/goal/ui/README.md § Placement, cost and "
              "explanation → The ui.yaml fields", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
