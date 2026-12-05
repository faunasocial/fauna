//! Settings search for the web SPA — the home of the long tail
//! (`docs/goal/ui/README.md` § Placement, cost and explanation, rule 9;
//! `docs/goal/ui/settings.md` § Layout & flow item 0).
//!
//! The web twin of the UniFFI `settings_search` (`libs/fauna-ffi/src/
//! settings_search.rs`): the same call over the pure
//! `fauna_client_settings_search` index + match, returning the same shape, so
//! the SPA never carries its own index or ranking.

use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::rpc::to_js;

/// One Settings-search result (`{ nav, element, label, pageTitle }` in JS;
/// `element` is `null` for a page hit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSearchHit {
    pub nav: String,
    pub element: Option<String>,
    pub label: String,
    pub page_title: String,
}

/// The hits for `query`, best first, on the sub-pages `offered_navs` names
/// (the `status` landing always offered) — the logic both bindings share.
pub(crate) fn hits(query: &str, offered_navs: &[String]) -> Vec<SettingsSearchHit> {
    let navs: Vec<&str> = offered_navs.iter().map(String::as_str).collect();
    fauna_client_settings_search::search_offered(query, &navs)
        .into_iter()
        .map(|hit| SettingsSearchHit {
            nav: hit.nav.to_string(),
            element: hit.element.map(str::to_string),
            label: hit.label,
            page_title: hit.page_title,
        })
        .collect()
}

/// Search Settings for `query`. `offeredNavs` is the set of nav slugs the
/// SPA's Settings rail shows (`account` included when the rail has it), so a
/// result never opens a sub-page this person cannot reach here (README § Offer
/// only what is possible). Returns a JS array of
/// `{ nav, element, label, pageTitle }`; a blank query returns `[]`.
#[wasm_bindgen(js_name = settingsSearch)]
pub fn settings_search(query: &str, offered_navs: Vec<String>) -> Result<JsValue, JsValue> {
    to_js(&hits(query, &offered_navs))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs under `wasm-pack test`; `run_in_browser` is configured once, in
    /// `critical_alerts`.
    #[wasm_bindgen_test::wasm_bindgen_test]
    fn receive_finds_the_mail_receive_toggle() {
        let found = hits("receive", &["mail-settings".to_string()]);
        let first = found.first().expect("a hit");
        assert_eq!(first.nav, "mail-settings");
        assert_eq!(
            first.element.as_deref(),
            Some("mail-settings-receive-toggle")
        );
        assert_eq!(first.page_title, "Mail & Calendar");
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn a_nav_left_out_of_offered_navs_is_never_a_hit() {
        let found = hits("receive", &["muted-words".to_string()]);
        assert!(found.iter().all(|h| h.nav != "mail-settings"));
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn the_js_shape_is_camel_case() {
        let value =
            settings_search("receive", vec!["mail-settings".to_string()]).expect("serializes");
        let first = js_sys::Reflect::get(&value, &JsValue::from(0)).expect("index 0");
        let title =
            js_sys::Reflect::get(&first, &JsValue::from_str("pageTitle")).expect("pageTitle");
        assert_eq!(title.as_string().as_deref(), Some("Mail & Calendar"));
    }
}
