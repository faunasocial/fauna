//! UniFFI face of Settings search — the home of the long tail
//! (`docs/goal/ui/README.md` § Placement, cost and explanation, rule 9;
//! `docs/goal/ui/settings.md` § Layout & flow item 0).
//!
//! The index and the match are the pure `fauna_client_settings_search` crate,
//! which tui and linux link directly; this is the one binding the macos, ios,
//! android and windows apps call, never a per-app copy. The web SPA's twin is
//! `fauna-wasm`'s `settingsSearch`.

/// One Settings-search result: what a result row shows and where pressing it
/// goes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SettingsSearchHit {
    /// The nav slug of the Settings sub-page to open.
    pub nav: String,
    /// The ui.yaml element id to focus on it (`None` for a page hit).
    pub element: Option<String>,
    /// The label, resolved.
    pub label: String,
    /// The title of the sub-page it sits on, resolved (equals `label` for a
    /// page hit) — the breadcrumb beside the label.
    pub page_title: String,
}

/// Search Settings for `query`, best first. `offered_navs` is the set of nav
/// slugs this app's Settings rail shows (`account` included when the rail has
/// it; the `status` landing is always offered), so a result never opens a
/// sub-page this person cannot reach here (README § Offer only what is
/// possible). Labels resolve through the shared English table, whose keys the
/// apps' own generated tables share. A blank query finds nothing.
#[uniffi::export]
pub fn settings_search(query: String, offered_navs: Vec<String>) -> Vec<SettingsSearchHit> {
    let navs: Vec<&str> = offered_navs.iter().map(String::as_str).collect();
    fauna_client_settings_search::search_offered(&query, &navs)
        .into_iter()
        .map(|hit| SettingsSearchHit {
            nav: hit.nav.to_string(),
            element: hit.element.map(str::to_string),
            label: hit.label,
            page_title: hit.page_title,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receive_finds_the_mail_receive_toggle() {
        let hits = settings_search("receive".into(), vec!["mail-settings".into()]);
        let first = hits.first().expect("a hit");
        assert_eq!(first.nav, "mail-settings");
        assert_eq!(
            first.element.as_deref(),
            Some("mail-settings-receive-toggle")
        );
        assert_eq!(first.page_title, "Mail & Calendar");
    }

    #[test]
    fn a_nav_left_out_of_offered_navs_is_never_a_hit() {
        let hits = settings_search("receive".into(), vec!["muted-words".into()]);
        assert!(hits.iter().all(|h| h.nav != "mail-settings"));
    }
}
