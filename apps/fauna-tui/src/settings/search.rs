//! Settings search on the Status landing — the home of the long tail
//! (`docs/goal/ui/README.md` § Placement, cost and explanation, rule 9;
//! `settings.md` § Layout & flow item 0).
//!
//! The index and the match are shared Rust (`fauna_client_settings_search`);
//! this file only paints the field and its results and turns a result into a
//! navigation. A result carries its target (nav slug + element id), never a
//! position: a keystroke between paint and press re-ranks the list.

use fauna_client_settings_search as search;
use fauna_i18n::strings::settings as t;
use fauna_ui_ids as ids;

use super::{Action, SettingsField, SettingsState};
use crate::app::App;
use crate::element::{Element, Field, Gesture};

/// The Settings rail row key a search entry's sub-page is opened by: the
/// ui.yaml page key, or the nav slug for a sub-page realized from the
/// `settings` page itself (ui.yaml `navigation.sub_page_nav_rows`).
fn rail_key(entry: &search::Entry) -> &'static str {
    if entry.page == "settings" {
        entry.nav
    } else {
        entry.page
    }
}

/// Whether `entry`'s sub-page is one the rail in `rail` offers. The landing
/// itself (`status`) and the Account row (which keeps its older id) are always
/// there.
fn offered(entry: &search::Entry, rail: &[Element]) -> bool {
    match entry.nav {
        "status" => true,
        "account" => rail.iter().any(|e| e.id == ids::ACCOUNT_SETTINGS_LINK),
        _ => {
            let id = format!("{}[{}]", ids::SETTINGS_NAV_ROW, rail_key(entry));
            rail.iter().any(|e| e.id == id)
        }
    }
}

/// The search block: the field, then one result row per match, or the empty
/// line for a non-blank query that matches nothing. `rail` is the landing's
/// painted rail, so a result never opens a sub-page this build does not offer
/// (README § Offer only what is possible).
pub(super) fn elements(state: &SettingsState, rail: &[Element]) -> Vec<Element> {
    let mut els = vec![
        Element::input(
            ids::SETTINGS_SEARCH_INPUT,
            state.search_query.clone(),
            Field::Settings(SettingsField::SearchQuery),
        )
        .labelled(t::search::LABEL),
    ];
    if state.search_query.trim().is_empty() {
        return els;
    }
    let hits = search::search_with(
        &state.search_query,
        search::index(),
        search::english,
        |entry| offered(entry, rail),
    );
    if hits.is_empty() {
        els.push(Element::label(ids::SETTINGS_SEARCH_EMPTY, t::search::EMPTY));
        return els;
    }
    // Indexed by rank: the one id repeated, best first (the
    // `pending-action-cancel-button` shape).
    for hit in hits {
        let row = Element::gesture_button(
            ids::SETTINGS_SEARCH_RESULT,
            hit.label.clone(),
            true,
            Gesture::Settings(Action::OpenSearchResult {
                nav: hit.nav.to_string(),
                element: hit.element.map(str::to_string),
            }),
        )
        .attr("nav", hit.nav);
        let row = match hit.element {
            Some(target) => row.attr("target", target).labelled(hit.page_title),
            None => row,
        };
        els.push(row.nav());
    }
    els
}

/// A result was activated: open its sub-page (the agent's nav path, so the
/// page's own hydrate runs) and owe the focus to its setting, which lands as
/// soon as the element is painted ([`settle_focus`]).
pub(super) fn open(app: &mut App, nav: String, element: Option<String>) -> Option<super::Op> {
    app.settings.search_query.clear();
    let op = super::route_subpage(&mut app.settings, Some(&nav), None);
    app.settings.search_focus = element;
    settle_focus(app);
    op
}

/// Land an owed search focus once its element is on the page. Called after
/// every Settings fold: a sub-page that hydrates paints its controls only when
/// the hydrate's outcome arrives. Dropped once the person has left Settings.
pub(crate) fn settle_focus(app: &mut App) {
    let Some(target) = app.settings.search_focus.clone() else {
        return;
    };
    if app.page != crate::pages::Page::Settings {
        app.settings.search_focus = None;
        return;
    }
    if let Some(at) = app.page_elements().iter().position(|e| e.id == target)
        && app.focus_page_element(at)
    {
        app.settings.search_focus = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Page;

    fn landing(query: &str) -> Vec<Element> {
        let mut state = SettingsState::default();
        super::super::set_field(&mut state, SettingsField::SearchQuery, query.into());
        super::super::root::root_elements(&state)
    }

    fn results(els: &[Element]) -> Vec<&Element> {
        els.iter()
            .filter(|e| e.id == ids::SETTINGS_SEARCH_RESULT)
            .collect()
    }

    fn attr<'a>(e: &'a Element, k: &str) -> Option<&'a str> {
        e.attrs
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn the_field_sits_first_under_the_heading_and_a_blank_query_shows_nothing_else() {
        let els = landing("");
        assert_eq!(els[0].id, ids::PAGE_HEADING);
        assert_eq!(els[1].id, ids::SETTINGS_SEARCH_INPUT);
        assert!(results(&els).is_empty());
        assert!(els.iter().all(|e| e.id != ids::SETTINGS_SEARCH_EMPTY));
    }

    #[test]
    fn a_label_word_lists_the_setting_first_with_its_target() {
        // The label is "Play audio & video externally".
        let els = landing("audio externally");
        let first = *results(&els).first().expect("a result");
        assert_eq!(attr(first, "nav"), Some("tui-settings"));
        assert_eq!(
            attr(first, "target"),
            Some(ids::TUI_SETTINGS_EXTERNAL_MEDIA)
        );
    }

    #[test]
    fn a_query_matching_nothing_says_so() {
        let els = landing("zzqqxx");
        assert!(results(&els).is_empty());
        assert!(els.iter().any(|e| e.id == ids::SETTINGS_SEARCH_EMPTY));
    }

    #[test]
    fn every_result_opens_a_sub_page_route_subpage_answers() {
        // "a" starts a word of nearly every label; each hit's nav must be a slug
        // `route_subpage` answers, never its unknown-id fallback.
        let els = landing("a");
        assert!(results(&els).len() > 10);
        for row in results(&els) {
            let nav = attr(row, "nav").unwrap().to_string();
            let mut state = SettingsState::default();
            super::super::route_subpage(&mut state, Some(&nav), None);
            assert!(
                nav == "status" || state.sub != super::super::SubPage::Root,
                "result nav {nav:?} lands on the unknown-id fallback"
            );
        }
    }

    #[test]
    fn opening_a_result_lands_on_its_sub_page_with_the_focus_on_the_setting() {
        let mut app = crate::app::tests::authed_app();
        app.page = Page::Settings;
        app.settings.search_query = "external".into();
        // tui-settings renders from local prefs: no hydrate op to run.
        let _op = super::super::apply_local(
            &mut app,
            Action::OpenSearchResult {
                nav: "tui-settings".into(),
                element: Some(ids::TUI_SETTINGS_EXTERNAL_MEDIA.into()),
            },
        );
        assert_eq!(app.settings.sub, super::super::SubPage::TuiSettings);
        assert_eq!(
            app.focused().map(|e| e.id),
            Some(ids::TUI_SETTINGS_EXTERNAL_MEDIA.to_string())
        );
        assert_eq!(app.settings.search_focus, None, "the owed focus landed");
        assert!(app.settings.search_query.is_empty(), "the query is cleared");
    }

    #[test]
    fn an_owed_focus_waits_for_its_element_and_drops_off_settings() {
        let mut app = crate::app::tests::test_app();
        app.page = Page::Settings;
        app.settings.search_focus = Some("not-painted-yet".into());
        settle_focus(&mut app);
        assert_eq!(
            app.settings.search_focus.as_deref(),
            Some("not-painted-yet")
        );
        app.page = Page::Feed;
        settle_focus(&mut app);
        assert_eq!(app.settings.search_focus, None);
    }
}
