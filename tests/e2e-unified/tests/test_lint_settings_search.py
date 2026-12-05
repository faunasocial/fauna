"""tier_1: `scripts/lint-settings-search.py` reds on a setting nobody can find.

Settings search finds every settings-tier element (docs/goal/ui/README.md
§ Placement, cost and explanation, rule 9); its index is the one data file
libs/fauna-client-settings-search/src/index.txt. These tests run the lint's
own function against synthetic ui.yaml trees and the real one — no binary, no
driver, no build. Each is anchored on one rule, so a regression in any single
rule fails exactly one test.
"""

import importlib.util
import os

import pytest

pytestmark = pytest.mark.tier_1

_REPO = os.path.normpath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
_SCRIPT = os.path.join(_REPO, "scripts", "lint-settings-search.py")


def _load():
    spec = importlib.util.spec_from_file_location("lint_settings_search", _SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


lint_mod = _load()


SETTINGS = {"tier": "settings", "surface": "mail-x"}
FIRST = {"tier": "first", "surface": "page"}


def _ui(extra_element=None, extra_type="text_input", extra_placement=None):
    """A Settings sub-page whose every element sits at tier `settings` (`"*"`),
    but for the nav-back, which is chrome at tier `first`."""
    elements = ["page-heading", "mail-x-toggle", "settings-nav-back"]
    registry = {
        "page-heading": {"type": "text"},
        "settings-nav-back": {"type": "button"},
        "mail-x-toggle": {"type": "toggle"},
        "mail-x-button": {"type": "button"},
    }
    placement = {"*": SETTINGS, "settings-nav-back": {"tier": "first", "surface": "nav-bar"}}
    if extra_element:
        elements.append(extra_element)
        registry[extra_element] = {"type": extra_type}
        if extra_placement:
            placement[extra_element] = extra_placement
    page = {"elements": elements, "placement": placement}
    return {"pages": {"mail-x": page}, "elements": registry}


def _entries(*lines):
    return [dict(line=i + 1, **e) for i, e in enumerate(lines)]


PAGE = {"kind": "page", "nav": "mail-x", "page": "mail-x", "element": None}
TOGGLE = {"kind": "setting", "nav": "mail-x", "page": "mail-x", "element": "mail-x-toggle"}


def test_a_fully_indexed_page_is_clean():
    assert lint_mod.lint(_ui(), _entries(PAGE, TOGGLE)) == []


def test_a_value_control_with_no_index_line_reds():
    findings = lint_mod.lint(_ui("mail-x-new-input"), _entries(PAGE, TOGGLE))
    assert len(findings) == 1 and "`mail-x-new-input`" in findings[0]


def test_a_button_at_tier_settings_with_no_index_line_reds():
    findings = lint_mod.lint(_ui("mail-x-reset-button", "button"), _entries(PAGE, TOGGLE))
    assert len(findings) == 1 and "`mail-x-reset-button` (button)" in findings[0]


def test_a_value_control_at_tier_first_is_owed_no_line():
    ui = _ui("mail-x-quick-toggle", "toggle", FIRST)
    assert lint_mod.lint(ui, _entries(PAGE, TOGGLE)) == []


def test_a_per_class_tier_naming_settings_counts():
    per_class = {"tier": {"compact": "settings", "default": "first"}, "surface": "mail-x"}
    findings = lint_mod.lint(_ui("mail-x-wide-select", "select", per_class), _entries(PAGE, TOGGLE))
    assert len(findings) == 1 and "`mail-x-wide-select`" in findings[0]


def test_a_display_element_at_tier_settings_is_owed_no_line():
    assert lint_mod.lint(_ui("mail-x-status-text", "text"), _entries(PAGE, TOGGLE)) == []


def test_a_component_control_takes_the_tier_of_its_component():
    ui = _ui()
    ui["components"] = {"mail-x-panel": {"elements": ["mail-x-panel-button"]}}
    ui["elements"]["mail-x-panel-button"] = {"type": "button"}
    page = ui["pages"]["mail-x"]
    page["components"] = ["mail-x-panel"]
    page["placement"]["mail-x-panel"] = FIRST
    assert lint_mod.lint(ui, _entries(PAGE, TOGGLE)) == []
    page["placement"]["mail-x-panel"] = SETTINGS
    findings = lint_mod.lint(ui, _entries(PAGE, TOGGLE))
    assert len(findings) == 1 and "`mail-x-panel-button`" in findings[0]


def test_a_within_line_covers_a_flow_control():
    within = {"kind": "within", "nav": "mail-x", "page": "mail-x", "element": "mail-x-new-input"}
    assert lint_mod.lint(_ui("mail-x-new-input"), _entries(PAGE, TOGGLE, within)) == []


def test_a_settings_sub_page_with_no_page_line_reds():
    findings = lint_mod.lint(_ui(), _entries(TOGGLE))
    assert any("sub-page `mail-x`" in f for f in findings)


def test_an_index_line_naming_an_unlisted_element_reds():
    stray = {"kind": "setting", "nav": "mail-x", "page": "mail-x", "element": "mail-x-button"}
    findings = lint_mod.lint(_ui(), _entries(PAGE, TOGGLE, stray))
    assert findings == ["index.txt:3: `mail-x-button` is not listed on page `mail-x`"]


def test_an_index_line_naming_no_page_reds():
    ghost = {"kind": "page", "nav": "gone", "page": "gone", "element": None}
    findings = lint_mod.lint(_ui(), _entries(PAGE, TOGGLE, ghost))
    assert findings == ["index.txt:3: page `gone` is not a ui.yaml page"]


def test_the_real_ui_yaml_and_index_are_clean():
    assert lint_mod.main([]) == 0


CONSTANTS = {"mail-x-toggle": "mailXToggle"}
APPLE_TOGGLE = {"line": 2, **TOGGLE}


def test_an_apple_view_painting_a_setting_without_its_target_reds():
    sources = {"FaunaKit/Views/MailX.swift": "Toggle(\"x\", isOn: $on)\n    .accessibilityIdentifier(Ids.mailXToggle)\n"}
    findings = lint_mod.lint_apple([APPLE_TOGGLE], CONSTANTS, sources)
    assert len(findings) == 1 and "FaunaKit/Views/MailX.swift" in findings[0]
    assert "`mail-x-toggle`" in findings[0]


def test_an_apple_view_carrying_the_target_is_clean():
    sources = {"FaunaKit/Views/MailX.swift": ".accessibilityIdentifier(Ids.mailXToggle)\n.settingsSearchTarget(Ids.mailXToggle)\n"}
    assert lint_mod.lint_apple([APPLE_TOGGLE], CONSTANTS, sources) == []


def test_a_setting_no_apple_view_paints_is_owed_nothing():
    sources = {"FaunaKit/Views/Other.swift": ".accessibilityIdentifier(Ids.mailXToggleExtra)\n"}
    assert lint_mod.lint_apple([APPLE_TOGGLE], CONSTANTS, sources) == []


def test_the_real_apple_tree_names_settings_it_paints():
    """The real tree has Apple-painted settings for rule 4 to hold."""
    constants = lint_mod.apple_constants(lint_mod.APPLE_IDS.read_text())
    sources = lint_mod.apple_sources()
    assert any(".settingsSearchTarget(Ids." in t for t in sources.values())
    assert constants.get("personalization-share-signals-toggle") == "personalizationShareSignalsToggle"


ANDROID_CONSTANTS = {"mail-x-toggle": "MAIL_X_TOGGLE"}


def test_an_android_screen_painting_a_setting_without_its_target_reds():
    sources = {"main/java/MailX.kt": "Switch(modifier = Modifier.testTag(Ids.MAIL_X_TOGGLE))\n"}
    findings = lint_mod.lint_android([APPLE_TOGGLE], ANDROID_CONSTANTS, sources)
    assert len(findings) == 1 and "main/java/MailX.kt" in findings[0]
    assert "`mail-x-toggle`" in findings[0]


def test_an_android_screen_carrying_the_target_is_clean():
    sources = {"main/java/MailX.kt": (
        "Modifier.testTag(Ids.MAIL_X_TOGGLE)\n"
        "    .settingsSearchTarget(\n        Ids.MAIL_X_TOGGLE,\n        enabled = on,\n    )\n")}
    assert lint_mod.lint_android([APPLE_TOGGLE], ANDROID_CONSTANTS, sources) == []


def test_a_setting_no_android_screen_paints_is_owed_nothing():
    sources = {"main/java/Other.kt": "Modifier.testTag(Ids.MAIL_X_TOGGLE_EXTRA)\n"}
    assert lint_mod.lint_android([APPLE_TOGGLE], ANDROID_CONSTANTS, sources) == []


def test_android_sources_skip_tests_and_generated_code(tmp_path):
    for rel in ("main/A.kt", "test/B.kt", "androidTest/C.kt", "main/kotlin/social/fauna/generated/D.kt"):
        (tmp_path / rel).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / rel).write_text("x")
    assert list(lint_mod.android_sources(tmp_path)) == ["main/A.kt"]
