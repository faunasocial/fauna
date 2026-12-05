//! The presentation seam on linux: where each element of a page is painted,
//! read from shared Rust's answer and never decided here
//! (`docs/goal/ui/README.md` § Offer only what is possible → *The
//! presentation answer: its type, its seam and the containers*).
//!
//! An element's answer is [`fauna_core::presentation::Presentation::of`] over
//! its placement row (`fauna_ui_ids::PLACEMENTS`, read through
//! [`fauna_core::presentation::find`]), this window's layout class, its
//! possibility and its relevance. [`Presentation::container_on`] is the one reading
//! rule, and it puts the element in one of three generic containers, each
//! written once here and filled only from the answer:
//!
//! - **the primary area** — the page body; [`PageContainers::place`] hands a
//!   first-tier element back to the page, which lays it out natively where it
//!   always has (a header bar's end, a list), in its declared order;
//! - **the overflow** — one disclosure at the end of the page body: the
//!   `page-overflow-toggle` and, below it while open, the one-step-back
//!   elements. Painted only while the page has such an element, and closed on
//!   every arrival at a page ([`close_every_overflow`], called from the
//!   window's and the Settings shell's visible-child notifies);
//! - **the Settings entry** — one container in the Settings shell
//!   ([`SettingsEntry`]) that, on each sub-page, holds every element the
//!   table places `Settings` on that sub-page's ui.yaml key
//!   ([`fauna_core::presentation::settings_rows_on`]), in table order. The
//!   element is the page's own widget, keeping its id and its handlers, and
//!   is never painted on its own page.
//!
//! Each container paints nothing while empty, so a page whose rows are all
//! first-tier looks as it did before. A page names no tier, surface or
//! relevance; possibility stays [`crate::possible::paint`]'s, painted inside
//! whichever container holds the element. The twin of tui's
//! `App::page_elements_over` (`apps/fauna-tui/src/app.rs`). The walk's
//! `shown-as-answered` invariant (`walk.rs`, I11) reads this module's
//! registry, as I9 reads `possible.rs`'s.

use fauna_core::possibility::Possibility;
use fauna_core::presentation::{Container, LayoutClass, Placement, Presentation, Relevance};
use gtk::glib;
use gtk::prelude::*;
use std::cell::RefCell;

/// The placement table the seam reads: the app passes
/// `fauna_ui_ids::PLACEMENTS`; the walk's fixtures pass rows of other tiers.
pub(crate) type PlacementTable = &'static [Placement];

/// The window's layout class, as the shell's one width observer last decided
/// it (`crate::layout_class`, `ui/README.md` § Navigation model).
fn layout_class() -> LayoutClass {
    crate::layout_class::current()
}

/// One element's answer as an element of the ui.yaml page `page`: its row in
/// `table` (placed first on its own page when it has none), its painted
/// possibility (possible when it was never painted through the possibility
/// seam), and relevance `Shown` — `shown_when` is not read by the seam yet,
/// so nothing governs an element (its switch and condition reading is the
/// `shown_when` row's to add here). Read by the walk's I11.
#[cfg(test)]
pub(crate) fn answer_for(
    table: PlacementTable,
    page: &str,
    id: &str,
    widget: &gtk::Widget,
) -> Presentation {
    let possibility = crate::possible::painted_answer(widget).unwrap_or(Possibility::Possible);
    Presentation::of(
        fauna_core::presentation::find(table, page, id),
        layout_class(),
        possibility,
        Relevance::Shown,
    )
}

/// The element's answer when the page is built — possibility aside, which
/// only paints it — read for its container ([`Presentation::container_on`])
/// and surface.
fn build_answer(table: PlacementTable, page: &str, id: &str) -> Presentation {
    Presentation::of(
        fauna_core::presentation::find(table, page, id),
        layout_class(),
        Possibility::Possible,
        Relevance::Shown,
    )
}

/// A page's overflow: its toggle and the box below it.
#[derive(Clone)]
pub(crate) struct PageContainers {
    page: &'static str,
    table: PlacementTable,
    toggle: gtk::ToggleButton,
    overflow: gtk::Box,
}

/// One element placed through the seam, as the walk reads it (only the
/// walk's I11 reads its fields, through [`placed`]).
#[cfg_attr(not(test), allow(dead_code))]
struct PlacedRecord {
    page: &'static str,
    id: &'static str,
    table: PlacementTable,
    widget: glib::WeakRef<gtk::Widget>,
    overflow: glib::WeakRef<gtk::Box>,
}

/// A settings-tier element waiting for, or held by, the Settings entry. Held
/// strongly: while its sub-page is not showing the widget has no parent.
struct EntryRecord {
    page: &'static str,
    id: &'static str,
    table: PlacementTable,
    surface: String,
    widget: gtk::Widget,
}

/// One Settings entry container, weakly held, with the surface it shows.
type EntryContainer = (glib::WeakRef<gtk::Box>, RefCell<Option<String>>);

thread_local! {
    static PLACED: RefCell<Vec<PlacedRecord>> = const { RefCell::new(Vec::new()) };
    static OVERFLOWS: RefCell<Vec<(glib::WeakRef<gtk::ToggleButton>, glib::WeakRef<gtk::Box>)>> =
        const { RefCell::new(Vec::new()) };
    static ENTRIES: RefCell<Vec<EntryRecord>> = const { RefCell::new(Vec::new()) };
    static ENTRY_CONTAINERS: RefCell<Vec<EntryContainer>> =
        const { RefCell::new(Vec::new()) };
}

impl PageContainers {
    /// The containers of the ui.yaml page `page`, over the app's table.
    pub(crate) fn new(page: &'static str) -> Self {
        Self::over(page, fauna_ui_ids::PLACEMENTS)
    }

    /// The containers of `page` over a given table (the walk's fixtures).
    pub(crate) fn over(page: &'static str, table: PlacementTable) -> Self {
        let toggle = gtk::ToggleButton::with_label(crate::i18n::strings::common::MORE);
        toggle.add_css_class("flat");
        toggle.set_halign(gtk::Align::Start);
        crate::testid::set_test_id(&toggle, fauna_ui_ids::PAGE_OVERFLOW_TOGGLE);
        crate::testid::set_test_attr(&toggle, "state", "closed");
        toggle.set_visible(false);
        let overflow = gtk::Box::new(gtk::Orientation::Vertical, 6);
        overflow.set_visible(false);
        {
            let overflow = overflow.clone();
            toggle.connect_toggled(move |t| {
                overflow.set_visible(t.is_active());
                crate::testid::set_test_attr(
                    t,
                    "state",
                    if t.is_active() { "open" } else { "closed" },
                );
            });
        }
        OVERFLOWS.with_borrow_mut(|all| {
            all.retain(|(t, _)| t.upgrade().is_some());
            all.push((toggle.downgrade(), overflow.downgrade()));
        });
        PageContainers {
            page,
            table,
            toggle,
            overflow,
        }
    }

    /// Put `widget` (the element `id`) where its answer places it: a
    /// first-tier element is handed to `first`, the page's own native layout
    /// of its first view; a one-step-back element goes below the overflow's
    /// toggle; a settings-tier element is not put on this page at all, and is
    /// held for the Settings sub-page its surface names.
    pub(crate) fn place<W: IsA<gtk::Widget>>(
        &self,
        id: &'static str,
        widget: &W,
        first: impl FnOnce(&W),
    ) {
        let as_widget = widget.upcast_ref::<gtk::Widget>().clone();
        PLACED.with_borrow_mut(|placed| {
            placed.retain(|p| p.widget.upgrade().is_some());
            placed.push(PlacedRecord {
                page: self.page,
                id,
                table: self.table,
                widget: as_widget.downgrade(),
                overflow: self.overflow.downgrade(),
            });
        });
        let answer = build_answer(self.table, self.page, id);
        match answer.container_on(self.page) {
            // Not placed (relevance `Hidden` or absent): built, never painted.
            None => widget.set_visible(false),
            Some(Container::Primary) => first(widget),
            Some(Container::Overflow) => {
                self.overflow.append(widget);
                self.toggle.set_visible(true);
            }
            Some(Container::SettingsEntry) => {
                let surface = answer.surface;
                ENTRIES.with_borrow_mut(|entries| {
                    entries.push(EntryRecord {
                        page: self.page,
                        id,
                        table: self.table,
                        surface,
                        widget: as_widget,
                    });
                });
                refill_every_entry();
            }
        }
    }

    /// Seat the overflow at the end of the page body: the toggle, then the
    /// box it opens. Both paint nothing while the page has no back element.
    pub(crate) fn attach_to(&self, body: &gtk::Box) {
        body.append(&self.toggle);
        body.append(&self.overflow);
    }

    /// The overflow's toggle (tests and the walk).
    #[cfg(test)]
    pub(crate) fn toggle(&self) -> &gtk::ToggleButton {
        &self.toggle
    }

    /// The box the toggle opens (tests and the walk).
    #[cfg(test)]
    pub(crate) fn overflow(&self) -> &gtk::Box {
        &self.overflow
    }
}

/// Close every page's overflow — what an arrival at any page does, so a page
/// always opens on its first view (`ui/README.md` § Offer only what is
/// possible → *The three containers*). Closing one not showing changes
/// nothing a person sees.
pub(crate) fn close_every_overflow() {
    OVERFLOWS.with_borrow(|all| {
        for (toggle, _) in all {
            if let Some(toggle) = toggle.upgrade() {
                toggle.set_active(false);
            }
        }
    });
}

/// The Settings-entry container: one per Settings shell, below the sub-page
/// area, holding the settings-tier elements of whichever sub-page shows.
#[derive(Clone)]
pub(crate) struct SettingsEntry {
    container: gtk::Box,
}

impl SettingsEntry {
    pub(crate) fn new() -> Self {
        let container = gtk::Box::new(gtk::Orientation::Vertical, 6);
        container.set_visible(false);
        ENTRY_CONTAINERS.with_borrow_mut(|all| {
            all.retain(|(c, _)| c.upgrade().is_some());
            all.push((container.downgrade(), RefCell::new(None)));
        });
        SettingsEntry { container }
    }

    pub(crate) fn widget(&self) -> &gtk::Box {
        &self.container
    }

    /// Show the entries of the sub-page whose ui.yaml key is `surface`
    /// (`None`: a sub-page with no key of its own, which no row can name).
    pub(crate) fn show_for(&self, surface: Option<&str>) {
        ENTRY_CONTAINERS.with_borrow(|all| {
            if let Some((_, current)) = all
                .iter()
                .find(|(c, _)| c.upgrade().as_ref() == Some(&self.container))
            {
                *current.borrow_mut() = surface.map(str::to_string);
            }
        });
        refill_every_entry();
    }
}

/// Re-seat every Settings-entry container from the held entries: each holds,
/// in table order, the entries whose surface is its sub-page's key, and
/// nothing else; it is hidden while it holds none.
fn refill_every_entry() {
    let containers: Vec<(gtk::Box, Option<String>)> = ENTRY_CONTAINERS.with_borrow(|all| {
        all.iter()
            .filter_map(|(c, s)| Some((c.upgrade()?, s.borrow().clone())))
            .collect()
    });
    ENTRIES.with_borrow(|entries| {
        for (container, surface) in &containers {
            // Take out what is there, then put back what the table aims here.
            while let Some(child) = container.first_child() {
                container.remove(&child);
            }
            let mut mine: Vec<(usize, &EntryRecord)> = entries
                .iter()
                .filter(|e| Some(e.surface.as_str()) == surface.as_deref())
                .filter_map(|e| {
                    let position = fauna_core::presentation::settings_rows_on(
                        e.table,
                        &e.surface,
                        layout_class(),
                    )
                    .position(|row| row.page == e.page && row.id == e.id)?;
                    Some((position, e))
                })
                .collect();
            mine.sort_by_key(|(position, _)| *position);
            for (_, entry) in &mine {
                if let Some(parent) = entry.widget.parent()
                    && let Ok(other) = parent.downcast::<gtk::Box>()
                {
                    other.remove(&entry.widget);
                }
                container.append(&entry.widget);
            }
            container.set_visible(!mine.is_empty());
        }
    });
}

/// The ui.yaml page key of a Settings sub-stack child — the `surface` a
/// settings-tier row names to be painted there. The landing (Status) is
/// `settings`; a sub-page whose elements ui.yaml lists inside
/// `pages.settings` itself (Account, Privacy, General, Encryption) has no key
/// of its own, as on tui (`SubPage::ui_page_key`).
pub(crate) fn settings_sub_page_key(child: &str) -> Option<&'static str> {
    Some(match child {
        "status" => "settings",
        "account" | "privacy" | "general" | "encryption" => return None,
        "member-review" => "member_review",
        "subscription-settings" => "subscription-settings",
        "muted-words" => "muted-words",
        "personalization" => "personalization",
        "labeler-catalog" => "labeler-catalog",
        "devices" => "devices",
        "folders" => "folders",
        "sessions" => "sessions",
        "p2p" => "p2p",
        "nostr" => "nostr",
        "atproto" => "atproto",
        "mail-settings" => "mail-settings",
        "archive-import" => "archive-import",
        "web" => "web-settings",
        "nests" => "nests",
        "task-delegation" => "task-delegation",
        "connected-apps" => "connected-apps",
        "logs" => "settings-logs",
        _ => return None,
    })
}

/// Where an element placed through the seam is now, as the walk reads it.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Location {
    /// On its page, outside the overflow.
    Primary,
    /// Below its page's overflow toggle.
    Overflow,
    /// In a Settings-entry container showing the sub-page `surface`.
    SettingsEntry(Option<String>),
    /// Nowhere: held for a Settings sub-page not showing.
    Unparented,
}

/// One placed element as the walk reads it (the walk is `#[cfg(test)]`).
#[cfg(test)]
pub(crate) struct Placed {
    pub page: &'static str,
    pub id: &'static str,
    pub widget: gtk::Widget,
    pub answer: Presentation,
    pub location: Location,
}

/// Every element placed through the seam still alive, with its answer and
/// where it is.
#[cfg(test)]
pub(crate) fn placed() -> Vec<Placed> {
    let containers: Vec<(gtk::Box, Option<String>)> = ENTRY_CONTAINERS.with_borrow(|all| {
        all.iter()
            .filter_map(|(c, s)| Some((c.upgrade()?, s.borrow().clone())))
            .collect()
    });
    PLACED.with_borrow(|placed| {
        placed
            .iter()
            .filter_map(|p| {
                let widget = p.widget.upgrade()?;
                let overflow = p.overflow.upgrade()?;
                let location = if widget.is_ancestor(&overflow) {
                    Location::Overflow
                } else if let Some((_, surface)) =
                    containers.iter().find(|(c, _)| widget.is_ancestor(c))
                {
                    Location::SettingsEntry(surface.clone())
                } else if widget.parent().is_none() {
                    Location::Unparented
                } else {
                    Location::Primary
                };
                Some(Placed {
                    page: p.page,
                    id: p.id,
                    answer: answer_for(p.table, p.page, p.id, &widget),
                    widget,
                    location,
                })
            })
            .collect()
    })
}

/// Every page overflow still alive: its toggle and its box (the walk).
#[cfg(test)]
pub(crate) fn overflows() -> Vec<(gtk::ToggleButton, gtk::Box)> {
    OVERFLOWS.with_borrow(|all| {
        all.iter()
            .filter_map(|(t, o)| Some((t.upgrade()?, o.upgrade()?)))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fauna_core::presentation::{PAGE_SURFACE, Tier, TierByClass};

    const fn row(id: &'static str, tier: Tier, surface: &'static str) -> Placement {
        Placement {
            page: "fixture-page",
            id,
            tier: TierByClass::all(tier),
            surface,
            shown_when: None,
            possibility: None,
        }
    }

    static FIXTURE: &[Placement] = &[
        row("fixture-first", Tier::First, PAGE_SURFACE),
        row("fixture-back", Tier::Back, PAGE_SURFACE),
        row("fixture-settings", Tier::Settings, "fixture-sub-page"),
    ];

    /// The three containers over one back-tier and one settings-tier row:
    /// the back row sits only in the open overflow, the settings row only in
    /// the Settings sub-page's container and never on its own page; the
    /// overflow is closed on arrival.
    #[test]
    fn each_tier_lands_in_its_own_container() {
        crate::testid::run_on_gtk_thread(|| {
            let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let containers = PageContainers::over("fixture-page", FIXTURE);
            let first = gtk::Button::with_label("first");
            let back = gtk::Button::with_label("back");
            let settings = gtk::Button::with_label("settings");
            containers.place("fixture-first", &first, |w| body.append(w));
            containers.place("fixture-back", &back, |_| panic!("not first"));
            containers.place("fixture-settings", &settings, |_| panic!("not first"));
            containers.attach_to(&body);

            assert!(first.is_ancestor(&body));
            assert!(back.is_ancestor(containers.overflow()));
            assert!(settings.parent().is_none(), "never on its own page");
            assert!(containers.toggle().is_visible());
            assert!(!containers.overflow().is_visible(), "closed until opened");

            containers.toggle().set_active(true);
            assert!(containers.overflow().is_visible());
            close_every_overflow();
            assert!(!containers.overflow().is_visible(), "closed on arrival");

            let entry = SettingsEntry::new();
            entry.show_for(Some("fixture-sub-page"));
            assert!(settings.is_ancestor(entry.widget()));
            assert!(entry.widget().is_visible());
            entry.show_for(Some("settings"));
            assert!(settings.parent().is_none());
            assert!(!entry.widget().is_visible(), "paints nothing while empty");
        });
    }

    #[test]
    fn a_first_tier_only_page_paints_no_overflow() {
        crate::testid::run_on_gtk_thread(|| {
            let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let containers = PageContainers::over("fixture-page", FIXTURE);
            let first = gtk::Button::with_label("first");
            containers.place("fixture-first", &first, |w| body.append(w));
            // An element with no row is placed first, as today.
            let unrowed = gtk::Button::with_label("unrowed");
            containers.place("no-row", &unrowed, |w| body.append(w));
            containers.attach_to(&body);
            assert!(unrowed.is_ancestor(&body));
            assert!(!containers.toggle().is_visible());
            assert!(!containers.overflow().is_visible());
        });
    }

    #[test]
    fn every_settings_child_with_a_key_names_a_ui_yaml_page() {
        assert_eq!(settings_sub_page_key("status"), Some("settings"));
        assert_eq!(settings_sub_page_key("web"), Some("web-settings"));
        assert_eq!(settings_sub_page_key("logs"), Some("settings-logs"));
        assert_eq!(settings_sub_page_key("account"), None);
    }
}
