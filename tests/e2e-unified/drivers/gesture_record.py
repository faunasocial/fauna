"""The driver's frame record — what a test proves it walked, and what it saw.

Owner: `docs/goal/behavior/main-use-cases.md` § The journeys, point 2: at every
gesture the driver records the element it acted on and the ids of the elements
visible at that moment, and a read the test itself makes is recorded too. A test
marked `@pytest.mark.use_case("<id>")` ends by comparing that record with the
page's moments (`helpers/use_case_walk.py::assert_use_case_walked`); every
test's record is written to the ledger at its teardown (`helpers/frame_ledger.py`).

A gesture is a driver call that acts on an element by id: `click`,
`double_click`, `type_text`, `clear_and_type` (and `fill`, which delegates to
it), `press_key`, `select`, `set_input_files`. Its frame — the element ids the
app shows — is read just BEFORE the gesture runs, which is the moment the
person acts: an act that navigates away would otherwise be judged on the page
it opened. A read is a driver call that asks about an element: `get_text`,
`get_texts`, `is_visible`, `wait_for`, `count`, `get_attr`. It carries no frame
(one per read would double the cost of a polling test); it carries what it
learned, `seen` — whether the element was there (`None` where the read cannot
say). `set_state` records nothing: a state write standing in for a gesture is
exactly what the comparison exists to catch.

What "visible" means is the driver's: `PlatformDriver.visible_ids` answers the
ids on screen now, or `None` where the app cannot say, and then the frame is
UNOBSERVED (`visible is None`) — never an empty frame, which would claim the
screen was blank. A frame also holds the ids PRESENT — shown at all, in view
or not (`PlatformDriver.frame_ids`, the same one read) — so a conditional
element that is absent can be told from one present but out of view. A bridge whose ``GET /registry`` records carry the agent's
``in_view`` measurement answers it from that one read
(`drivers/http_bridge.py::visible_ids`: tui, web, linux, android today); the
other drivers answer `None` until each publishes it.

`PlatformDriver.__init_subclass__` wraps every gesture and read method a driver
class defines, so all seven drivers inherit the record without any of them
remembering to call it. Only the OUTERMOST call records: a `clear_and_type`
that clicks the field first is one gesture, a `wait_for` that polls
`is_visible` is one read, and a gesture's own reads are part of the gesture. A
call that raises records nothing — the record holds what was performed and
what was learned. Consecutive identical reads (a test polling one element)
collapse to one entry.

Entries carry a process-wide sequence number, so a test reads only the entries
made since its own start (`mark_test_start`, called by the suite's autouse
fixture for every test) even when its driver is a session-scoped one that
earlier tests drove too. `FAUNA_E2E_FRAME_RECORD=off` stops the frame reads (the
gesture and read entries are still kept: they cost nothing).
"""

from __future__ import annotations

import contextlib
import functools
import itertools
import os
from collections import deque
from dataclasses import dataclass

#: The driver methods that act on an element by id. `fill` is absent on
#: purpose: it delegates to `clear_and_type`, which records.
GESTURE_METHODS = (
    "click",
    "double_click",
    "type_text",
    "clear_and_type",
    "press_key",
    "select",
    "set_input_files",
)

#: The driver methods that ask about an element by id.
READ_METHODS = (
    "get_text",
    "get_texts",
    "is_visible",
    "wait_for",
    "count",
    "get_attr",
)

#: How many entries one driver keeps. A session-scoped driver serves many
#: tests; one test needs far fewer than this.
RECORD_CAP = 10_000

#: The tokens that switch frame reads off (the frame invariants' set).
_OFF = frozenset({"0", "off", "no", "false", "none"})

_seq = itertools.count(1)
_test_start = 0


@dataclass(frozen=True)
class Entry:
    """One gesture or read.

    `visible` is a gesture's frame: the ids shown in view just before it, or
    `None` when the driver could not say. `present` is the same frame's ids
    shown at all, in view or not (a superset of `visible`; `None` with it).
    `seen` is a read's finding: whether the element was there, `None` where
    the read does not say."""

    seq: int
    kind: str  # "gesture" | "read"
    method: str
    element: str
    setup: bool
    visible: frozenset[str] | None = None
    seen: bool | None = None
    present: frozenset[str] | None = None
    #: The layout class the app answered at a gesture (`layout_class()`), or
    #: `None` where the driver answers none (feature-ledger.md § The gesture
    #: and frame ledger: the frame's `layout_class`).
    layout_class: str | None = None


#: The name the gesture record had before it held reads; one class, both kinds.
Gesture = Entry


def frames_enabled() -> bool:
    value = os.environ.get("FAUNA_E2E_FRAME_RECORD")
    return value is None or value.strip().lower() not in _OFF


def _state(driver) -> dict:
    st = driver.__dict__.get("_gesture_state")
    if st is None:
        st = {"record": deque(maxlen=RECORD_CAP), "depth": 0, "setup": 0}
        driver.__dict__["_gesture_state"] = st
    return st


def frames_of(driver) -> tuple[frozenset[str] | None, frozenset[str] | None]:
    """(visible ids, present ids) `driver` shows now, or (None, None) when
    unobserved. Never raises: a frame read that fails must not fail the
    gesture it rides. One read of the app answers both
    (`PlatformDriver.frame_ids`)."""
    if not frames_enabled():
        return None, None
    probe = getattr(driver, "frame_ids", None)
    try:
        if probe is not None:
            frame = probe()
        else:
            visible = getattr(driver, "visible_ids", lambda: None)()
            frame = None if visible is None else (visible, visible)
    except Exception:
        return None, None
    if frame is None:
        return None, None
    visible, present = frozenset(frame[0]), frozenset(frame[1])
    return visible, present | visible


#: The layout classes a driver may answer (docs/goal/ui/README.md § Navigation model).
LAYOUT_CLASSES = frozenset({"compact", "medium", "expanded", "large"})


def class_of(driver) -> str | None:
    """The layout class `driver` answers now, or None where it answers none.
    Never raises, like the frame read it rides beside, and is read only while
    frames are."""
    if not frames_enabled():
        return None
    probe = getattr(driver, "layout_class", None)
    if probe is None:
        return None
    try:
        value = probe()
    except Exception:
        return None
    value = getattr(value, "value", value)
    return value if isinstance(value, str) and value in LAYOUT_CLASSES else None


def frame_of(driver) -> frozenset[str] | None:
    """The ids `driver` shows in view now, or None (unobserved)."""
    return frames_of(driver)[0]


def recorded(method_name: str, fn):
    """Wrap a driver's gesture method so its outermost call is recorded with
    the frame shown just before it."""

    @functools.wraps(fn)
    def wrapper(self, element_id, *args, **kwargs):
        st = _state(self)
        outermost = st["depth"] == 0
        visible, present = frames_of(self) if outermost else (None, None)
        cls = class_of(self) if outermost else None
        st["depth"] += 1
        try:
            result = fn(self, element_id, *args, **kwargs)
        finally:
            st["depth"] -= 1
        if outermost:
            st["record"].append(Entry(next(_seq), "gesture", method_name,
                                      str(element_id), st["setup"] > 0, visible,
                                      present=present, layout_class=cls))
        return result

    wrapper.__gesture_recorded__ = True
    return wrapper


def _seen(method_name: str, result) -> bool | None:
    if method_name == "is_visible":
        return bool(result)
    if method_name in ("wait_for", "get_text"):
        return True  # it returned: the element was there
    if method_name == "get_texts":
        return bool(result)
    if method_name == "count":
        return isinstance(result, int) and result > 0
    return None  # get_attr: an absent key and an absent element both read None


def read_recorded(method_name: str, fn):
    """Wrap a driver's read method so its outermost call is recorded with what
    it learned."""

    @functools.wraps(fn)
    def wrapper(self, element_id, *args, **kwargs):
        st = _state(self)
        outermost = st["depth"] == 0
        st["depth"] += 1
        try:
            result = fn(self, element_id, *args, **kwargs)
        finally:
            st["depth"] -= 1
        if outermost:
            seen = _seen(method_name, result)
            record = st["record"]
            last = record[-1] if record else None
            if not (last is not None and last.kind == "read" and last.method == method_name
                    and last.element == str(element_id) and last.seen == seen
                    and last.seq > _test_start):
                record.append(Entry(next(_seq), "read", method_name, str(element_id),
                                    st["setup"] > 0, None, seen))
        return result

    wrapper.__gesture_recorded__ = True
    return wrapper


def mark_test_start() -> None:
    """Begin a test: only entries after this call are its own."""
    global _test_start
    _test_start = next(_seq)


def entries_since_test_start(driver) -> list[Entry]:
    return [e for e in _state(driver)["record"] if e.seq > _test_start]


def gestures_since_test_start(driver) -> list[Entry]:
    return [e for e in entries_since_test_start(driver) if e.kind == "gesture"]


@contextlib.contextmanager
def setup_gestures(driver):
    """Declare the gestures inside the block as setup, not the use case's acts.

    A journey arranges its world as any test does; gestures it makes between
    two acts for that purpose (dismissing a sheet the fixture left, picking a
    seeded folder) are allowed only inside this block.
    """
    st = _state(driver)
    st["setup"] += 1
    try:
        yield
    finally:
        st["setup"] -= 1
