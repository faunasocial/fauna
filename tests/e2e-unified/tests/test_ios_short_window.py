"""tier_3: in a phone's short window the thread's header scrolls away with the
messages, and the composer grows from one line to at most a third of the
window's height.

`docs/goal/ui/README.md` § Navigation model → *Floors — width and height*: a
window under 480 scaled units of height is short at any class (a phone in
landscape), and there "page headers and toolbars scroll with the content
instead of staying pinned, and a composer is one line that grows to at most a
third of the window's height". ios reads both from FaunaKit's one observer
(`FaunaLayout.isShort`): `faunaShortWindowHeader()` takes the navigation bar
and the thread header (`thread-header`) away as the messages scroll on, and
`MarkdownComposeField` caps its height at `FaunaLayout.composerMaxHeight`.

The header read is the thread's own `thread-header`, never `page-heading`: a
phone in landscape is wider than compact, so Conversations paints list and
detail side by side there (`ByClassSplit`, which holds the split open
against UIKit's compact size class — before it did, the thread could not
be reached in landscape at all), and `page-heading` is the LIST's
title, which follows the list's scroll, not the thread's.

What is observed, headlessly: the device is turned through the agent
(`IOSDriver.set_orientation`), and the window size is the app's own measurement
(`layout_size`); the composer's height is `dm-text-field`'s live window-space
frame (`get_attr(id, "frame")`), read once empty (one line) and once holding
more lines than a third of the window fits. The header is read after a scroll
toward the oldest message and after one back toward the newest — the scroll
direction decides, never a wait (convention 14). The message list is lazy, so
only the bubbles near the viewport exist: every read keys on a message's own
text, never on how many bubbles there are or on an index past the realized ones.
"""

from __future__ import annotations

import re
import uuid

import pytest

from helpers.waiting import wait_until

pytestmark = [pytest.mark.tier_3, pytest.mark.ios]

# Poll ceilings for a broken surface, never subjects (convention 14).
_PAINT_BUDGET_S = 15.0

#: Enough messages that the thread scrolls well past one landscape screen.
_MESSAGES = 16

#: Lines typed into the composer: past its own six-line cap, so an uncapped
#: field would stand taller than a third of a landscape phone's window.
_COMPOSER_LINES = 12

#: Points of rounding the frame read allows (the agent reports whole points).
_SLACK = 2.0


def _height(driver, element_id: str) -> float:
    raw = driver.get_attr(element_id, "frame")
    assert raw, f"{element_id} has no live frame; {driver.diagnose(element_id, attrs=('frame',))}"
    return float(raw.split(",")[3])


def _body(n: int) -> str:
    return f"short window message {n:02d}:"


def _texts(driver) -> list[str]:
    return [t or "" for t in driver.get_texts("dm-message-text")]


def _number(text: str) -> int | None:
    m = re.search(r"short window message (\d+):", text)
    return int(m.group(1)) if m else None


#: The last step's scroll refusals, for the timeout's self-diagnosis.
_refusals: list[str] = []


def _step_toward(driver, n: int) -> bool:
    """One step toward message ``n``: ``True`` once it is realized and scrolled
    to. The list is lazy, so only the bubbles near the viewport are registered,
    and one LazyVStack has let go of may linger detached, its occurrence order
    not its place on screen: so the step picks bubbles by the message number
    their own text carries — ``n`` itself, else the realized one nearest it —
    and skips one that cannot be scrolled to. Each step is a real scroll the
    short-window header observes. Polled through ``wait_until``, so a message
    still arriving is waited for, never assumed."""
    numbered = [(i, _number(t)) for i, t in enumerate(_texts(driver))]
    numbered = [(i, k) for i, k in numbered if k is not None]
    _refusals.clear()
    for i, k in sorted(numbered, key=lambda ik: abs(ik[1] - n)):
        try:
            driver.scroll_to("dm-message-text", i)
        except LookupError as exc:
            _refusals.append(f"{k}: {exc}")
            continue
        return k == n
    return False


def _step_down(driver) -> None:
    """One real scroll toward the newest message: bring the newest realized
    bubble into view, which realizes the rows below it."""
    numbered = [(i, _number(t)) for i, t in enumerate(_texts(driver))]
    for i, _k in sorted(((i, k) for i, k in numbered if k is not None), key=lambda ik: -ik[1]):
        try:
            driver.scroll_to("dm-message-text", i)
        except LookupError:
            continue
        return


def _scroll_to_message(driver, n: int) -> None:
    wait_until(
        lambda: _step_toward(driver, n),
        _PAINT_BUDGET_S,
        diagnose=lambda: (
            f"message {n} never came into view; realized bubbles: {_texts(driver)!r}; "
            f"refused scrolls: {_refusals!r}; "
            + driver.diagnose("dm-message-text", attrs=("frame",))
        ),
    )


def test_ios_short_window_composer_and_header(logged_in_app):
    app = logged_in_app
    d = app.driver
    conv = app.conversations
    sender = f"short-window-{uuid.uuid4().hex[:8]}@self-nest.test"

    thread_id = None
    for n in range(_MESSAGES):
        landed = conv.inject_and_resolve_thread(
            rail="FaunaMls",
            sender=sender,
            subject=None,
            body=f"short window message {n:02d}: a line to give the thread some height",
        )
        assert thread_id in (None, landed), (
            f"message {n} landed in {landed!r}, not the thread {thread_id!r}"
        )
        thread_id = landed

    width, height = d.set_orientation("landscape")
    try:
        assert height < 480, (
            f"a phone in landscape must measure a short window (under 480 points), "
            f"measured {width}x{height}"
        )
        conv.open_thread_by_id(thread_id)
        # The message list realizes only the rows near the viewport (a lazy
        # stack), so a landscape phone holds a few bubbles, never all of them.
        wait_until(
            lambda: any(_number(t) is not None for t in _texts(d)),
            _PAINT_BUDGET_S,
            diagnose=lambda: f"bubbles={_texts(d)!r} error={app.error_text()!r}",
        )
        d.wait_for("dm-text-field", timeout=_PAINT_BUDGET_S)

        # The composer: one line while empty, at most a third of the window
        # once it holds more lines than that fits.
        one_line = _height(d, "dm-text-field")
        assert one_line < height / 6, (
            f"an empty composer must be one line high; it stands {one_line} "
            f"in a {height}-point window"
        )
        d.fill("dm-text-field", "\n".join(f"line {i}" for i in range(_COMPOSER_LINES)))
        wait_until(
            lambda: _height(d, "dm-text-field") > one_line,
            _PAINT_BUDGET_S,
            diagnose=lambda: f"composer height {_height(d, 'dm-text-field')} (empty {one_line})",
        )
        grown = _height(d, "dm-text-field")
        assert grown <= height / 3 + _SLACK, (
            f"the composer grew to {grown} points in a {height}-point short window; "
            f"the cap is a third, {height / 3:.0f}"
        )
        d.fill("dm-text-field", "")

        # The header: back at the oldest message it is on screen; scrolling on
        # toward the newest, one real scroll a poll, takes it away with the
        # content.
        _scroll_to_message(d, 0)
        wait_until(
            lambda: d.is_visible("thread-header"),
            _PAINT_BUDGET_S,
            diagnose=lambda: d.diagnose("thread-header", attrs=("frame",)),
        )
        wait_until(
            lambda: (_step_down(d), not d.is_visible("thread-header"))[1],
            _PAINT_BUDGET_S,
            diagnose=lambda: (
                "thread-header stayed pinned after a scroll in a short window; "
                + d.diagnose("thread-header", attrs=("frame",))
            ),
        )
        assert d.is_visible("dm-text-field"), (
            "the composer must stay on screen while the header scrolls away; "
            + d.diagnose("dm-text-field", attrs=("frame",))
        )
    finally:
        d.set_orientation("portrait")
