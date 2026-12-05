//! Settings search on the Status landing — the home of the long tail
//! (`docs/goal/ui/README.md` § Placement, cost and explanation, rule 9;
//! `settings.md` § Layout & flow item 0). The tui lead is
//! `apps/fauna-tui/src/settings/search.rs`; this is its GTK shell.
//!
//! The index and the match are shared Rust (`fauna_client_settings_search`,
//! linked directly as on tui); this file only paints the field and its
//! results and turns a result into a navigation plus a landing. A result row
//! carries its target (nav slug + element id), never a position: a keystroke
//! between paint and press re-ranks the list.
//!
//! **The landing** (`settings.md:38`, ruled 2026-11-21): the setting is brought
//! into view and takes the keyboard focus. GTK lets a program give any
//! focusable widget the keyboard focus, so linux needs no highlight fallback.
//! A sub-page may hydrate after it opens (a control stays insensitive until
//! its read answers), so the focus is owed until the control can take it —
//! dropped when the person leaves the sub-page, when a newer landing replaces
//! it, or after [`LANDING_PATIENCE`].

use adw::prelude::*;
use fauna_client_settings_search as search;
use fauna_i18n::strings::settings::search as t;
use fauna_ui_ids as ids;
use gtk::glib;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// How often an owed landing is retried while its control is not ready.
const LANDING_TICK: Duration = Duration::from_millis(100);
/// How long an owed landing waits for its control before it is dropped: a
/// sub-page whose read never answers must not steal the focus minutes later.
const LANDING_PATIENCE: Duration = Duration::from_secs(20);

thread_local! {
    /// The generation of the newest landing: an older one still waiting for its
    /// control sees the number move and gives up (another landing replaced it).
    static LANDING_GEN: Cell<u64> = const { Cell::new(0) };
}

/// The results for `query` over the sub-pages `offered_navs` names — the
/// rail's child names, so a result never opens a sub-page linux does not
/// offer (README § Offer only what is possible). Empty for a blank query.
pub fn hits(query: &str, offered_navs: &[&str]) -> Vec<search::Hit> {
    search::search_offered(query, offered_navs)
}

/// Build the search block for the top of the Status sub-page: the field, the
/// result rows and the empty line. `stack` is the Settings sub-stack the
/// results open sub-pages of; `offered_navs` the rail's child names.
pub fn build(stack: &gtk::Stack, offered_navs: Vec<&'static str>) -> gtk::Box {
    let block = gtk::Box::new(gtk::Orientation::Vertical, 6);
    block.set_margin_top(12);
    block.set_margin_start(12);
    block.set_margin_end(12);

    let input = gtk::SearchEntry::new();
    input.set_placeholder_text(Some(t::LABEL));
    input.update_property(&[gtk::accessible::Property::Label(t::LABEL)]);
    crate::testid::set_test_id(&input, ids::SETTINGS_SEARCH_INPUT);
    block.append(&input);

    let results = gtk::Box::new(gtk::Orientation::Vertical, 2);
    results.set_visible(false);
    block.append(&results);

    let empty = gtk::Label::new(Some(t::EMPTY));
    empty.set_halign(gtk::Align::Start);
    empty.add_css_class("dim-label");
    empty.set_visible(false);
    crate::testid::set_test_id(&empty, ids::SETTINGS_SEARCH_EMPTY);
    block.append(&empty);

    let offered: Rc<Vec<&'static str>> = Rc::new(offered_navs);
    let stack = stack.downgrade();
    // `changed`, not `search-changed`: the entry's own debounce would only
    // delay the list the person is reading.
    input.connect_changed(move |entry| {
        paint(entry, &results, &empty, &stack, &offered);
    });
    block
}

/// Rebuild the result rows for the entry's current text.
fn paint(
    entry: &gtk::SearchEntry,
    results: &gtk::Box,
    empty: &gtk::Label,
    stack: &glib::WeakRef<gtk::Stack>,
    offered: &Rc<Vec<&'static str>>,
) {
    while let Some(child) = results.first_child() {
        results.remove(&child);
    }
    let query = entry.text();
    if query.trim().is_empty() {
        results.set_visible(false);
        empty.set_visible(false);
        return;
    }
    let found = hits(&query, offered);
    empty.set_visible(found.is_empty());
    results.set_visible(!found.is_empty());
    // Indexed by rank: the one id repeated, best first.
    for hit in found {
        let row = gtk::Button::new();
        row.add_css_class("flat");
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::new(Some(&hit.label));
        label.set_halign(gtk::Align::Start);
        line.append(&label);
        if hit.element.is_some() {
            // The breadcrumb: the sub-page the setting sits on.
            let page = gtk::Label::new(Some(&hit.page_title));
            page.add_css_class("dim-label");
            line.append(&page);
        }
        row.set_child(Some(&line));
        crate::testid::set_test_id(&row, ids::SETTINGS_SEARCH_RESULT);
        crate::testid::set_test_attr(&row, "nav", hit.nav);
        if let Some(target) = hit.element {
            crate::testid::set_test_attr(&row, "target", target);
        }
        let (nav, element) = (hit.nav, hit.element);
        let stack = stack.clone();
        let entry = entry.downgrade();
        row.connect_clicked(move |_| {
            let Some(stack) = stack.upgrade() else {
                return;
            };
            // Clearing the query repaints the list empty, so this row is gone
            // after the click — every value it needs was copied out above.
            if let Some(entry) = entry.upgrade() {
                entry.set_text("");
            }
            open(&stack, nav, element);
        });
        results.append(&row);
    }
}

/// A result was activated: open its sub-page through the one door the rail and
/// the e2e nav use, and owe the focus to its setting.
fn open(stack: &gtk::Stack, nav: &'static str, element: Option<&'static str>) {
    crate::views::nav_rail::set_visible_child_forced(stack, nav);
    let generation = LANDING_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let Some(target) = element else {
        return;
    };
    let stack = stack.downgrade();
    let deadline = std::time::Instant::now() + LANDING_PATIENCE;
    let attempt = move || -> glib::ControlFlow {
        if LANDING_GEN.with(Cell::get) != generation || std::time::Instant::now() > deadline {
            return glib::ControlFlow::Break;
        }
        let Some(stack) = stack.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if stack.visible_child_name().as_deref() != Some(nav) {
            // The person left the sub-page: the owed focus is dropped.
            return glib::ControlFlow::Break;
        }
        match stack
            .child_by_name(nav)
            .and_then(|p| named_descendant(&p, target))
        {
            Some(w) if land(&w) => glib::ControlFlow::Break,
            _ => glib::ControlFlow::Continue,
        }
    };
    let attempt = Rc::new(std::cell::RefCell::new(attempt));
    // The first try waits for the stack to map the page it just switched to.
    let first = attempt.clone();
    glib::idle_add_local_once(move || {
        if (first.borrow_mut())() == glib::ControlFlow::Continue {
            glib::timeout_add_local(LANDING_TICK, move || (attempt.borrow_mut())());
        }
    });
}

/// Bring `w` into view and give it the keyboard focus; `false` while it cannot
/// take it yet (not mapped, or insensitive until its sub-page's read answers).
fn land(w: &gtk::Widget) -> bool {
    if !w.is_mapped() || !w.is_sensitive() {
        return false;
    }
    if let Some(viewport) = w
        .ancestor(gtk::Viewport::static_type())
        .and_then(|v| v.downcast::<gtk::Viewport>().ok())
    {
        viewport.scroll_to(w, None);
    }
    w.grab_focus()
}

/// The first descendant of `root` (itself included) carrying test id `id` —
/// the widget name `crate::testid::set_test_id` sets.
fn named_descendant(root: &gtk::Widget, id: &str) -> Option<gtk::Widget> {
    if root.widget_name() == id {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = named_descendant(&c, id) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAIL: &[&str] = &["status", "account", "privacy", "personalization", "general"];

    #[test]
    fn a_blank_query_finds_nothing() {
        assert!(hits("", RAIL).is_empty());
        assert!(hits("   ", RAIL).is_empty());
    }

    #[test]
    fn the_labels_words_find_the_setting_first() {
        let first = hits("engagement signals", RAIL)
            .into_iter()
            .next()
            .expect("a hit");
        assert_eq!(first.nav, "personalization");
        assert_eq!(
            first.element,
            Some(ids::PERSONALIZATION_SHARE_SIGNALS_TOGGLE)
        );
    }

    #[test]
    fn a_sub_page_the_rail_does_not_show_is_never_offered() {
        // tui-settings is tui's own sub-page; linux's rail has no such row.
        assert!(hits("external", RAIL).iter().all(|h| RAIL.contains(&h.nav)));
    }
}
