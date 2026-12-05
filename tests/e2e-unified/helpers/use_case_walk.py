"""`assert_use_case_walked` — a journey proves it walked its use case's moments.

Owner: `docs/goal/behavior/main-use-cases.md` § The journeys, point 3. A test
marked `@pytest.mark.use_case("<id>")` ends with
`assert_use_case_walked(driver, "<id>")`, which compares the frame record the
driver kept since the test began (`drivers/gesture_record.py`) with the use
case's moments on its page, `docs/use-cases/<id>.md` (read through
`scripts/use_case_pages.py`, the reader the score tool uses, which also derives
what an act needs from ui.yaml's structure).

The rule, in the order it is checked:

- every act on the page was performed, in order;
- between the first act and the last, every gesture is either the next act, a
  repeat on the element of the act just walked (a click that focuses a field
  before typing into it, an Enter that commits it), the form factor's way to a
  primary tab the next act names (`WAY_TO_A_TAB`: leaving a sidebar-swap
  shell, opening the More list), or a gesture the test declared inside
  `with setup_gestures(driver):`; gestures before the first act (arranging the
  world) and after the last (reading the outcome) are the test's own business;
- every element an act needs, written or derived firm, was visible in the frame
  of that act's gesture (the frame read just before it), or found by a read
  made since the gesture before it;
- every structural need of an act (a form's display element at the act, a
  submit's `error-message` after it, before any navigation) was visible there
  if the frame holds it at all: present but out of view reds, absent passes
  (the app did not show it, so it was not wanted then), and a frame that cannot
  say what is present does not check it;
- every element of a look was visible at its place in the order: in a frame or
  a read after the act before it and up to the act after it;
- a feedback look that follows an act became visible with no navigation in
  between: in a read after the act, before the next gesture of any kind, or in
  that next gesture's frame (or the closing frame, when no gesture follows).

A frame the driver could not read is UNOBSERVED, and an element is then not
proved visible by it; a read that found the element proves it. A walk whose
acts all passed but whose frames were unobserved fails only if the use case has
something to show — on a driver that publishes no frame (`visible_ids` answers
None) a moment's `needs` and looks cannot be proved, and the failure says so.

An element matches an act on its id. An act written `base[<what>]` — angle
brackets, a placeholder — matches any gesture on `base`, indexed or not; one
written `base[literal]` (`settings-nav-row[folders]`) matches that exact id, or a
gesture on the bare `base` when the driver addressed the row by index. A frame
lists base ids, so a need or a look matches on its base.

A failure names the use case, its moments, the record and where the walk broke
(convention 6: the message diagnoses itself).
"""

from __future__ import annotations

import functools
import importlib.util
import re
from dataclasses import dataclass, field
from pathlib import Path

from drivers.gesture_record import (  # noqa: F401
    entries_since_test_start,
    frame_of,
    frames_of,
    gestures_since_test_start,
    setup_gestures,
)

_ROOT = Path(__file__).resolve().parents[3]
_READER = _ROOT / "scripts" / "use_case_pages.py"
_UI_YAML = _ROOT / "tests" / "e2e-unified" / "ui.yaml"

_INDEXED = re.compile(r"^(?P<base>[^\[]+)\[(?P<what>.*)\]$")


@dataclass(frozen=True)
class Recorded:
    """One entry of the record, as the comparison reads it: a gesture (with its
    frame) or a read (with what it found)."""

    element: str
    setup: bool = False
    kind: str = "gesture"
    visible: frozenset[str] | None = None
    seen: bool | None = None
    present: frozenset[str] | None = None  # a gesture's frame: ids in view or not


@dataclass(frozen=True)
class Moment:
    """One moment of the page, as the comparison reads it: an act with every
    element it needs, or a look. `needs` are firm (written on the page, or
    derived firm): visible at the act. `if_present` are structural premises:
    visible at the act if the act's frame holds them at all. `feedback_if_present`
    are structural feedback: visible after the act, before any navigation, if
    the frame there holds them at all."""

    act: str | None = None
    needs: tuple[str, ...] = ()
    see: tuple[str, ...] = ()
    kind: str | None = None
    if_present: tuple[str, ...] = ()
    feedback_if_present: tuple[str, ...] = ()

    def label(self) -> str:
        if self.act is not None:
            out = self.act + (f" needs {list(self.needs)}" if self.needs else "")
            if self.if_present:
                out += f" needs if present {list(self.if_present)}"
            if self.feedback_if_present:
                out += f" then if present {list(self.feedback_if_present)}"
            return out
        return f"look {list(self.see)} ({self.kind})"


def _split(element: str) -> tuple[str, str | None]:
    m = _INDEXED.match(element)
    return (m["base"], m["what"]) if m else (element, None)


def _base(element: str) -> str:
    return _split(element)[0]


def step_matches(step: str, element: str) -> bool:
    s_base, s_what = _split(step)
    e_base, e_what = _split(element)
    if s_base != e_base:
        return False
    if s_what is None or (s_what.startswith("<") and s_what.endswith(">")):
        return True
    return e_what is None or e_what == s_what


# The navigation model's way to a primary tab that is not on screen: a desktop
# Settings or admin shell's uniform exit, which swaps the main sidebar back
# (settings.md / admin.md § Navigation model), and a phone's More list
# (ui.yaml `navigation.layouts`), reached from inside an opened More item by
# that item's own back (`more-back-button`) — what `helpers/nav_tab_click.py`
# walks.
WAY_TO_A_TAB = frozenset({"settings-nav-back", "admin-nav-back", "more-back-button", "more-tab"})


def _leads_to_tab(step: str, moves: list[str], i: int) -> bool:
    """Whether the next act is a primary tab and the gestures from `i` reach it
    by way-finding alone."""
    if not _split(step)[0].endswith("-tab"):
        return False
    j = i
    while j < len(moves) and moves[j] in WAY_TO_A_TAB:
        j += 1
    return j < len(moves) and step_matches(step, moves[j])


@dataclass
class _Attempt:
    walked: int
    broke_at: int | None  # index into the non-setup gestures, or None at their end
    reason: str
    at: list[int] = field(default_factory=list)  # the gesture index of each act


def _walk_from(steps: list[str], moves: list[str], start: int) -> _Attempt:
    k = 0
    i = start
    at: list[int] = []
    while i < len(moves) and k < len(steps):
        el = moves[i]
        if step_matches(steps[k], el):
            k += 1
            at.append(i)
        elif k > 0 and step_matches(steps[k - 1], el):
            pass  # a repeat on the element of the act just walked
        elif el in WAY_TO_A_TAB and _leads_to_tab(steps[k], moves, i):
            pass  # the form factor's way to the primary tab the next act names
        else:
            return _Attempt(k, i, f"undeclared gesture on {el!r} between act {k} "
                                  f"({steps[k - 1]!r}) and act {k + 1} ({steps[k]!r})", at)
        i += 1
    if k == len(steps):
        return _Attempt(k, None, "", at)
    return _Attempt(k, None, f"act {k + 1} ({steps[k]!r}) was never performed "
                             f"after act {k} ({steps[k - 1]!r})", at)


def _walk(steps: list[str], moves: list[str]) -> _Attempt:
    if not steps:
        return _Attempt(0, None, "the use case has no acts")
    starts = [i for i, el in enumerate(moves) if step_matches(steps[0], el)]
    if not starts:
        return _Attempt(0, None, f"act 1 ({steps[0]!r}) was never performed")
    best: _Attempt | None = None
    for start in starts:
        attempt = _walk_from(steps, moves, start)
        if not attempt.reason:
            return attempt
        if best is None or attempt.walked > best.walked:
            best = attempt
    assert best is not None
    return best


def compare_walk(steps: list[str], record: list[Recorded]) -> str | None:
    """None when the gestures of `record` walk the acts `steps`; else why not,
    in one sentence. Reads in the record are ignored."""
    moves = [r.element for r in record if r.kind == "gesture" and not r.setup]
    return _walk(steps, moves).reason or None


def _shows(entry: Recorded, element: str) -> bool | None:
    """Whether one entry proves `element` visible: True, or False when it
    proves nothing (an unobserved frame is None)."""
    base = _base(element)
    if entry.kind == "read":
        return bool(entry.seen) and _base(entry.element) == base
    if entry.visible is None:
        return None
    return base in entry.visible


def _out_of_view(entry: Recorded, element: str) -> bool:
    """Whether a gesture's frame holds `element` present but not in view: a
    structural need the app shows where the person cannot see it."""
    base = _base(element)
    return (entry.kind == "gesture" and entry.present is not None
            and entry.visible is not None
            and base in entry.present and base not in entry.visible)


def compare_moments(moments: list[Moment], record: list[Recorded],
                    closing: frozenset[str] | None = None,
                    closing_present: frozenset[str] | None = None) -> str | None:
    """None when `record` walks `moments` — the acts in order (`compare_walk`)
    and everything each moment says must be shown; else why not. `closing` is
    the frame read when the comparison runs, after the last entry, and
    `closing_present` its present ids."""
    if not moments:
        return "the use case has no moments"
    steps = [m.act for m in moments if m.act is not None]
    gestures = [i for i, r in enumerate(record) if r.kind == "gesture" and not r.setup]
    # A reading use case may have no act at all (main-use-cases.md § Rules a
    # use case obeys, rule 4): then every gesture is the test's own, and only
    # the looks are proved.
    attempt = _walk(steps, [record[i].element for i in gestures]) if steps \
        else _Attempt(0, None, "")
    if attempt.reason:
        return attempt.reason
    # Where each act's gesture sits in the whole record.
    act_at = [gestures[i] for i in attempt.at]
    end = Recorded("(closing frame)", visible=closing,
                   present=closing_present if closing_present is not None else closing)
    entries = list(record) + [end]
    unobserved: list[str] = []

    def shown_in(element: str, window: range) -> bool:
        return any(_shows(entries[j], element) for j in window)

    def proved(element: str, window: range) -> bool:
        blind = False
        for j in window:
            got = _shows(entries[j], element)
            if got:
                return True
            blind |= got is None
        if blind:
            unobserved.append(element)
        return False

    acts_seen = 0
    for n, moment in enumerate(moments, 1):
        if moment.act is not None:
            at = act_at[acts_seen]
            acts_seen += 1
            # The act's own frame, and any read since the gesture before it:
            # nothing has moved the screen between them.
            since = max((j for j in range(at) if record[j].kind == "gesture"), default=-1)
            for need in moment.needs:
                if not proved(need, range(since + 1, at + 1)):
                    return (f"moment {n} ({moment.act!r}) needs {need!r} shown, and it was "
                            f"not visible when {moment.act!r} was acted on"
                            + _blind_note(unobserved))
            # A structural premise: wanted only where the app shows it at all.
            for need in moment.if_present:
                if not shown_in(need, range(since + 1, at + 1)) \
                        and _out_of_view(record[at], need):
                    return (f"moment {n} ({moment.act!r}) needs {need!r} shown, and it was "
                            f"present but out of view when {moment.act!r} was acted on")
            # A structural feedback: if the app shows it after the act, it is in
            # view before any navigation (up to and including the next gesture's
            # frame, or the closing frame).
            if moment.feedback_if_present:
                nxt = next((j for j in range(at + 1, len(record))
                            if record[j].kind == "gesture"), len(record))
                for element in moment.feedback_if_present:
                    if not shown_in(element, range(at + 1, nxt + 1)) \
                            and _out_of_view(entries[nxt], element):
                        return (f"moment {n} ({moment.act!r}) has {element!r} as its "
                                f"feedback, and it was present but out of view after "
                                f"{moment.act!r} with no navigation in between")
            continue
        lo = act_at[acts_seen - 1] + 1 if acts_seen else 0
        if moment.kind == "feedback" and acts_seen:
            # Up to and including the next gesture of any kind: its frame was
            # read before it ran, so nothing has navigated yet.
            hi = next((j for j in range(lo, len(record)) if record[j].kind == "gesture"),
                      len(record))
        else:
            hi = act_at[acts_seen] if acts_seen < len(act_at) else len(record)
        for element in moment.see:
            if not proved(element, range(lo, hi + 1)):
                where = (f"after {steps[acts_seen - 1]!r}" if acts_seen else "before the first act")
                extra = " with no navigation in between" if moment.kind == "feedback" else ""
                return (f"moment {n} (a {moment.kind} look) needs {element!r} visible "
                        f"{where}{extra}, and no frame or read showed it"
                        + _blind_note(unobserved))
    return None


def _blind_note(unobserved: list[str]) -> str:
    if not unobserved:
        return ""
    return (" (frames were unobserved there: this driver publishes no visible ids, "
            "so `visible_ids` must answer before this use case can be proved on it)")


@functools.lru_cache(maxsize=1)
def _pages():
    """The page reader, loaded by path: `scripts/` is not a package."""
    spec = importlib.util.spec_from_file_location("use_case_pages", _READER)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


@functools.lru_cache(maxsize=1)
def _structure():
    """What ui.yaml's structure says each act needs, read once per process."""
    import yaml

    loader = getattr(yaml, "CSafeLoader", yaml.SafeLoader)
    ui = yaml.load(_UI_YAML.read_text(encoding="utf-8"), Loader=loader) or {}
    return _pages().Structure(ui)


def page_path(use_case_id: str) -> Path:
    return _pages().PAGES / f"{use_case_id}.md"


def use_case(use_case_id: str) -> dict:
    path = page_path(use_case_id)
    if not path.is_file():
        raise AssertionError(f"use case {use_case_id!r} has no page "
                             f"{path.relative_to(_ROOT).as_posix()}")
    return _pages().front_matter(path.read_text(encoding="utf-8"))


def steps_of(use_case_id: str) -> list[str]:
    """The page's acts, in order."""
    return _pages().acts(use_case(use_case_id))


def moments_of(use_case_id: str, structure=None) -> list[Moment]:
    """The page's moments, each act with its written and derived needs."""
    pages = _pages()
    structure = structure or _structure()
    out: list[Moment] = []
    for m in pages.moments(use_case(use_case_id)):
        if "act" in m:
            act = str(m["act"])
            derived = structure.needs(act)
            # A need the page writes is firm, whatever the structure says.
            needs = [_base(str(n)) for n in m.get("needs") or []]
            needs += [d.element for d in derived if d.strength == pages.FIRM]
            needs = list(dict.fromkeys(needs))
            soft = [d for d in derived if d.strength == pages.STRUCTURAL
                    and d.element not in needs]
            out.append(Moment(
                act=act, needs=tuple(needs),
                if_present=tuple(d.element for d in soft if d.when == pages.AT),
                feedback_if_present=tuple(d.element for d in soft
                                          if d.when == pages.AFTER)))
        else:
            out.append(Moment(see=tuple(str(e) for e in m.get("see") or []),
                              kind=m.get("kind")))
    return out


def _entry_label(r: Recorded) -> str:
    if r.kind == "read":
        return f"read {r.element}={'seen' if r.seen else r.seen}"
    shown = "unobserved" if r.visible is None else f"{len(r.visible)} visible"
    return f"({r.element})" if r.setup else f"{r.element} [{shown}]"


def failure_message(use_case_id: str, moments: list[Moment], record: list[Recorded],
                    reason: str) -> str:
    return (
        f"use case {use_case_id!r} was not walked: {reason}.\n"
        f"  moments on the page ({len(moments)}): {[m.label() for m in moments]}\n"
        f"  recorded ({len(record)}, setup gestures in parentheses): "
        f"{[_entry_label(r) for r in record]}\n"
        f"  An act reached by set_state or an API call records nothing: drive the "
        f"gesture. A path the UI no longer offers, or a moment the layout no longer "
        f"shows, is corrected in the app or in "
        f"{page_path(use_case_id).relative_to(_ROOT).as_posix()}."
    )


def recorded_of(driver) -> list[Recorded]:
    return [Recorded(e.element, e.setup, e.kind, e.visible, e.seen, e.present)
            for e in entries_since_test_start(driver)]


def assert_use_case_walked(driver, use_case_id: str) -> None:
    moments = moments_of(use_case_id)
    record = recorded_of(driver)
    closing, closing_present = frames_of(driver)
    reason = compare_moments(moments, record, closing=closing,
                             closing_present=closing_present)
    if reason is not None:
        raise AssertionError(failure_message(use_case_id, moments, record, reason))
