//! What tui's frame decides: the terminal's layout class, whether it is short
//! or under the floor, and the navigation shape the class picks
//! (`docs/goal/ui/README.md` § Navigation model).
//!
//! Every threshold is `fauna_core::presentation`'s — [`LayoutClass::from_columns`],
//! [`layout::is_short_rows`], [`layout::FLOOR_COLUMNS`] and its siblings — so
//! no breakpoint lives here (§ *Where the class is decided: once, in shared
//! Rust*). This module only says what tui paints for each answer.

use crate::pages::Page;
use fauna_core::presentation::{LayoutClass, layout};

/// The frame the render loop last laid out, in terminal cells. tui's ONE
/// observer of its window's size: the loop writes it before every draw
/// (`lib.rs`), and [`crate::app::App::layout_class`] reads the class off it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameSize {
    pub columns: u16,
    pub rows: u16,
}

impl Default for FrameSize {
    /// The ordinary 80 × 24 terminal — `medium`, not short — until the first
    /// frame says otherwise (and in every in-process test that never draws).
    fn default() -> Self {
        FrameSize {
            columns: 80,
            rows: 24,
        }
    }
}

impl FrameSize {
    pub const fn new(columns: u16, rows: u16) -> Self {
        FrameSize { columns, rows }
    }

    /// The layout class of a terminal this wide.
    pub const fn class(self) -> LayoutClass {
        LayoutClass::from_columns(self.columns)
    }

    /// Whether the terminal is *short* (under 24 rows), at any class.
    pub const fn is_short(self) -> bool {
        layout::is_short_rows(self.rows)
    }

    /// The most lines a text input may paint (§ *Floors — width and height*,
    /// the short rule: a composer is one line that grows to at most a third of
    /// the window's height). `None` in a terminal that is not short, where an
    /// input paints every line its value wraps to. A third of a short terminal
    /// is never under one line: an empty input is one line in any frame.
    pub const fn input_line_cap(self) -> Option<usize> {
        if self.is_short() {
            let third = (self.rows / 3) as usize;
            Some(if third == 0 { 1 } else { third })
        } else {
            None
        }
    }

    /// Whether the terminal is under tui's floor (40 × 15), where the one-line
    /// too-small notice replaces the frame.
    pub const fn too_small(self) -> bool {
        self.columns < layout::FLOOR_COLUMNS || self.rows < layout::FLOOR_ROWS
    }

    /// A frame of each class at the given height — the walk's sample sizes:
    /// the narrowest terminal of the class (the floor for `compact`).
    #[cfg(test)]
    pub const fn narrowest_of(class: LayoutClass, rows: u16) -> Self {
        let columns = match class {
            LayoutClass::Compact => layout::FLOOR_COLUMNS,
            LayoutClass::Medium => layout::MEDIUM_MIN_COLUMNS,
            LayoutClass::Expanded => layout::EXPANDED_MIN_COLUMNS,
            LayoutClass::Large => layout::LARGE_MIN_COLUMNS,
        };
        FrameSize { columns, rows }
    }
}

/// The compact bar's four entries, in the reference order (§ *Navigation shape
/// per class*: Conversations / Feed / Contacts / More).
pub const BAR_PAGES: [Page; 4] = [Page::Conversations, Page::Feed, Page::Contacts, Page::More];

/// The More hub's rows, in sidebar order: every always-on destination the bar
/// does not carry, then the Exit row the sidebar ends on. The gated
/// `admin-tab` and `family-tab` are not here: in compact they sit inside
/// Settings (ui.yaml `navigation.gated_tabs`).
pub const MORE_PAGES: [Page; 11] = [
    Page::Profile,
    Page::Events,
    Page::Media,
    Page::Backups,
    Page::Nostr,
    Page::Bridges,
    Page::Notifications,
    Page::Moderation,
    Page::Search,
    Page::Settings,
    Page::Exit,
];

/// Whether `class` paints the bottom bar + More hub in place of the sidebar.
pub const fn uses_bar(class: LayoutClass) -> bool {
    matches!(class, LayoutClass::Compact)
}

/// The bar entry a page lives under in compact: the page itself when the bar
/// carries it, else More — the hub and everything reached through it (the
/// gated Admin and Family through Settings included).
pub fn bar_row_of(page: Page) -> Page {
    if BAR_PAGES.contains(&page) {
        page
    } else {
        Page::More
    }
}

/// The More hub's page: the `more-view` landmark (its heading) and one
/// `{page}-tab` row per [`MORE_PAGES`] entry — the same ids the sidebar rows
/// carry, so `settings-tab` is reached through `more-tab` as on ios.
pub fn more_hub_elements() -> Vec<crate::element::Element> {
    use crate::element::Element;
    let mut elements = vec![Element::label(
        fauna_ui_ids::MORE_VIEW,
        fauna_i18n::strings::common::MORE,
    )];
    elements.extend(MORE_PAGES.map(|page| Element::tab(page).nav()));
    elements
}

/// The way back from a hub destination to the hub (`more-back-button`).
pub fn more_back_button() -> crate::element::Element {
    crate::element::Element::gesture_button(
        fauna_ui_ids::MORE_BACK_BUTTON,
        fauna_i18n::strings::common::BACK,
        true,
        crate::element::Gesture::Nav(Page::More),
    )
    .nav_back()
}

/// The widest a page's running text paints, given the room the pane has:
/// capped at [`layout::READING_MAX_COLUMNS`] at every class.
pub fn reading_width(available: u16) -> u16 {
    available.min(layout::READING_MAX_COLUMNS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_class_follows_the_columns_through_the_shared_thresholds() {
        let cases = [
            (40, LayoutClass::Compact),
            (59, LayoutClass::Compact),
            (60, LayoutClass::Medium),
            (99, LayoutClass::Medium),
            (100, LayoutClass::Expanded),
            (139, LayoutClass::Expanded),
            (140, LayoutClass::Large),
        ];
        for (columns, class) in cases {
            assert_eq!(
                FrameSize::new(columns, 30).class(),
                class,
                "{columns} columns"
            );
        }
    }

    #[test]
    fn short_and_too_small_follow_the_shared_floors() {
        assert!(!FrameSize::new(80, layout::SHORT_UNDER_ROWS).is_short());
        assert!(FrameSize::new(80, layout::SHORT_UNDER_ROWS - 1).is_short());
        assert!(!FrameSize::new(layout::FLOOR_COLUMNS, layout::FLOOR_ROWS).too_small());
        assert!(FrameSize::new(layout::FLOOR_COLUMNS - 1, 30).too_small());
        assert!(FrameSize::new(80, layout::FLOOR_ROWS - 1).too_small());
    }

    #[test]
    fn the_default_frame_is_an_ordinary_medium_terminal() {
        let frame = FrameSize::default();
        assert_eq!(frame.class(), LayoutClass::Medium);
        assert!(!frame.is_short());
        assert!(!frame.too_small());
    }

    #[test]
    fn the_narrowest_frame_of_each_class_is_that_class() {
        for class in [
            LayoutClass::Compact,
            LayoutClass::Medium,
            LayoutClass::Expanded,
            LayoutClass::Large,
        ] {
            let frame = FrameSize::narrowest_of(class, 30);
            assert_eq!(frame.class(), class);
            assert!(!frame.too_small());
        }
    }

    /// The bar plus the hub carry every always-on destination exactly once,
    /// and the Exit row — so nothing the sidebar reaches is lost in compact.
    #[test]
    fn the_bar_and_the_hub_carry_every_sidebar_row_once() {
        let mut carried: Vec<Page> = BAR_PAGES
            .iter()
            .copied()
            .filter(|p| *p != Page::More)
            .chain(MORE_PAGES)
            .collect();
        let mut sidebar: Vec<Page> = Page::ALL.iter().copied().chain([Page::Exit]).collect();
        let key = |p: &Page| p.view_name();
        carried.sort_by_key(key);
        sidebar.sort_by_key(key);
        assert_eq!(carried, sidebar);
    }

    #[test]
    fn a_hub_destination_lives_under_more() {
        assert_eq!(bar_row_of(Page::Feed), Page::Feed);
        assert_eq!(bar_row_of(Page::Settings), Page::More);
        assert_eq!(bar_row_of(Page::Admin), Page::More);
        assert_eq!(bar_row_of(Page::More), Page::More);
    }

    #[test]
    fn running_text_is_capped_at_the_shared_reading_width() {
        assert_eq!(reading_width(60), 60);
        assert_eq!(reading_width(400), layout::READING_MAX_COLUMNS);
    }
}
