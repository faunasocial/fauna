"""tier_1: the journey harness — the driver's frame record and the walk check.

Owner: `docs/goal/behavior/main-use-cases.md` § The journeys, points 2 and 3. No
app: the comparison (`helpers/use_case_walk.py::compare_walk` for the acts,
`compare_moments` for what each moment must show) runs on hand-built records,
the record itself (`drivers/gesture_record.py`) on a driver subclass whose
gestures do nothing, and the ledger (`helpers/frame_ledger.py`) into a
temporary directory. `test_a_confirmations_text_below_the_fold_reds_the_journey_
on_real_ui_yaml` is the red-verification of the widened assertion.
"""

import os
import sys

import pytest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from drivers import gesture_record  # noqa: E402
from drivers.base import PlatformDriver  # noqa: E402
from helpers.use_case_walk import (  # noqa: E402
    Moment,
    Recorded,
    assert_use_case_walked,
    compare_moments,
    compare_walk,
    moments_of,
    setup_gestures,
    step_matches,
    steps_of,
)

pytestmark = pytest.mark.tier_1

STEPS = ["conversations-tab", "new-conversation-button", "recipient-picker-input",
         "dm-text-field", "dm-send-button"]


def rec(*elements, setup=()):
    return [Recorded(e, e in setup) for e in elements]


# ── the comparison ───────────────────────────────────────────────────────────

def test_the_steps_in_order_pass():
    assert compare_walk(STEPS, rec(*STEPS)) is None


def test_gestures_before_the_first_step_and_after_the_last_are_the_tests_own():
    record = rec("compose-text-field", *STEPS, "dm-message-row", "dm-reply-button")
    assert compare_walk(STEPS, record) is None


def test_a_missing_step_fails_and_names_it():
    record = rec("conversations-tab", "new-conversation-button", "dm-text-field",
                 "dm-send-button")
    why = compare_walk(STEPS, record)
    assert why is not None and "'recipient-picker-input'" in why


def test_a_step_never_reached_at_the_end_is_named():
    why = compare_walk(STEPS, rec(*STEPS[:3]))
    assert why == ("act 4 ('dm-text-field') was never performed after act 3 "
                   "('recipient-picker-input')")


def test_an_absent_first_step_is_named():
    assert compare_walk(STEPS, rec(*STEPS[1:])) == (
        "act 1 ('conversations-tab') was never performed")


def test_steps_out_of_order_fail():
    record = rec("conversations-tab", "new-conversation-button", "dm-text-field",
                 "recipient-picker-input", "dm-send-button")
    why = compare_walk(STEPS, record)
    assert why is not None and "undeclared gesture on 'dm-text-field'" in why


def test_an_undeclared_extra_gesture_between_steps_fails():
    record = rec("conversations-tab", "new-conversation-button", "topic-toggle-button",
                 "recipient-picker-input", "dm-text-field", "dm-send-button")
    why = compare_walk(STEPS, record)
    assert why == ("undeclared gesture on 'topic-toggle-button' between act 2 "
                   "('new-conversation-button') and act 3 ('recipient-picker-input')")


def test_leaving_a_shell_to_reach_a_primary_tab_is_part_of_that_step():
    """A desktop Settings or admin shell swaps out the main sidebar, so the tab
    is reached by its uniform exit (settings.md § Navigation model, point 3); a
    phone opens its More list first, leaving an opened More item by its own
    back first. Both belong to the tab step."""
    steps = ["settings-tab", "folder-add-button", "backups-tab", "snapshot-create-button"]
    for way in (["settings-nav-back"], ["admin-nav-back"], ["more-tab"],
                ["admin-nav-back", "more-tab"], ["more-back-button", "more-tab"]):
        record = rec("settings-tab", "folder-add-button", *way, "backups-tab",
                     "snapshot-create-button")
        assert compare_walk(steps, record) is None, way


def test_a_shell_exit_not_followed_by_a_tab_step_fails():
    steps = ["settings-tab", "folder-add-button", "wizard-create-button"]
    record = rec("settings-tab", "folder-add-button", "settings-nav-back",
                 "wizard-create-button")
    why = compare_walk(steps, record)
    assert why is not None and "undeclared gesture on 'settings-nav-back'" in why


def test_a_declared_setup_gesture_between_steps_passes():
    record = rec("conversations-tab", "new-conversation-button", "sheet-dismiss",
                 "recipient-picker-input", "dm-text-field", "dm-send-button",
                 setup=("sheet-dismiss",))
    assert compare_walk(STEPS, record) is None


def test_a_repeat_on_the_step_just_walked_is_one_step():
    record = rec("conversations-tab", "new-conversation-button", "recipient-picker-input",
                 "recipient-picker-input", "dm-text-field", "dm-text-field",
                 "dm-send-button")
    assert compare_walk(STEPS, record) is None


def test_a_step_twice_in_a_row_needs_two_gestures():
    steps = ["wizard-name-input", "wizard-next-button", "wizard-next-button",
             "wizard-create-button"]
    assert compare_walk(steps, rec(*steps)) is None
    why = compare_walk(steps, rec("wizard-name-input", "wizard-next-button",
                                  "wizard-create-button"))
    assert why is not None and "'wizard-create-button'" in why


def test_a_false_start_is_retried_from_the_next_first_step():
    record = rec("conversations-tab", "feed-tab", *STEPS)
    assert compare_walk(STEPS, record) is None


def test_the_furthest_attempt_is_reported():
    record = rec("conversations-tab", "feed-tab",
                 "conversations-tab", "new-conversation-button", "feed-tab")
    why = compare_walk(STEPS, record)
    assert why is not None and "between act 2" in why


# ── the indexed-id fold ──────────────────────────────────────────────────────

@pytest.mark.parametrize("step,element,ok", [
    ("folder-row[<folder>]", "folder-row", True),
    ("folder-row[<folder>]", "folder-row[photos]", True),
    ("folder-row[<folder>]", "folder-share-button", False),
    ("settings-nav-row[folders]", "settings-nav-row[folders]", True),
    ("settings-nav-row[folders]", "settings-nav-row", True),
    ("settings-nav-row[folders]", "settings-nav-row[sessions]", False),
    ("feed-tab", "feed-tab", True),
    ("feed-tab", "feed-tab[0]", True),
    ("feed-tab", "feed-tabs", False),
])
def test_an_indexed_id_folds_to_its_base(step, element, ok):
    assert step_matches(step, element) is ok


# ── the driver's record ──────────────────────────────────────────────────────

class _Driver(PlatformDriver):
    """Gestures that do nothing; `clear_and_type` clicks first like some bridges."""

    def find_element(self, element_id, index=0, *, scope=None):
        return None

    def click(self, element_id, index=0, *, scope=None):
        if element_id == "broken-button":
            raise LookupError(element_id)

    def type_text(self, element_id, text, *, scope=None):
        pass

    def clear_and_type(self, element_id, text, *, index=0, scope=None):
        self.click(element_id, index, scope=scope)
        self.type_text(element_id, text, scope=scope)

    def get_text(self, element_id, index=0, *, scope=None):
        return ""

    def is_visible(self, element_id, *, scope=None):
        return True

    def press_key(self, element_id, key, *, scope=None):
        pass

    def get_attr(self, *a, **k):
        return None

    def launch(self, config):
        pass

    def teardown(self):
        pass

    def screenshot(self, name):
        raise NotImplementedError

    def navigate_to(self, view):
        pass


# The stub implements only what the record touches; the base's other abstract
# methods (waits, counts, …) are never called here.
_Driver.__abstractmethods__ = frozenset()


class _Subclass(_Driver):
    def click(self, element_id, index=0, *, scope=None):
        super().click(element_id, index, scope=scope)


def _make(cls=_Driver):
    try:
        return cls()
    except TypeError as exc:  # an abstract method the stub misses
        pytest.fail(f"stub driver is incomplete: {exc}")


def _elements(driver):
    return [(g.method, g.element, g.setup)
            for g in gesture_record.gestures_since_test_start(driver)]


def test_reads_are_not_gestures():
    d = _make()
    gesture_record.mark_test_start()
    d.click("feed-tab")
    d.get_text("feed-title")
    d.is_visible("compose-text-field")
    d.type_text("compose-text-field", "hi")
    d.press_key("compose-text-field", "Enter")
    assert _elements(d) == [("click", "feed-tab", False),
                            ("type_text", "compose-text-field", False),
                            ("press_key", "compose-text-field", False)]


def test_only_the_outermost_gesture_records():
    d = _make()
    gesture_record.mark_test_start()
    d.clear_and_type("handle-input", "alice")
    d.fill("handle-input", "bob")
    assert _elements(d) == [("clear_and_type", "handle-input", False),
                            ("clear_and_type", "handle-input", False)]


def test_a_super_call_in_an_override_records_once():
    d = _make(_Subclass)
    gesture_record.mark_test_start()
    d.click("feed-tab")
    assert _elements(d) == [("click", "feed-tab", False)]


def test_a_gesture_that_raises_records_nothing():
    d = _make()
    gesture_record.mark_test_start()
    with pytest.raises(LookupError):
        d.click("broken-button")
    assert _elements(d) == []


def test_setup_gestures_are_flagged():
    d = _make()
    gesture_record.mark_test_start()
    with setup_gestures(d):
        d.click("sheet-dismiss")
    d.click("feed-tab")
    assert _elements(d) == [("click", "sheet-dismiss", True),
                            ("click", "feed-tab", False)]


def test_only_gestures_since_the_test_start_count():
    d = _make()
    d.click("earlier-test-button")
    gesture_record.mark_test_start()
    d.click("feed-tab")
    assert _elements(d) == [("click", "feed-tab", False)]


def test_every_driver_class_records():
    import importlib
    for mod, cls in [("drivers.http_bridge", "HttpBridgeDriver"),
                     ("drivers.tui", "TuiDriver")]:
        klass = getattr(importlib.import_module(mod), cls)
        for name in gesture_record.GESTURE_METHODS:
            fn = getattr(klass, name)
            if name in ("double_click", "select", "set_input_files") and \
                    fn is getattr(PlatformDriver, name):
                continue
            assert getattr(fn, "__gesture_recorded__", False), f"{cls}.{name}"


# ── against the use-case pages ───────────────────────────────────────────────

def test_the_assertion_reads_the_page_and_diagnoses_itself():
    d = _make()
    gesture_record.mark_test_start()
    steps = steps_of("read-feed-and-post")
    for el in steps:
        d.click(el)
    assert_use_case_walked(d, "read-feed-and-post")

    gesture_record.mark_test_start()
    d.click(steps[-1])
    with pytest.raises(AssertionError) as err:
        assert_use_case_walked(d, "read-feed-and-post")
    msg = str(err.value)
    assert "'read-feed-and-post' was not walked" in msg
    assert "moments on the page (2)" in msg and "recorded (1" in msg


def test_an_unknown_use_case_is_refused():
    with pytest.raises(AssertionError, match="has no page docs/use-cases/no-such-use-case.md"):
        steps_of("no-such-use-case")


def test_every_page_is_read_by_the_assertion():
    # The walk check and the score tool read one set of pages, through one reader.
    from helpers import use_case_walk
    # A reading use case may hold looks alone (main-use-cases.md § Rules a use
    # case obeys, rule 4), so every page needs moments, not necessarily an act.
    for path in use_case_walk._pages().page_files():
        assert moments_of(path.stem), path


# ── the frame record: what was visible, what was read ────────────────────────

class _Framed(_Driver):
    """A driver that answers a frame: whatever `screen` holds now."""

    def __init__(self):
        super().__init__()
        self.screen: set[str] | None = set()
        self.frame_reads = 0

    def visible_ids(self):
        self.frame_reads += 1
        if self.screen == {"boom"}:
            raise RuntimeError("the frame read failed")
        return None if self.screen is None else set(self.screen)

    def click(self, element_id, index=0, *, scope=None):
        # A gesture changes the screen: the frame must be the one BEFORE it.
        self.screen = {f"after-{element_id}"}


def _entries(driver):
    return gesture_record.entries_since_test_start(driver)


class _FramedWithPresent(_Framed):
    """A driver whose frame also lists ids present but out of view."""

    def frame_ids(self):
        return {"feed-tab"}, {"feed-tab", "feed-compose-hint"}


def test_a_gestures_frame_keeps_the_ids_present_out_of_view():
    d = _make(_FramedWithPresent)
    gesture_record.mark_test_start()
    d.click("feed-tab")
    (e,) = _entries(d)
    assert e.visible == {"feed-tab"}
    assert e.present == {"feed-tab", "feed-compose-hint"}
    # A driver that can say only what is visible: present is the visible set.
    d = _make(_Framed)
    d.screen = {"feed-tab"}
    gesture_record.mark_test_start()
    d.click("feed-tab")
    (e,) = _entries(d)
    assert e.present == e.visible == {"feed-tab"}


def test_a_gestures_frame_is_what_was_shown_just_before_it():
    d = _make(_Framed)
    gesture_record.mark_test_start()
    d.screen = {"sign-out-confirm-button", "sign-out-confirm-text"}
    d.click("sign-out-confirm-button")
    (g,) = _entries(d)
    assert g.kind == "gesture" and g.visible == {"sign-out-confirm-button",
                                                 "sign-out-confirm-text"}


def test_a_nested_gesture_reads_one_frame():
    d = _make(_Framed)
    gesture_record.mark_test_start()
    d.clear_and_type("handle-input", "alice")  # clicks, then types: one gesture
    assert d.frame_reads == 1


def test_a_frame_that_cannot_be_read_is_unobserved_and_the_gesture_still_runs():
    d = _make(_Framed)
    gesture_record.mark_test_start()
    d.screen = None
    d.click("feed-tab")
    d.screen = {"boom"}
    d.click("contacts-tab")
    assert [g.visible for g in _entries(d)] == [None, None]
    assert d.screen == {"after-contacts-tab"}


def test_a_driver_without_frames_records_unobserved_never_empty():
    d = _make()
    gesture_record.mark_test_start()
    d.click("feed-tab")
    assert _entries(d)[0].visible is None


def test_frame_reads_switch_off(monkeypatch):
    monkeypatch.setenv("FAUNA_E2E_FRAME_RECORD", "off")
    d = _make(_Framed)
    gesture_record.mark_test_start()
    d.click("feed-tab")
    assert d.frame_reads == 0 and _entries(d)[0].visible is None


def test_reads_are_recorded_with_what_they_found_and_a_poll_collapses():
    d = _make()
    gesture_record.mark_test_start()
    d.is_visible("dm-message-row")
    d.is_visible("dm-message-row")
    d.get_text("dm-message-row")
    d.get_attr("dm-message-row", "state")
    assert [(e.kind, e.method, e.element, e.seen) for e in _entries(d)] == [
        ("read", "is_visible", "dm-message-row", True),
        ("read", "get_text", "dm-message-row", True),
        ("read", "get_attr", "dm-message-row", None),
    ]


def test_a_gestures_own_reads_are_part_of_the_gesture():
    class _Polls(_Driver):
        def click(self, element_id, index=0, *, scope=None):
            self.is_visible(element_id)

    d = _make(_Polls)
    gesture_record.mark_test_start()
    d.click("feed-tab")
    assert [e.kind for e in _entries(d)] == ["gesture"]


def test_every_driver_class_records_reads():
    import importlib
    for mod, cls in [("drivers.http_bridge", "HttpBridgeDriver"),
                     ("drivers.tui", "TuiDriver")]:
        klass = getattr(importlib.import_module(mod), cls)
        for name in gesture_record.READ_METHODS:
            assert getattr(getattr(klass, name), "__gesture_recorded__", False), \
                f"{cls}.{name}"


_FRAMED_DRIVERS = [("drivers.tui", "TuiDriver"),
                   ("drivers.web", "WebBridgeDriver"),
                   ("drivers.linux", "LinuxBridgeDriver"),
                   ("drivers.android", "AndroidBridgeDriver"),
                   ("drivers.macos", "MacosInProcessDriver"),
                   ("drivers.ios", "IosInProcessDriver")]


@pytest.mark.parametrize("mod,cls", _FRAMED_DRIVERS, ids=[c for _, c in _FRAMED_DRIVERS])
def test_a_bridge_reads_its_frame_off_the_registrys_in_view(mod, cls):
    import importlib
    klass = getattr(importlib.import_module(mod), cls)
    d = klass.__new__(klass)
    d.registry_snapshot = lambda: [
        {"id": "sessions-revoke-others-confirm-button", "index": 0, "in_view": True},
        {"id": "sessions-revoke-note", "index": 0, "in_view": False},  # out of view
        {"id": "connection-status", "index": 0, "in_view": None},     # unmeasured
        {"id": "post-card", "index": 0, "in_view": True},
        {"id": "post-card", "index": 1, "in_view": False},
    ]
    # Absent from the registry → absent from the frame; an indexed id once.
    assert d.visible_ids() == {"sessions-revoke-others-confirm-button",
                               "connection-status", "post-card"}
    # The same one read answers what is present at all, out of view included.
    visible, present = d.frame_ids()
    assert visible == d.visible_ids()
    assert present == visible | {"sessions-revoke-note"}
    d.registry_snapshot = lambda: [{"id": "feed-tab", "index": 0}]  # an older agent
    assert d.visible_ids() is None
    assert d.frame_ids() is None
    d.registry_snapshot = lambda: None
    assert d.visible_ids() is None
    d.registry_snapshot = lambda: []
    assert d.visible_ids() == set()


def test_a_bridge_that_measures_no_in_view_never_reads_the_registry():
    from drivers.http_bridge import HttpBridgeDriver
    from drivers.windows import WindowsBridgeDriver

    for klass in (HttpBridgeDriver, WindowsBridgeDriver):
        d = klass.__new__(klass)

        def _unread():
            raise AssertionError("a registry walk before every gesture for nothing")

        d.registry_snapshot = _unread
        assert d.visible_ids() is None


def test_apple_in_viewport_reads_the_same_measurement_as_the_frame():
    """The apple agent's ``in-viewport`` attribute and its registry ``in_view``
    are one measurement (`AutomationRegistry.swift`, ``isInView``), so the
    per-element read must answer what the frame says: a registered row below
    the fold is found but not in view; an unmeasured one reads in view."""
    from drivers.inprocess_agent import InProcessAgentDriver

    answers = {0: "true", 1: "false", 2: None}
    d = InProcessAgentDriver.__new__(InProcessAgentDriver)
    d.count = lambda element_id, scope=None: 3
    d.get_attr = lambda element_id, attribute, index=0, scope=None: (
        answers[index] if attribute == "in-viewport" else "unexpected")
    assert [d.in_viewport("post-card", index=i) for i in range(3)] == [True, False, True]
    # Not found → not in view, with no attribute read at all.
    d.get_attr = lambda *a, **k: (_ for _ in ()).throw(AssertionError("read"))
    assert d.in_viewport("post-card", index=3) is False


# ── the moments: needs and looks proved from the record ──────────────────────

def g(element, *visible, setup=False):
    return Recorded(element, setup, "gesture", frozenset(visible))


def blind(element):
    return Recorded(element, False, "gesture", None)


def read(element, seen=True):
    return Recorded(element, False, "read", None, seen)


CONFIRM = [Moment(act="retire-button"),
           Moment(act="retire-confirm-button", needs=("retire-confirm-summary",))]


def test_a_need_visible_at_its_act_passes():
    record = [g("retire-button"),
              g("retire-confirm-button", "retire-confirm-button", "retire-confirm-summary")]
    assert compare_moments(CONFIRM, record) is None


def test_a_need_not_visible_at_its_act_reds():
    record = [g("retire-button", "retire-confirm-summary"),  # shown, but one act early
              g("retire-confirm-button", "retire-confirm-button")]
    why = compare_moments(CONFIRM, record)
    assert why is not None
    assert "needs 'retire-confirm-summary' shown" in why and "'retire-confirm-button'" in why


def test_a_read_since_the_gesture_before_proves_a_need():
    record = [g("retire-button"), read("retire-confirm-summary"),
              g("retire-confirm-button", "retire-confirm-button")]
    assert compare_moments(CONFIRM, record) is None


READING = [Moment(see=("post-card",), kind="content")]


def test_a_reading_use_case_with_no_act_passes_on_what_it_was_shown():
    # Reading is a use case and needs no gesture (main-use-cases.md, rule 4):
    # the test's own gestures (reaching the page) are its business, and the
    # look is proved by any frame or read in the record.
    assert compare_moments(READING, [g("feed-tab"), read("post-card")]) is None
    assert compare_moments(READING, [g("feed-tab", "post-card")]) is None


def test_a_reading_use_case_reds_when_its_look_was_never_shown():
    why = compare_moments(READING, [g("feed-tab", "feed-empty")])
    assert why is not None and "'post-card' visible" in why


def test_a_use_case_with_no_moment_at_all_is_refused():
    why = compare_moments([], [g("feed-tab")])
    assert why is not None and "no moments" in why


def test_an_unobserved_frame_proves_nothing_and_says_why():
    why = compare_moments(CONFIRM, [blind("retire-button"), blind("retire-confirm-button")])
    assert why is not None and "publishes no visible ids" in why


def test_a_confirmations_text_below_the_fold_reds_the_journey_on_real_ui_yaml():
    """The red-verification of § The journeys, point 3: no page lists the
    confirmation's text — ui.yaml's structure makes it a premise of its button
    — and a frame where it is not visible (tui paints it out of the band, so
    `visible_ids` drops it) reds the walk; the same frame with it passes."""
    from helpers import use_case_walk

    needs = tuple(n.element for n in use_case_walk._structure().needs("retire-confirm-button"))
    assert "retire-confirm-summary" in needs
    moments = [Moment(act="retire-confirm-button", needs=needs)]
    shown = g("retire-confirm-button", "retire-confirm-button", *needs)
    assert compare_moments(moments, [shown]) is None
    hidden = g("retire-confirm-button", *(set(shown.visible) - {"retire-confirm-summary"}))
    why = compare_moments(moments, [hidden])
    assert why is not None and "'retire-confirm-summary'" in why


def framed(element, visible, present, setup=False):
    """A gesture whose frame lists `visible` in view and `present` at all."""
    return Recorded(element, setup, "gesture", frozenset(visible),
                    None, frozenset(visible) | frozenset(present))


SEND = [Moment(act="dm-send-button", if_present=("dm-reply-preview",),
               feedback_if_present=("error-message",))]


def test_a_present_form_premise_out_of_view_reds():
    why = compare_moments(SEND, [framed("dm-send-button", {"dm-send-button"},
                                        {"dm-reply-preview"})])
    assert why is not None
    assert "'dm-reply-preview'" in why and "present but out of view" in why


def test_an_absent_form_premise_passes_and_a_visible_one_passes():
    assert compare_moments(SEND, [framed("dm-send-button", {"dm-send-button"}, ())]) is None
    assert compare_moments(SEND, [framed("dm-send-button",
                                         {"dm-send-button", "dm-reply-preview"}, ())]) is None


def test_a_structural_need_on_an_unobserved_frame_is_not_checked():
    assert compare_moments(SEND, [blind("dm-send-button")]) is None


def test_a_submits_error_present_out_of_view_after_it_reds():
    record = [framed("dm-send-button", {"dm-send-button"}, ()),
              framed("dm-text-field", {"dm-text-field"}, {"error-message"})]
    why = compare_moments(SEND, record)
    assert why is not None and "'error-message'" in why and "feedback" in why
    # The closing frame is the next frame when no gesture follows.
    why = compare_moments(SEND, record[:1], closing=frozenset({"dm-send-button"}),
                          closing_present=frozenset({"dm-send-button", "error-message"}))
    assert why is not None and "'error-message'" in why


def test_a_submits_error_absent_or_in_view_after_it_passes():
    assert compare_moments(SEND, [framed("dm-send-button", {"dm-send-button"}, ()),
                                  framed("dm-text-field", {"dm-text-field"}, ())]) is None
    assert compare_moments(SEND, [framed("dm-send-button", {"dm-send-button"}, ()),
                                  read("error-message"),
                                  framed("dm-text-field", {"dm-text-field"},
                                         {"error-message"})]) is None


def test_real_ui_yaml_makes_a_form_premise_structural_for_the_walk():
    """The red-verification of the form need on real ui.yaml: no page lists
    the reply preview; the structure makes it a structural need of the send
    button, so a frame where it is present but out of view reds the walk, and
    a frame where it is absent (not replying) passes."""
    from helpers import use_case_walk

    pages = use_case_walk._pages()
    derived = use_case_walk._structure().needs("dm-send-button")
    soft = {(n.element, n.when) for n in derived if n.strength == pages.STRUCTURAL}
    assert ("dm-reply-preview", pages.AT) in soft
    assert ("error-message", pages.AFTER) in soft
    moments = [Moment(act="dm-send-button",
                      if_present=tuple(e for e, w in soft if w == pages.AT),
                      feedback_if_present=tuple(e for e, w in soft if w == pages.AFTER))]
    hidden = framed("dm-send-button", {"dm-send-button"}, {"dm-reply-preview"})
    assert "present but out of view" in compare_moments(moments, [hidden])
    absent = framed("dm-send-button", {"dm-send-button"}, ())
    assert compare_moments(moments, [absent]) is None


FEEDBACK = [Moment(act="dm-send-button"),
            Moment(see=("dm-message-row",), kind="feedback")]


def test_feedback_read_after_the_act_passes():
    assert compare_moments(FEEDBACK, [g("dm-send-button"), read("dm-message-row")]) is None


def test_feedback_in_the_next_gestures_frame_or_the_closing_frame_passes():
    assert compare_moments(FEEDBACK, [g("dm-send-button"),
                                      g("dm-reply-button", "dm-message-row")]) is None
    assert compare_moments(FEEDBACK, [g("dm-send-button")],
                           closing=frozenset({"dm-message-row"})) is None


def test_feedback_seen_only_after_navigating_away_reds():
    record = [g("dm-send-button"), g("feed-tab", "feed-post"), read("dm-message-row")]
    why = compare_moments(FEEDBACK, record)
    assert why is not None and "no navigation in between" in why


def test_a_look_is_proved_anywhere_between_its_acts():
    moments = [Moment(act="conversations-tab"),
               Moment(see=("conversation-row",), kind="selection"),
               Moment(act="conversation-row[<id>]")]
    assert compare_moments(moments, [g("conversations-tab"),
                                     g("conversation-row[3]", "conversation-row")]) is None
    why = compare_moments(moments, [g("conversations-tab", "conversation-row"),
                                    g("conversation-row[3]")])
    assert why is not None and "a selection look" in why


def test_a_look_before_the_first_act_and_after_the_last():
    moments = [Moment(see=("unread-badge",), kind="trigger"), Moment(act="feed-tab"),
               Moment(see=("post-card",), kind="content")]
    assert compare_moments(moments, [g("feed-tab", "unread-badge"), read("post-card")]) is None
    why = compare_moments(moments, [g("feed-tab"), read("post-card")])
    assert why is not None and "before the first act" in why


def test_acts_out_of_order_still_red_first():
    assert "never performed" in compare_moments(CONFIRM, [g("retire-confirm-button")])


def test_every_page_reads_as_moments_with_their_derived_needs():
    from helpers import use_case_walk
    for path in use_case_walk._pages().page_files():
        moments = moments_of(path.stem)
        assert [m.act for m in moments if m.act] == steps_of(path.stem), path


# ── the ledger ───────────────────────────────────────────────────────────────

def test_the_ledger_line_holds_the_frames_and_reads(tmp_path, monkeypatch):
    import json

    from helpers import frame_ledger

    d = _make(_Framed)
    gesture_record.mark_test_start()
    d.screen = {"feed-tab", "post-card"}
    d.click("feed-tab")
    d.is_visible("post-card")
    with setup_gestures(d):
        d.screen = None
        d.click("sheet-dismiss")

    class _Item:
        nodeid = "tests/test_x.py::test_y"

        def iter_markers(self, name):
            return [type("M", (), {"args": ("feed-read",)})()] if name == "feature" else []

    monkeypatch.setattr(frame_ledger, "_run_file", None)
    monkeypatch.setenv("FAUNA_E2E_FRAME_LEDGER", str(tmp_path))
    frame_ledger.write(_Item(), d, tmp_path)
    (run,) = list(tmp_path.glob("*.jsonl"))
    line = json.loads(run.read_text())
    assert line["test"] == "tests/test_x.py::test_y"
    assert line["markers"] == {"feature": ["feed-read"]}
    assert line["app"] == "_framed"
    assert line["entries"] == [
        {"gesture": "click", "element": "feed-tab", "visible": ["feed-tab", "post-card"],
         "out_of_view": [], "layout_class": None},
        {"read": "is_visible", "element": "post-card", "seen": True},
        {"gesture": "click", "element": "sheet-dismiss", "setup": True, "visible": None,
         "layout_class": None},
    ]


class _FramedWithClass(_Framed):
    """A driver that also answers its layout class."""

    answer = "compact"

    def layout_class(self):
        if self.answer == "boom":
            raise RuntimeError("no class to answer")
        return self.answer


def test_a_gestures_frame_carries_the_class_the_driver_answered(tmp_path, monkeypatch):
    import json

    from helpers import frame_ledger

    d = _make(_FramedWithClass)
    gesture_record.mark_test_start()
    d.screen = {"feed-tab"}
    d.click("feed-tab")
    d.answer = "boom"          # a class read that fails records none, the gesture still runs
    d.click("feed-tab")
    d.answer = "huge"          # not a layout class: none
    d.click("feed-tab")
    assert [e.layout_class for e in _entries(d)] == ["compact", None, None]
    # A driver that answers no class (every driver today) records none.
    plain = _make(_Framed)
    gesture_record.mark_test_start()
    plain.click("feed-tab")
    assert [e.layout_class for e in _entries(plain)] == [None]

    class _Item:
        nodeid = "tests/test_x.py::test_c"

        def iter_markers(self, name):
            return []

    d2 = _make(_FramedWithClass)
    gesture_record.mark_test_start()
    d2.click("feed-tab")
    monkeypatch.setattr(frame_ledger, "_run_file", None)
    monkeypatch.setenv("FAUNA_E2E_FRAME_LEDGER", str(tmp_path))
    frame_ledger.write(_Item(), d2, tmp_path)
    (run,) = list(tmp_path.glob("*.jsonl"))
    assert json.loads(run.read_text())["entries"][0]["layout_class"] == "compact"


def test_the_ledger_switches_off(tmp_path, monkeypatch):
    from helpers import frame_ledger

    d = _make()
    gesture_record.mark_test_start()
    d.click("feed-tab")
    monkeypatch.setattr(frame_ledger, "_run_file", None)
    monkeypatch.setenv("FAUNA_E2E_FRAME_LEDGER", "off")
    frame_ledger.write(object(), d, tmp_path)
    assert not list(tmp_path.iterdir())
