"""Read the use-case pages: `docs/use-cases/<id>.md`, front-matter for the data.

Owner of the page format and the rules a use case obeys:
`docs/goal/behavior/main-use-cases.md` § The use-case pages. This module only
reads: it splits a page's YAML front-matter from its prose and returns the
front-matter as a dict, one per page, in file-name order. The checks on what a
page says are the score tool's (main-use-cases.md § The score); the journey harness
reads the same pages through this module
(`tests/e2e-unified/helpers/use_case_walk.py`).

A page opens with a line `---`, its front-matter, and a closing `---`; what
follows is prose the tools never read. A page that cannot be read is reported,
never skipped: `load` returns the pages it read and one problem line per page
it could not.

It also holds the two readings both of its callers make of a page's
`moments` (§ Moments): the acts in order, and what ui.yaml's structure says an
act needs shown (`Structure`, § `needs` is derived — each `Need` firm or
structural, judged at the act or after it), so the score and the
journey's assertion can never derive two different lists.
"""

from __future__ import annotations

import re
from pathlib import Path
from typing import NamedTuple

import yaml

_LOADER = getattr(yaml, "CSafeLoader", yaml.SafeLoader)

PAGES = Path(__file__).resolve().parent.parent / "docs" / "use-cases"

#: Files in the directory that are not use cases.
NOT_A_PAGE = frozenset({"README.md"})


class PageError(ValueError):
    """A page whose front-matter cannot be read."""


def front_matter(text: str) -> dict:
    """The YAML front-matter of one page, as a dict."""
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        raise PageError("does not open with a `---` front-matter line")
    for end in range(1, len(lines)):
        if lines[end].strip() == "---":
            break
    else:
        raise PageError("front-matter has no closing `---` line")
    try:
        data = yaml.load("\n".join(lines[1:end]), Loader=_LOADER)
    except yaml.YAMLError as e:
        # A bracketed id inside a flow mapping must be quoted: "settings-nav-row[x]".
        raise PageError(f"front-matter is not valid YAML: {e}") from e
    if not isinstance(data, dict):
        raise PageError("front-matter is not a mapping")
    return data


def page_files(directory: Path = PAGES) -> list[Path]:
    if not directory.is_dir():
        return []
    return sorted(p for p in directory.glob("*.md") if p.name not in NOT_A_PAGE)


def load(directory: Path = PAGES) -> tuple[list[dict], list[str]]:
    """(the pages' front-matter, one problem per page that could not be read).

    A page whose `id` is not its file name is a problem too: the file name is
    how a person and a link find the use case."""
    cases: list[dict] = []
    problems: list[str] = []
    for path in page_files(directory):
        try:
            data = front_matter(path.read_text(encoding="utf-8"))
        except PageError as e:
            problems.append(f"{path.name}: {e}")
            continue
        if data.get("id") != path.stem:
            problems.append(f"{path.name}: id {data.get('id')!r} is not the file name "
                            f"{path.stem!r}")
        cases.append(data)
    return cases, problems


# ── moments (main-use-cases.md § Moments) ───────────────────────────────────

#: What a look says it is: the six kinds but premise, which is an act's
#: `needs`, and explanation, which is a property of the text, not of a moment.
LOOK_KINDS = ("trigger", "selection", "feedback", "content")
#: How long a look holds attention, and its weight in the score.
ATTENTION = {"glance": 1, "read": 2, "stay": 3}


def moments(case: dict) -> list[dict]:
    """The page's moments, in order; [] when it has none."""
    value = case.get("moments")
    return value if isinstance(value, list) else []


def acts(case: dict) -> list[str]:
    """The elements of the page's acts, in order, as written."""
    return [str(m["act"]) for m in moments(case) if isinstance(m, dict) and "act" in m]


# ── `needs` derived from ui.yaml's structure (§ `needs` is derived) ──────────

#: Element types a person reads rather than acts on.
DISPLAY_TYPES = frozenset({"text", "view", "image", "label", "container"})
#: Element types a person types into or picks from: an input needs its label.
INPUT_TYPES = frozenset({"text_input", "input", "select"})
#: A component that is a dialog, a sheet or a modal, by its name.
_SURFACE = re.compile(r"-(dialog|sheet|modal)$")
#: A component that is a form, by its name: `-form`, `-compose-bar`.
_FORM = re.compile(r"-(form|compose-bar)$")
#: A confirmation's act: `<stem>-confirm`, `-confirm-button` or `-confirm-btn`.
_CONFIRM = re.compile(r"^(?P<stem>.+-confirm)(-button|-btn)?$")
#: An input's own suffix, which its label replaces.
_INPUT_SUFFIX = re.compile(r"-(input|field|select)$")
#: Kinds of a shown element that are not a premise of an act.
_NOT_PREMISE = frozenset({"feedback", "explanation", "content", "selection", "trigger"})
#: Every page's primary error display (convention 2): a submit's feedback.
ERROR_MESSAGE = "error-message"

#: A need's strength. A FIRM need must be visible. A STRUCTURAL need must be
#: visible if the app shows it at all (its id is present, in view or not), and
#: is not wanted when it is absent: ui.yaml says which elements a form holds,
#: never when each is shown (a reply preview shows only while replying), and an
#: error shows only on a failure.
FIRM = "firm"
STRUCTURAL = "structural"
#: When a need is judged: AT the act (a premise, in the act's own frame), or
#: AFTER it (a feedback, before any navigation).
AT = "at"
AFTER = "after"


class Need(NamedTuple):
    """One element an act needs shown: its base id, how strongly, and when."""

    element: str
    strength: str = FIRM
    when: str = AT


def _base(element: str) -> str:
    return element.split("[", 1)[0]


class Structure:
    """What ui.yaml's structure says an act needs shown.

    Firm needs, read off ids, types and kinds ui.yaml already holds:

    - **a confirmation's text**: an act `<stem>-confirm[-button|-btn]` needs every
      display element `<stem>-*` (the confirm surface and its summary), so a
      confirmation's text is a premise of its button with nobody listing it;
    - **a dialog, sheet or modal**: an act among the `elements` of a component
      whose name ends `-dialog`, `-sheet` or `-modal` needs that component's
      display elements;
    - **an input's label**: an input `<stem>-input|-field|-select` needs
      `<stem>-label` where ui.yaml defines one.

    Structural needs, visible if present (`STRUCTURAL`):

    - **a form**: an act among the `elements` of a component whose name ends
      `-form` or `-compose-bar` needs that component's display elements, its
      `optional_elements` included, at the act;
    - **a submit's error**: a button among a form's `elements` needs
      `error-message` as its feedback, after the act.

    A display element counts unless its `kind` says it is not a premise
    (feedback, content, selection, trigger, explanation). Where one element is
    both a firm and a structural need of an act, the firm need wins.
    """

    def __init__(self, ui: dict):
        self.registry: dict = ui.get("elements") or {}
        self._surfaces: list[tuple[list[str], list[str]]] = []
        self._forms: list[tuple[list[str], list[str]]] = []
        for name, comp in (ui.get("components") or {}).items():
            comp = comp or {}
            if _SURFACE.search(name):
                els = self._ids(comp.get("elements"))
                self._surfaces.append((els, [e for e in els if self._premise(e)]))
            elif _FORM.search(name):
                els = self._ids(comp.get("elements"))
                shown = els + self._ids(comp.get("optional_elements"))
                self._forms.append((els, [e for e in shown if self._premise(e)]))
        self._cache: dict[str, tuple[Need, ...]] = {}

    @staticmethod
    def _ids(value) -> list[str]:
        return [_base(e) for e in value or [] if isinstance(e, str)]

    def _entry(self, element: str) -> dict:
        entry = self.registry.get(element)
        return entry if isinstance(entry, dict) else {}

    def _premise(self, element: str) -> bool:
        entry = self._entry(element)
        return entry.get("type") in DISPLAY_TYPES and entry.get("kind") not in _NOT_PREMISE

    def needs(self, act: str) -> tuple[Need, ...]:
        """What `act` needs shown, derived: the firm needs, then the
        structural ones, each as base ids in ui.yaml order."""
        act = _base(act)
        if act in self._cache:
            return self._cache[act]
        firm: list[str] = []
        m = _CONFIRM.match(act)
        if m and self._entry(act).get("type") == "button":
            prefix = m["stem"] + "-"
            firm += [e for e in self.registry
                     if e != act and e.startswith(prefix) and self._premise(e)]
        for els, premises in self._surfaces:
            if act in els:
                firm += [e for e in premises if e != act]
        if self._entry(act).get("type") in INPUT_TYPES and _INPUT_SUFFIX.search(act):
            label = _INPUT_SUFFIX.sub("", act) + "-label"
            if label in self.registry:
                firm.append(label)
        firm = list(dict.fromkeys(firm))
        structural: list[str] = []
        submit = False
        for els, premises in self._forms:
            if act in els:
                structural += [e for e in premises if e != act and e not in firm]
                submit |= self._entry(act).get("type") == "button"
        out = [Need(e) for e in firm]
        out += [Need(e, STRUCTURAL) for e in dict.fromkeys(structural)]
        if submit and ERROR_MESSAGE in self.registry:
            out.append(Need(ERROR_MESSAGE, STRUCTURAL, AFTER))
        result = tuple(out)
        self._cache[act] = result
        return result
