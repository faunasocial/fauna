"""Tests for the presentation-field lint (scripts/lint-ui-presentation.py).

Owner: docs/goal/ui/README.md § Placement, cost and explanation → *The ui.yaml
fields* (what each field means) and § Offer only what is possible (rules 2 and
6). The lint must be green on the tree's own ui.yaml, refuse the calendar
without a calendar (an *add event* control naming no possibility source), and
refuse each malformed value.
"""

import importlib.util
import sys
from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location(
    "lint_ui_presentation", ROOT / "scripts" / "lint-ui-presentation.py"
)
mod = importlib.util.module_from_spec(_spec)
sys.modules["lint_ui_presentation"] = mod
_spec.loader.exec_module(mod)

#: A calendar page in the shape of ui.yaml's `events`, every value filled.
UI = """\
pages:
  events:
    placement:
      "*": {tier: first, surface: page}
    elements:
      - page-heading
      - new-event-btn
      - calendar-item
      - error-message
    components:
      - event-form
    sub_pages:
      create_event:
        elements: [event-summary]
components:
  event-form:
    elements: [event-summary, create-event]
elements:
  page-heading: {type: text, kind: premise}
  error-message: {type: text, kind: feedback}
  calendar-item: {type: view, kind: selection}
  new-event-btn:
    type: button
    possibility: fauna_client_caldav::event_create_possibility
  create-event:
    type: button
    possibility: fauna_client_caldav::event_create_possibility
  event-summary: {type: text_input, possibility: always}
"""

CRATE = """\
pub fn event_create_possibility(read: &CalendarsReadState) -> Possibility {
    todo!()
}
"""


def _libs(tmp_path):
    src = tmp_path / "libs" / "fauna-client-caldav" / "src"
    src.mkdir(parents=True, exist_ok=True)
    (src / "calendars_read.rs").write_text(CRATE)
    return tmp_path / "libs"


def _lint(tmp_path, text=UI):
    lint = mod.Lint(yaml.safe_load(text), libs=_libs(tmp_path))
    lint.run()
    return lint.findings


def _refusals(findings):
    return [f for arm, items in findings.items() if arm != "hidden" for f in items]


def test_green_on_the_trees_own_ui_yaml():
    with mod.UI_YAML.open(encoding="utf-8") as fh:
        ui = yaml.load(fh, Loader=mod._YAML_LOADER)
    lint = mod.Lint(ui)
    lint.run()
    assert _refusals(lint.findings) == []


def test_the_filled_fixture_is_green(tmp_path):
    assert _refusals(_lint(tmp_path)) == []


def test_the_calendar_without_a_calendar_is_refused(tmp_path):
    """The blind alley the lint exists for: *add event* with no possibility source."""
    text = UI.replace(
        "  new-event-btn:\n    type: button\n    possibility: fauna_client_caldav::event_create_possibility\n",
        "  new-event-btn:\n    type: button\n",
    )
    findings = _lint(tmp_path, text)
    assert len(findings["alleys"]) == 1
    assert "`new-event-btn` (button)" in findings["alleys"][0]


def test_a_control_reached_through_a_component_is_held_too(tmp_path):
    text = UI.replace(
        "  create-event:\n    type: button\n    possibility: fauna_client_caldav::event_create_possibility\n",
        "  create-event:\n    type: button\n",
    )
    findings = _lint(tmp_path, text)
    assert findings["alleys"] == [
        "events: `create-event` (button) (via event-form) names no possibility source — "
        "its shared-Rust predicate, or `always`"
    ]


def test_a_predicate_that_is_no_pub_fn_is_refused(tmp_path):
    text = UI.replace("event_create_possibility\n  create-event", "event_create_possibilty\n  create-event")
    findings = _lint(tmp_path, text)
    assert any("no `pub fn`" in f and "new-event-btn" in f for f in findings["schema"])


def test_a_predicate_outside_shared_rust_is_refused(tmp_path):
    text = UI.replace(
        "possibility: fauna_client_caldav::event_create_possibility\n  create-event",
        "possibility: fauna_tui::events::create_possibility\n  create-event",
    )
    findings = _lint(tmp_path, text)
    assert any("no crate under libs/" in f for f in findings["schema"])


def test_a_display_element_without_a_kind_is_refused(tmp_path):
    findings = _lint(tmp_path, UI.replace("calendar-item: {type: view, kind: selection}", "calendar-item: {type: view}"))
    assert findings["kind"] == ["events: `calendar-item` (view) has no kind"]
    findings = _lint(tmp_path, UI.replace("kind: selection", "kind: decoration"))
    assert any("calendar-item.kind is 'decoration'" in f for f in findings["schema"])


def test_placement_resolves_by_id_component_or_star_and_fits_its_tier(tmp_path):
    no_star = UI.replace('      "*": {tier: first, surface: page}\n', "      page-heading: {tier: first, surface: page}\n")
    placed = _lint(tmp_path, no_star)["placement"]
    assert "events: `new-event-btn` is placed nowhere" in placed
    assert "events/create_event: `event-summary` is placed nowhere" in placed
    assert not any("page-heading" in f for f in placed)
    by_component = no_star.replace(
        "      page-heading: {tier: first, surface: page}\n",
        "      page-heading: {tier: first, surface: page}\n      event-form: {tier: back, surface: disclosure}\n",
    )
    placed = _lint(tmp_path, by_component)["placement"]
    assert not any("(via event-form)" in f for f in placed)
    mismatched = UI.replace("{tier: first, surface: page}", "{tier: settings, surface: overflow}")
    assert any("surface `overflow` sits in tier `back`" in f for f in _lint(tmp_path, mismatched)["schema"])
    # A per-class tier names ratified classes, each tier fitting the surface.
    per_class = UI.replace("{tier: first, surface: page}", "{tier: {default: first, compact: back}, surface: disclosure}")
    assert any("sits in tier `back`, not `first`" in f for f in _lint(tmp_path, per_class)["schema"])
    good_class = UI.replace("{tier: first, surface: page}", "{tier: {default: back, compact: back}, surface: disclosure}")
    assert _lint(tmp_path, good_class)["schema"] == []
    bad_class = UI.replace("{tier: first, surface: page}", "{tier: {tiny: first}, surface: page}")
    assert any("layout class(es) ['tiny']" in f for f in _lint(tmp_path, bad_class)["schema"])
    # A settings-tier element names the Settings sub-page it becomes a row of.
    to_settings = UI.replace(
        '"*": {tier: first, surface: page}',
        '"*": {tier: first, surface: page}\n      calendar-item: {tier: settings, surface: events}',
    )
    assert _lint(tmp_path, to_settings)["schema"] == []
    nowhere = to_settings.replace("surface: events}", "surface: no-such-page}")
    assert any("or the key of a Settings sub-page" in f for f in _lint(tmp_path, nowhere)["schema"])
    stray = UI.replace('"*": {tier: first', "nope: {tier: first")
    assert any("`nope` is no element or component" in f for f in _lint(tmp_path, stray)["schema"])


def test_shown_when_names_a_switch_on_the_same_page_and_is_listed(tmp_path):
    text = UI.replace("      - error-message\n", "      - error-message\n      - mail-enabled\n") + (
        "  mail-enabled: {type: toggle, possibility: always}\n"
    )
    governed = text.replace("calendar-item: {type: view, kind: selection}",
                            "calendar-item: {type: view, kind: selection, shown_when: mail-enabled}")
    findings = _lint(tmp_path, governed)
    assert _refusals(findings) == []
    assert findings["hidden"] == ["events: calendar-item — shown when mail-enabled"]
    not_a_switch = text.replace("calendar-item: {type: view, kind: selection}",
                                "calendar-item: {type: view, kind: selection, shown_when: page-heading}")
    assert any("not a switch" in f for f in _lint(tmp_path, not_a_switch)["schema"])
    # The switch moved to another page: a governing switch sits on the same surface.
    elsewhere = governed.replace("      - mail-enabled\n", "").replace(
        "pages:\n",
        'pages:\n  other:\n    placement: {"*": {tier: first, surface: page}}\n'
        "    elements: [mail-enabled]\n",
        1,
    )
    assert any("not on this page" in f for f in _lint(tmp_path, elsewhere)["schema"])


#: The fixture page with one governed element: `calendar-item` shows only when
#: the page's `calendars-enabled` switch is on.
GOVERNED = UI.replace("      - error-message\n", "      - error-message\n      - calendars-enabled\n").replace(
    "calendar-item: {type: view, kind: selection}",
    "calendar-item: {type: view, kind: selection, shown_when: calendars-enabled}",
) + "  calendars-enabled: {type: toggle, possibility: always}\n"


def _snap(page: str) -> dict:
    return yaml.safe_load("pages:\n" + page)


def _conform(tmp_path, snapshots, text=GOVERNED):
    lint = mod.Lint(yaml.safe_load(text), libs=_libs(tmp_path), snapshots=snapshots)
    lint.run()
    return lint.findings


def test_a_snapshot_listing_a_governed_element_silently_is_refused(tmp_path):
    """No entry is the claim that the app paints it unconditionally."""
    snap = _snap("  events:\n    elements: [calendars-enabled, calendar-item]\n")
    findings = _conform(tmp_path, {"web": snap})
    assert len(findings["conformance"]) == 1
    assert "ui-actual-web.yaml pages.events: lists `calendar-item`" in findings["conformance"][0]
    assert "web paints it unconditionally" in findings["conformance"][0]


def test_a_conforming_snapshot_and_a_declared_gap_are_listed_not_refused(tmp_path):
    hides = _snap(
        "  events:\n    elements: [calendars-enabled, calendar-item]\n"
        "    shown_when: {calendar-item: calendars-enabled}\n"
    )
    # Declared on the page, listed on a sub-page: the page's entry covers it.
    gap = _snap(
        "  events:\n    elements: [calendars-enabled]\n    shown_when: {calendar-item: painted}\n"
        "    sub_pages:\n      sidebar:\n        conditional: [calendar-item]\n"
    )
    findings = _conform(tmp_path, {"tui": hides, "linux": gap})
    assert _refusals(findings) == []
    assert "tui events: calendar-item — hidden until calendars-enabled" in findings["hidden"]
    assert (
        "linux events/sidebar: calendar-item — still painted whatever calendars-enabled (gap)"
        in findings["hidden"]
    )


def test_a_wrong_switch_or_a_stray_entry_is_refused(tmp_path):
    wrong = _snap("  events:\n    elements: [calendar-item]\n    shown_when: {calendar-item: mail-enabled}\n")
    assert any("shown when 'mail-enabled' here" in f for f in _conform(tmp_path, {"ios": wrong})["conformance"])
    ungoverned = _snap("  events:\n    elements: [page-heading]\n    shown_when: {page-heading: calendars-enabled}\n")
    assert any(
        "governs `page-heading` by nothing" in f for f in _conform(tmp_path, {"ios": ungoverned})["conformance"]
    )
    unlisted = _snap("  events:\n    elements: [page-heading]\n    shown_when: {calendar-item: painted}\n")
    assert any("lists no `calendar-item`" in f for f in _conform(tmp_path, {"ios": unlisted})["conformance"])
    malformed = _snap("  events:\n    elements: [page-heading]\n    shown_when: calendar-item\n")
    assert any("write a map" in f for f in _conform(tmp_path, {"ios": malformed})["conformance"])


def test_an_app_that_does_not_paint_the_element_owes_no_entry(tmp_path):
    """Absent is a parity gap, ui-actual-lint's — not a conformance claim."""
    snap = _snap("  events:\n    elements: [calendars-enabled]\n    missing: [calendar-item]\n")
    assert _refusals(_conform(tmp_path, {"android": snap})) == []


def test_the_trees_own_snapshots_conform():
    with mod.UI_YAML.open(encoding="utf-8") as fh:
        ui = yaml.load(fh, Loader=mod._YAML_LOADER)
    snapshots = mod.load_snapshots()
    if not snapshots:
        # The public tree drop-paths every ui-actual snapshot (the publish
        # allowlist's ui-actual decision), so there is nothing to conform there;
        # the dev tree holds all of them and the assertion below binds.
        pytest.skip("no ui-actual snapshots in this tree (the public clone)")
    assert set(snapshots) == set(mod.APPS)
    lint = mod.Lint(ui, snapshots=snapshots)
    lint.run()
    assert lint.findings["conformance"] == []


# --- the strings arm: a kind on every string of en.yaml -----------------------

STRINGS = """\
common:
  cancel: Cancel
  'no': 'No'
  load_failed: Failed to load
"""

KINDS_OK = """\
common.cancel: premise
common.no: premise
common.load_failed: feedback
"""


def test_strings_green_on_the_trees_own_files():
    findings, counts = mod.string_kind_findings(
        mod.STRINGS.read_text(encoding="utf-8"), mod.STRING_KINDS.read_text(encoding="utf-8")
    )
    assert findings == []
    assert sum(counts.values()) > 0


def test_strings_accepts_a_marked_file():
    findings, counts = mod.string_kind_findings(STRINGS, KINDS_OK)
    assert findings == []
    assert counts["premise"] == 2 and counts["feedback"] == 1


def test_strings_refuses_a_string_with_no_kind():
    findings, _ = mod.string_kind_findings(STRINGS + "  retry: Retry\n", KINDS_OK)
    assert findings == [
        "`common.retry` has no kind: add `common.retry: <kind>` to i18n/string-kinds.yaml"
    ]


def test_strings_refuses_a_kind_outside_the_six():
    findings, _ = mod.string_kind_findings(STRINGS, KINDS_OK.replace("feedback", "error"))
    assert len(findings) == 1 and "common.load_failed" in findings[0] and "'error'" in findings[0]


def test_strings_refuses_a_line_naming_no_string():
    findings, _ = mod.string_kind_findings(STRINGS, KINDS_OK + "common.gone: premise\n")
    assert findings == ["i18n/string-kinds.yaml names `common.gone`, which is no string of en.yaml"]


def test_strings_refuses_a_nested_kinds_file():
    findings, _ = mod.string_kind_findings(STRINGS, "common:\n  cancel: premise\n")
    assert findings == ["i18n/string-kinds.yaml must be one flat map of dotted key to kind"]


def test_strings_arm_alone_reads_no_ui_yaml(tmp_path, capsys):
    (tmp_path / "en.yaml").write_text(STRINGS)
    (tmp_path / "kinds.yaml").write_text(KINDS_OK)
    rc = mod.main([
        "--report", "strings", "--ui", str(tmp_path / "absent.yaml"),
        "--strings", str(tmp_path / "en.yaml"), "--string-kinds", str(tmp_path / "kinds.yaml"),
    ])
    assert rc == 0
    assert "strings: 0 finding(s)" in capsys.readouterr().out


# ── explain: the explain component's per-view cap (docs/goal/ui/README.md
#    § Placement, cost and explanation, rule 8) ──


def _with_explain(ids, sub=False):
    """The fixture with an `explain:` list on the events page, or on its sub-page."""
    listed = "[" + ", ".join(ids) + "]"
    if not sub:
        return UI.replace("    placement:\n", f"    explain: {listed}\n    placement:\n", 1)
    return UI.replace("      create_event:\n", f"      create_event:\n        explain: {listed}\n", 1)


def test_three_explained_elements_in_one_view_are_green(tmp_path):
    findings = _lint(tmp_path, _with_explain(["new-event-btn", "calendar-item", "create-event"]))
    assert findings["explain"] == []


def test_a_fourth_explain_control_in_one_view_is_refused(tmp_path):
    """The cap: over 3, the page needs rewording, not more explain controls."""
    findings = _lint(
        tmp_path, _with_explain(["new-event-btn", "calendar-item", "create-event", "page-heading"])
    )
    assert len(findings["explain"]) == 1
    assert "events" in findings["explain"][0] and "4 explain controls" in findings["explain"][0]


def test_an_explained_element_not_on_its_view_is_refused(tmp_path):
    findings = _lint(tmp_path, _with_explain(["feed-compose-button"]))
    assert findings["explain"] == [
        "events: `feed-compose-button` is explained here but is not on this view"
    ]


def test_a_sub_page_is_its_own_view_for_the_cap(tmp_path):
    findings = _lint(tmp_path, _with_explain(["event-summary"], sub=True))
    assert findings["explain"] == []
