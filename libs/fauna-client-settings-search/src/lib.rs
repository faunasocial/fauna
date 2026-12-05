//! Settings search — the home of the long tail.
//!
//! The product rule that every choice has app UI produces hundreds of
//! settings; a first view holds a handful, Settings with search a thousand
//! (`docs/goal/ui/README.md` § Placement, cost and explanation, rule 9). This
//! crate is the one answer every app gives to "type a word, get the setting":
//!
//! * [`index`] — every Settings sub-page and every settings-tier control, read
//!   from `index.txt`, the one data file the `settings-search-lint` also holds
//!   ui.yaml to, so a control added to a Settings page without an entry reds
//!   the lint rather than silently becoming unfindable;
//! * [`search`] — the match: every word of the query must start a word of the
//!   entry's label or of the words of its explanation (rule 9: "by label and
//!   by the words of its explanation"), case-insensitive; label hits rank above
//!   explanation hits, whole words above prefixes, then index order.
//!
//! A [`Hit`] carries the nav slug and the element id, so the app opens the
//! sub-page and puts the focus on the setting in place.

use std::sync::OnceLock;

/// The index file, compiled in.
pub const INDEX_TXT: &str = include_str!("index.txt");

/// The gated-feature registry members' own index lines, each compiled in only
/// under the crate feature of its member's name — `index.txt` ships in every
/// artifact, so a line naming a member's id there would ship it in a store-safe
/// build too.
pub const GATED_INDEX_TXTS: &[&str] = &[
    #[cfg(feature = "payments")]
    include_str!("index-payments.txt"),
    #[cfg(feature = "p2p-share")]
    include_str!("index-p2p-share.txt"),
];

/// Every compiled-in index text: `index.txt`, then each enabled member's file.
fn index_texts() -> impl Iterator<Item = &'static str> {
    std::iter::once(INDEX_TXT).chain(GATED_INDEX_TXTS.iter().copied())
}

/// What an index line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Settings sub-page: a hit opens it.
    Page,
    /// A settings-tier control: a hit opens its sub-page with the focus on it.
    Setting,
    /// A control reached through a flow, a row or another control. Never a
    /// hit; the line records that the choice was made (the lint reads it).
    Within,
}

/// One index line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    /// The two-element nav slug that opens the sub-page.
    pub nav: &'static str,
    /// The ui.yaml page key the element sits on.
    pub page: &'static str,
    /// The ui.yaml element id (`None` on a page line).
    pub element: Option<&'static str>,
    /// The i18n key of the label (a page: its title).
    pub label: Option<&'static str>,
    /// The i18n key of its explanation.
    pub explanation: Option<&'static str>,
}

/// A malformed index line — a build-time defect the crate's own test catches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub reason: &'static str,
}

fn dash(field: &'static str) -> Option<&'static str> {
    (field != "-").then_some(field)
}

/// Parse an index text (the format `index.txt` documents in its header).
pub fn parse(text: &'static str) -> Result<Vec<Entry>, ParseError> {
    let mut out = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&'static str> = line.split_whitespace().collect();
        let err = |reason| ParseError {
            line: n + 1,
            reason,
        };
        if cols.len() != 6 {
            return Err(err("expected six columns"));
        }
        let kind = match cols[0] {
            "page" => Kind::Page,
            "setting" => Kind::Setting,
            "within" => Kind::Within,
            _ => return Err(err("kind is not page, setting or within")),
        };
        let entry = Entry {
            kind,
            nav: cols[1],
            page: cols[2],
            element: dash(cols[3]),
            label: dash(cols[4]),
            explanation: dash(cols[5]),
        };
        match kind {
            Kind::Page if entry.element.is_some() => {
                return Err(err("a page line names no element"));
            }
            Kind::Page | Kind::Setting if entry.label.is_none() => {
                return Err(err("a page or setting line needs a label"));
            }
            Kind::Setting | Kind::Within if entry.element.is_none() => {
                return Err(err("a setting or within line needs an element"));
            }
            _ => {}
        }
        out.push(entry);
    }
    Ok(out)
}

/// The compiled-in index. Panics only on a malformed `index.txt`, which the
/// crate's own test refuses before it can ship.
pub fn index() -> &'static [Entry] {
    static INDEX: OnceLock<Vec<Entry>> = OnceLock::new();
    INDEX.get_or_init(|| {
        index_texts()
            .flat_map(|text| parse(text).expect("index.txt parses"))
            .collect()
    })
}

/// The English resolver: the shared `fauna_i18n` table. An app with a
/// localized table passes its own lookup to [`search_with`].
pub fn english(key: &str) -> Option<String> {
    fauna_i18n::strings::lookup(key).map(str::to_string)
}

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// What it opens.
    pub kind: Kind,
    /// The nav slug of the sub-page to open.
    pub nav: &'static str,
    /// The element to focus on it (`None` for a page hit).
    pub element: Option<&'static str>,
    /// The label, resolved.
    pub label: String,
    /// The title of the sub-page it sits on, resolved — the breadcrumb a
    /// result row shows beside the label. Equals `label` for a page hit.
    pub page_title: String,
}

/// The words of a text: lowercased runs of letters and digits, with
/// `{placeholder}` spans dropped (they are not words the person reads).
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_placeholder = false;
    for ch in text.chars() {
        if ch == '{' {
            in_placeholder = true;
        } else if ch == '}' {
            in_placeholder = false;
            cur.clear();
            continue;
        }
        if in_placeholder {
            continue;
        }
        if ch.is_alphanumeric() {
            cur.extend(ch.to_lowercase());
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// How one query word meets one text's words: 2 a whole word, 1 a prefix.
fn meet(query_word: &str, text_words: &[String]) -> u32 {
    let mut best = 0;
    for w in text_words {
        if w == query_word {
            return 2;
        }
        if w.starts_with(query_word) {
            best = 1;
        }
    }
    best
}

/// Search the compiled-in index in English.
pub fn search(query: &str) -> Vec<Hit> {
    search_with(query, index(), english, |_| true)
}

/// Search `entries` for `query`, resolving i18n keys with `resolve` and
/// keeping only entries `offered` answers true for — an app passes the
/// sub-pages its Settings rail shows, so a result never opens what this
/// person cannot reach here (README § Offer only what is possible).
///
/// Every word of the query must start a word of the label or of the
/// explanation. A blank query finds nothing. Ranked by: every query word in
/// the label first, then the sum of the per-word scores (label whole word 6,
/// label prefix 4, explanation whole word 2, explanation prefix 1), then index
/// order.
pub fn search_with(
    query: &str,
    entries: &[Entry],
    resolve: impl Fn(&str) -> Option<String>,
    offered: impl Fn(&Entry) -> bool,
) -> Vec<Hit> {
    let query_words = words(query);
    if query_words.is_empty() {
        return Vec::new();
    }
    let title_of = |nav: &str| {
        entries
            .iter()
            .find(|e| e.kind == Kind::Page && e.nav == nav)
            .and_then(|e| e.label)
            .and_then(&resolve)
    };
    let mut scored: Vec<(bool, u32, usize, Hit)> = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        if entry.kind == Kind::Within || !offered(entry) {
            continue;
        }
        let Some(label) = entry.label.and_then(&resolve) else {
            continue;
        };
        let label_words = words(&label);
        let explanation_words = entry
            .explanation
            .and_then(&resolve)
            .map(|t| words(&t))
            .unwrap_or_default();
        let mut score = 0;
        let mut all_in_label = true;
        let mut matched = true;
        for q in &query_words {
            let in_label = meet(q, &label_words);
            let in_explanation = meet(q, &explanation_words);
            if in_label > 0 {
                score += 2 + in_label * 2;
            } else if in_explanation > 0 {
                all_in_label = false;
                score += in_explanation;
            } else {
                matched = false;
                break;
            }
        }
        if !matched {
            continue;
        }
        let page_title = title_of(entry.nav).unwrap_or_else(|| label.clone());
        scored.push((
            all_in_label,
            score,
            position,
            Hit {
                kind: entry.kind,
                nav: entry.nav,
                element: entry.element,
                label,
                page_title,
            },
        ));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    scored.into_iter().map(|(_, _, _, hit)| hit).collect()
}

/// Whether `entry`'s sub-page is in `offered_navs` — the nav slugs a binding
/// caller's Settings rail shows. The landing itself (`status`) is always
/// offered; every other nav, `account` included, only when the caller names
/// it.
pub fn nav_offered(entry: &Entry, offered_navs: &[&str]) -> bool {
    entry.nav == "status" || offered_navs.contains(&entry.nav)
}

/// Search the compiled-in index in English, keeping only results on the
/// sub-pages `offered_navs` names ([`nav_offered`]) — the one call the binding
/// layers (UniFFI, wasm) expose, so the five apps that cannot link this crate
/// directly ask the same question the same way. An app that paints its rail
/// from element ids (tui) passes its own predicate to [`search_with`] instead.
pub fn search_offered(query: &str, offered_navs: &[&str]) -> Vec<Hit> {
    search_with(query, index(), english, |e| nav_offered(e, offered_navs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_parses_and_every_key_resolves() {
        let entries: Vec<Entry> = index_texts()
            .flat_map(|text| parse(text).expect("index.txt parses"))
            .collect();
        assert!(entries.iter().any(|e| e.kind == Kind::Page));
        for e in &entries {
            for key in [e.label, e.explanation].into_iter().flatten() {
                assert!(
                    english(key).is_some(),
                    "index key {key:?} ({:?}) is not in i18n/strings/en.yaml",
                    e.element.unwrap_or(e.nav)
                );
            }
        }
    }

    #[test]
    fn every_setting_sits_on_a_sub_page_the_index_names() {
        let entries = index();
        for e in entries.iter().filter(|e| e.kind != Kind::Page) {
            assert!(
                entries
                    .iter()
                    .any(|p| p.kind == Kind::Page && p.nav == e.nav),
                "{:?} names nav {:?}, which has no page line",
                e.element,
                e.nav
            );
        }
    }

    #[test]
    fn an_element_is_indexed_once() {
        let mut seen = std::collections::HashSet::new();
        for e in index() {
            if let Some(id) = e.element {
                assert!(
                    seen.insert((e.page, id)),
                    "{id} is indexed twice on {}",
                    e.page
                );
            }
        }
    }

    #[test]
    fn a_label_word_finds_the_setting() {
        let hits = search("receive");
        let first = hits.first().expect("a hit");
        assert_eq!(first.element, Some("mail-settings-receive-toggle"));
        assert_eq!(first.nav, "mail-settings");
        assert_eq!(first.page_title, "Mail & Calendar");
    }

    /// The cross-app e2e journey's two queries (`test_settings_search.py`):
    /// the label words rank the share-signals toggle first, and a word only
    /// its explanation holds still finds it.
    #[test]
    fn the_e2e_journeys_queries_find_the_share_signals_toggle() {
        let target = Some("personalization-share-signals-toggle");
        let first = search("engagement signals");
        assert_eq!(first.first().map(|h| h.element), Some(target));
        assert!(search("anonymized").iter().any(|h| h.element == target));
    }

    #[test]
    fn a_prefix_finds_it_too_and_case_does_not_matter() {
        let hits = search("FORWA");
        assert!(
            hits.iter()
                .any(|h| h.element == Some("mail-settings-forward-all-to-input"))
        );
    }

    #[test]
    fn every_query_word_must_match() {
        assert!(search("receive zzzzqq").is_empty());
    }

    #[test]
    fn an_explanation_word_finds_it_below_label_hits() {
        // "refused" is only in the receive toggle's explanation.
        let hits = search("refused");
        assert!(
            hits.iter()
                .any(|h| h.element == Some("mail-settings-receive-toggle"))
        );
        // A word in some label ranks every label hit first.
        let mail = search("mail");
        let first_explanation_only = mail
            .iter()
            .position(|h| !words(&h.label).iter().any(|w| w.starts_with("mail")));
        let last_label = mail
            .iter()
            .rposition(|h| words(&h.label).iter().any(|w| w.starts_with("mail")));
        if let (Some(e), Some(l)) = (first_explanation_only, last_label) {
            assert!(l < e, "label hits rank above explanation hits");
        }
    }

    #[test]
    fn a_page_title_finds_the_page() {
        let hits = search("muted");
        let page = hits
            .iter()
            .find(|h| h.kind == Kind::Page)
            .expect("page hit");
        assert_eq!(page.nav, "muted-words");
        assert_eq!(page.element, None);
    }

    #[test]
    fn a_whole_word_ranks_above_a_prefix() {
        let entries = parse(
            "page p p - common.save -\n\
             setting p p a common.saved -\n\
             setting p p b common.save -\n",
        )
        .unwrap();
        let hits = search_with("save", &entries, english, |e| e.kind == Kind::Setting);
        assert_eq!(
            hits.iter().map(|h| h.element).collect::<Vec<_>>(),
            [Some("b"), Some("a")]
        );
    }

    #[test]
    fn within_lines_and_unoffered_pages_are_never_hits() {
        assert!(search("wizard").iter().all(|h| h.kind != Kind::Within));
        let hits = search_with("receive", index(), english, |e| e.nav != "mail-settings");
        assert!(hits.iter().all(|h| h.nav != "mail-settings"));
    }

    #[test]
    fn a_word_from_the_keep_syncing_explanation_finds_the_toggle() {
        // "ssh" is only in the toggle's explanation (rule 9).
        let hits = search("ssh");
        assert!(
            hits.iter()
                .any(|h| h.element == Some("sync-agent-linger-toggle"))
        );
    }

    #[test]
    fn a_blank_query_finds_nothing() {
        assert!(search("  ").is_empty());
        assert!(search("—").is_empty());
    }

    #[test]
    fn placeholders_are_not_words() {
        assert_eq!(words("up to {ceiling}. Past"), ["up", "to", "past"]);
    }

    #[test]
    fn malformed_lines_are_refused() {
        assert_eq!(
            parse("page a b").unwrap_err().reason,
            "expected six columns"
        );
        assert!(parse("thing a b - c -").is_err());
        assert!(parse("page a b x c -").is_err());
        assert!(parse("setting a b - c -").is_err());
    }

    #[test]
    fn search_offered_keeps_only_the_named_navs_and_the_landing() {
        let hits = search_offered("receive", &["mail-settings"]);
        assert_eq!(
            hits.first().and_then(|h| h.element),
            Some("mail-settings-receive-toggle")
        );
        assert!(
            search_offered("receive", &["muted-words"])
                .iter()
                .all(|h| h.nav != "mail-settings")
        );
        let landing = index()
            .iter()
            .find(|e| e.nav == "status")
            .expect("status line");
        assert!(nav_offered(landing, &[]));
    }
}
