//! `Presentation` — the one answer to where and whether an element is shown
//! (`docs/goal/ui/README.md` § Offer only what is possible → *The presentation
//! answer: its type, its seam and the containers*).
//!
//! An element's presentation has three parts: its *possibility* (the
//! predicate's [`Possibility`], as before), its *relevance* (whether its
//! governing switch or condition shows it) and its *tier* (the first view,
//! one step back in the page's overflow, or the Settings entry) together with
//! the *surface* that tier is painted on. Possibility comes from the element's
//! predicate; tier and surface come from the element's [`Placement`] row;
//! relevance comes from its governing switch or condition. [`Presentation::of`]
//! is the only place the three meet, and [`Presentation::placed`] is the one
//! reading rule an app's seam applies.
//!
//! It lives in `fauna-core` beside [`crate::possibility`] for the same reason:
//! every predicate's crate already depends on this one, and one registration
//! gives one generated binding per app family. The placement rows themselves
//! are data, held by `fauna-ui-ids` (generated from ui.yaml's `placement`,
//! `possibility` and `shown_when` fields), which names the row type defined
//! here. [`Presentation::container_on`] is the second reading rule: which of
//! a page's three containers paints the element.

use serde::Serialize;

use crate::possibility::Possibility;

/// The surface a first- or back-tier element is painted on: its own page.
pub const PAGE_SURFACE: &str = "page";

/// The back-tier surface of a disclosure the page itself opens (a dialog, an
/// inline form behind its own trigger): the element is painted where its page
/// declares it, when the page opens it, not in the generic overflow.
pub const DISCLOSURE_SURFACE: &str = "disclosure";

/// Which of a page's three containers paints an element (`ui/README.md`
/// § Offer only what is possible → *The three containers*), read from its
/// answer by [`Presentation::container_on`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Container {
    /// The page body, in the order the page declared its elements: a
    /// first-tier element, a back-tier one on [`DISCLOSURE_SURFACE`], and a
    /// settings-tier one whose surface is its own page.
    Primary,
    /// The page's overflow: a back-tier element on any other surface.
    Overflow,
    /// Not on its own page: a row of the Settings sub-page its surface names.
    SettingsEntry,
}

/// Whether the element's governing switch or condition shows it
/// (ui.yaml's `shown_when`). An element nothing governs is [`Relevance::Shown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Relevance {
    /// Its switch is on, its condition holds, or nothing governs it.
    Shown,
    /// Its switch is off or its condition does not hold: not painted.
    Hidden,
}

/// Which of the three containers holds the element (ui.yaml's `first`,
/// `back`, `settings`; `ui/README.md` § Placement, cost and explanation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Tier {
    /// The page body's first view.
    First,
    /// One step back: the page's overflow disclosure, at the end of its body.
    Back,
    /// Not on its page at all: a row of the Settings sub-page its surface names.
    Settings,
}

/// The four layout classes of the ratified reflow decision. What width each
/// one is belongs to `ui/README.md` § Navigation model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LayoutClass {
    Compact,
    Medium,
    Expanded,
    Large,
}

/// The layout-class thresholds and the window measures that go with them
/// (`ui/README.md` § Navigation model: the class table, the reading-width cap
/// and the floors). Widths and heights are in *scaled units* — the platform's
/// logical unit divided by the person's text scale — and the tui twins in
/// terminal columns and rows. These are the only spelling of these numbers:
/// no app or page carries a breakpoint of its own.
pub mod layout {
    /// The narrowest `medium` window, in scaled units (under it: `compact`).
    pub const MEDIUM_MIN_UNITS: f64 = 600.0;
    /// The narrowest `expanded` window, in scaled units.
    pub const EXPANDED_MIN_UNITS: f64 = 840.0;
    /// The narrowest `large` window, in scaled units.
    pub const LARGE_MIN_UNITS: f64 = 1200.0;
    /// tui's twin of [`MEDIUM_MIN_UNITS`], in terminal columns.
    pub const MEDIUM_MIN_COLUMNS: u16 = 60;
    /// tui's twin of [`EXPANDED_MIN_UNITS`], in terminal columns.
    pub const EXPANDED_MIN_COLUMNS: u16 = 100;
    /// tui's twin of [`LARGE_MIN_UNITS`], in terminal columns.
    pub const LARGE_MIN_COLUMNS: u16 = 140;
    /// A window shorter than this, in scaled units, is *short* at any class.
    pub const SHORT_UNDER_UNITS: f64 = 480.0;
    /// tui's twin of [`SHORT_UNDER_UNITS`], in terminal rows.
    pub const SHORT_UNDER_ROWS: u16 = 24;
    /// Every desktop app's minimum window width, in scaled units.
    pub const FLOOR_WIDTH_UNITS: f64 = 320.0;
    /// Every desktop app's minimum window height, in scaled units.
    pub const FLOOR_HEIGHT_UNITS: f64 = 480.0;
    /// The narrowest terminal tui paints a frame in; below it, one line
    /// saying the terminal is too small.
    pub const FLOOR_COLUMNS: u16 = 40;
    /// The shortest terminal tui paints a frame in.
    pub const FLOOR_ROWS: u16 = 15;
    /// The widest line of running text, in scaled units, at every class.
    pub const READING_MAX_UNITS: f64 = 720.0;
    /// tui's twin of [`READING_MAX_UNITS`], in terminal columns.
    pub const READING_MAX_COLUMNS: u16 = 100;

    /// A logical measure divided by the person's text scale (1.0 at the
    /// platform's default text size). A text scale that is not a positive,
    /// finite number reads as 1.0, so a platform that cannot report one
    /// measures its logical units as they are.
    pub fn scaled(logical: f64, text_scale: f64) -> f64 {
        if text_scale.is_finite() && text_scale > 0.0 {
            logical / text_scale
        } else {
            logical
        }
    }

    /// Whether a window `logical_height` logical units tall, at text scale
    /// `text_scale`, is *short* (under [`SHORT_UNDER_UNITS`] scaled units).
    pub fn is_short(logical_height: f64, text_scale: f64) -> bool {
        scaled(logical_height, text_scale) < SHORT_UNDER_UNITS
    }

    /// Whether a terminal `rows` tall is *short* (under [`SHORT_UNDER_ROWS`]).
    pub const fn is_short_rows(rows: u16) -> bool {
        rows < SHORT_UNDER_ROWS
    }
}

impl LayoutClass {
    /// The class of a window `logical_width` logical units wide at text scale
    /// `text_scale` (`ui/README.md` § Navigation model): the width is divided
    /// by the text scale first, so larger text moves a window into a narrower
    /// class. Every observer but tui's calls this one shape.
    pub fn from_scaled_width(logical_width: f64, text_scale: f64) -> Self {
        let units = layout::scaled(logical_width, text_scale);
        if units >= layout::LARGE_MIN_UNITS {
            LayoutClass::Large
        } else if units >= layout::EXPANDED_MIN_UNITS {
            LayoutClass::Expanded
        } else if units >= layout::MEDIUM_MIN_UNITS {
            LayoutClass::Medium
        } else {
            LayoutClass::Compact
        }
    }

    /// The class of a terminal `columns` wide — tui's observer; the columns
    /// already carry the terminal's own text size.
    pub const fn from_columns(columns: u16) -> Self {
        if columns >= layout::LARGE_MIN_COLUMNS {
            LayoutClass::Large
        } else if columns >= layout::EXPANDED_MIN_COLUMNS {
            LayoutClass::Expanded
        } else if columns >= layout::MEDIUM_MIN_COLUMNS {
            LayoutClass::Medium
        } else {
            LayoutClass::Compact
        }
    }

    /// The class's name as the state protocol's `layout_class` and the wasm
    /// faces spell it.
    pub const fn as_str(self) -> &'static str {
        match self {
            LayoutClass::Compact => "compact",
            LayoutClass::Medium => "medium",
            LayoutClass::Expanded => "expanded",
            LayoutClass::Large => "large",
        }
    }

    /// The class named `name` ([`LayoutClass::as_str`]'s spelling), if any.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "compact" => Some(LayoutClass::Compact),
            "medium" => Some(LayoutClass::Medium),
            "expanded" => Some(LayoutClass::Expanded),
            "large" => Some(LayoutClass::Large),
            _ => None,
        }
    }
}

/// Which of a page's panes paint at one layout class (`ui/README.md`
/// § Navigation model → *Page shape per class*) — the one shape every
/// platform family's list / detail (/ context) page is laid out by, so no app
/// spells the per-class rule itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PaneShape {
    /// One flag per pane, in the page's order (list, detail, context).
    pub shown: Vec<bool>,
    /// A back control paints: a pane the page pushed hides what it was
    /// pushed over, and back pops one level.
    pub back: bool,
    /// The shown panes sit side by side; else (compact) they stack in one
    /// column, the page scrolling — only a two-pane root ever shows more
    /// than one pane there.
    pub side_by_side: bool,
}

impl PaneShape {
    /// The shape of a page of `panes` panes (1 to 3) at `class`, its
    /// selection at push depth `depth` (0 the list, 1 a selected item's
    /// detail, 2 its context) — the page's own state, so the shape survives
    /// every class change.
    ///
    /// `root_panes` is how many leading panes show with nothing selected: 1
    /// for an ordinary list / detail page (the detail opens from a
    /// selection), 2 for a page whose second pane is always there (Events:
    /// the calendars beside the grid). The depth never reads shallower than
    /// the root's last pane, nor deeper than the last pane.
    ///
    /// - `compact`: one pane, a push stack — the pane at the depth, with back
    ///   over any pushed pane; a two-pane root stacks in one column.
    /// - `medium` / `expanded`: two panes side by side, the list and the
    ///   detail; a third pane is pushed over the SECOND, so the list stays
    ///   beside it and back returns to the detail.
    /// - `large`: every pane side by side.
    pub fn of(class: LayoutClass, panes: u8, root_panes: u8, depth: u8) -> Self {
        let panes = panes.clamp(1, 3);
        let root = root_panes.clamp(1, panes.min(2));
        let depth = depth.clamp(root - 1, panes - 1);
        let idx = 0..panes;
        match class {
            LayoutClass::Large => PaneShape {
                shown: idx.map(|_| true).collect(),
                back: false,
                side_by_side: true,
            },
            LayoutClass::Medium | LayoutClass::Expanded => {
                let pushed = panes == 3 && depth == 2;
                let second = if pushed { 2 } else { 1 };
                PaneShape {
                    shown: idx.map(|i| i == 0 || i == second).collect(),
                    back: pushed,
                    side_by_side: true,
                }
            }
            LayoutClass::Compact => {
                let at_root = depth < root;
                PaneShape {
                    shown: idx
                        .map(|i| if at_root { i < root } else { i == depth })
                        .collect(),
                    back: !at_root,
                    side_by_side: false,
                }
            }
        }
    }
}

/// An element's tier in each layout class, one field per class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TierByClass {
    pub compact: Tier,
    pub medium: Tier,
    pub expanded: Tier,
    pub large: Tier,
}

impl TierByClass {
    /// The same tier in every class.
    pub const fn all(tier: Tier) -> Self {
        TierByClass {
            compact: tier,
            medium: tier,
            expanded: tier,
            large: tier,
        }
    }

    /// The tier in `class`.
    pub const fn get(&self, class: LayoutClass) -> Tier {
        match class {
            LayoutClass::Compact => self.compact,
            LayoutClass::Medium => self.medium,
            LayoutClass::Expanded => self.expanded,
            LayoutClass::Large => self.large,
        }
    }
}

/// One row of the placement table: one static row per (page, element id),
/// the shape the ui.yaml generator writes into `fauna-ui-ids`. An element
/// with no row is placed as [`Placement::DEFAULT_TIER`] says, on [`PAGE_SURFACE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Placement {
    /// The ui.yaml page key.
    pub page: &'static str,
    /// The ui.yaml element id.
    pub id: &'static str,
    /// The tier in each layout class.
    pub tier: TierByClass,
    /// [`PAGE_SURFACE`], or the Settings sub-page a settings-tier element is
    /// painted on.
    pub surface: &'static str,
    /// The id of the switch element or condition that governs it, if any.
    pub shown_when: Option<&'static str>,
    /// The name of the predicate that answers its possibility, if any.
    pub possibility: Option<&'static str>,
}

impl Placement {
    /// Where an element with no row is placed: first, on its own page,
    /// governed by nothing — the page's layout as it is today.
    pub const DEFAULT_TIER: TierByClass = TierByClass::all(Tier::First);
}

/// The row for `id` on `page` in `table`, or `None` when it has none (then it
/// is placed first on its own page — [`Presentation::of`]'s default). The one
/// lookup every reader of a placement table goes through.
pub fn find<'t>(table: &'t [Placement], page: &str, id: &str) -> Option<&'t Placement> {
    table.iter().find(|row| row.page == page && row.id == id)
}

/// The rows of `table` that the Settings sub-page `surface` paints in its
/// Settings-entry container in layout class `class`: every row placed
/// [`Tier::Settings`] in that class whose surface names that sub-page, in
/// table order — except a row of that sub-page itself, which its own page
/// already paints ([`Container::Primary`]). The container asks this and nothing else, so no app knows
/// which page an entry comes from before the table says so.
pub fn settings_rows_on<'t>(
    table: &'t [Placement],
    surface: &'t str,
    class: LayoutClass,
) -> impl Iterator<Item = &'t Placement> + 't {
    table.iter().filter(move |row| {
        row.surface == surface && row.surface != row.page && row.tier.get(class) == Tier::Settings
    })
}

/// The whole answer for one element in one layout class.
///
/// Serialize-only, like [`Possibility`]: it is computed where it is shown and
/// never decoded off a wire or out of storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Presentation {
    pub possibility: Possibility,
    pub relevance: Relevance,
    pub tier: Tier,
    pub surface: String,
}

impl Presentation {
    /// Assemble the answer: the placement row's tier for `class` (first when
    /// the element has no row) and its surface ([`PAGE_SURFACE`] when it has
    /// none), the element's `possibility`, and the relevance its governing
    /// switch or condition gave (`governed`; [`Relevance::Shown`] for an
    /// element nothing governs). The only place the three parts meet.
    pub fn of(
        placement: Option<&Placement>,
        class: LayoutClass,
        possibility: Possibility,
        governed: Relevance,
    ) -> Self {
        let (tier, surface) = match placement {
            Some(row) => (row.tier.get(class), row.surface),
            None => (Placement::DEFAULT_TIER.get(class), PAGE_SURFACE),
        };
        Presentation {
            possibility,
            relevance: governed,
            tier,
            surface: surface.to_string(),
        }
    }

    /// The one reading rule: `None` when the element is absent or hidden
    /// (not painted anywhere), else its tier. A blocked element is placed
    /// like a possible one; its container paints it disabled with its reason.
    pub fn placed(&self) -> Option<Tier> {
        if !self.possibility.is_shown() || self.relevance == Relevance::Hidden {
            None
        } else {
            Some(self.tier)
        }
    }

    /// The second reading rule: which container paints the element on its
    /// own page `page`, or `None` when it is not placed ([`Self::placed`]).
    /// A back-tier element on [`DISCLOSURE_SURFACE`] and a settings-tier one
    /// whose surface is `page` stay in the page body, where the page declares
    /// them (`ui/README.md` § Offer only what is possible → *The three
    /// containers*, the ruling on the two surfaces a page paints itself).
    pub fn container_on(&self, page: &str) -> Option<Container> {
        Some(match self.placed()? {
            Tier::First => Container::Primary,
            Tier::Back if self.surface == DISCLOSURE_SURFACE => Container::Primary,
            Tier::Back => Container::Overflow,
            Tier::Settings if self.surface == page => Container::Primary,
            Tier::Settings => Container::SettingsEntry,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localized::LocalizedText;

    fn shape(class: LayoutClass, panes: u8, root: u8, depth: u8) -> (Vec<bool>, bool, bool) {
        let s = PaneShape::of(class, panes, root, depth);
        (s.shown, s.back, s.side_by_side)
    }

    /// Compact is one pane, a push stack: the pane at the depth, back above
    /// any pushed pane; a depth past the last pane reads as the last.
    #[test]
    fn compact_paints_the_pane_at_the_push_depth() {
        use LayoutClass::Compact as C;
        assert_eq!(shape(C, 2, 1, 0), (vec![true, false], false, false));
        assert_eq!(shape(C, 2, 1, 1), (vec![false, true], true, false));
        assert_eq!(shape(C, 2, 1, 2), (vec![false, true], true, false));
        assert_eq!(shape(C, 3, 1, 0), (vec![true, false, false], false, false));
        assert_eq!(shape(C, 3, 1, 1), (vec![false, true, false], true, false));
        assert_eq!(shape(C, 3, 1, 2), (vec![false, false, true], true, false));
    }

    /// Medium and expanded paint two panes; a third is pushed over the
    /// SECOND — the list stays beside it, with back to the detail.
    #[test]
    fn below_large_a_third_pane_is_pushed_over_the_second() {
        for c in [LayoutClass::Medium, LayoutClass::Expanded] {
            assert_eq!(shape(c, 2, 1, 0), (vec![true, true], false, true));
            assert_eq!(shape(c, 2, 1, 1), (vec![true, true], false, true));
            assert_eq!(shape(c, 3, 1, 0), (vec![true, true, false], false, true));
            assert_eq!(shape(c, 3, 1, 1), (vec![true, true, false], false, true));
            assert_eq!(shape(c, 3, 1, 2), (vec![true, false, true], true, true));
        }
    }

    /// Large paints every pane side by side, at every depth.
    #[test]
    fn large_paints_every_pane() {
        use LayoutClass::Large as L;
        assert_eq!(shape(L, 2, 1, 1), (vec![true, true], false, true));
        assert_eq!(shape(L, 3, 1, 0), (vec![true, true, true], false, true));
        assert_eq!(shape(L, 3, 2, 2), (vec![true, true, true], false, true));
    }

    /// A two-pane root (Events: the calendars beside the grid) shows both
    /// with nothing selected — side by side wider, stacked in compact — and
    /// an opened third pane is pushed as on any page.
    #[test]
    fn a_two_pane_root_shows_both_with_nothing_selected() {
        use LayoutClass::*;
        assert_eq!(
            shape(Compact, 3, 2, 0),
            (vec![true, true, false], false, false)
        );
        assert_eq!(
            shape(Compact, 3, 2, 1),
            (vec![true, true, false], false, false)
        );
        assert_eq!(
            shape(Compact, 3, 2, 2),
            (vec![false, false, true], true, false)
        );
        assert_eq!(
            shape(Medium, 3, 2, 1),
            (vec![true, true, false], false, true)
        );
        assert_eq!(
            shape(Expanded, 3, 2, 2),
            (vec![true, false, true], true, true)
        );
    }

    /// Every row of the README's class table, at both sides of each
    /// threshold, in scaled units at text scale 1.0.
    #[test]
    fn the_width_thresholds_pin_the_class_table() {
        let at = |w| LayoutClass::from_scaled_width(w, 1.0);
        assert_eq!(at(0.0), LayoutClass::Compact);
        assert_eq!(at(320.0), LayoutClass::Compact);
        assert_eq!(at(599.0), LayoutClass::Compact);
        assert_eq!(at(599.9), LayoutClass::Compact);
        assert_eq!(at(600.0), LayoutClass::Medium);
        assert_eq!(at(839.0), LayoutClass::Medium);
        assert_eq!(at(840.0), LayoutClass::Expanded);
        assert_eq!(at(1199.0), LayoutClass::Expanded);
        assert_eq!(at(1200.0), LayoutClass::Large);
        assert_eq!(at(3840.0), LayoutClass::Large);
    }

    /// The width is divided by the text scale first: the README's own
    /// example, a 700-unit window at 1.3 measures 538 and is compact; a
    /// scale that is not a positive finite number reads as 1.0.
    #[test]
    fn the_text_scale_narrows_the_class() {
        assert_eq!(
            LayoutClass::from_scaled_width(700.0, 1.0),
            LayoutClass::Medium
        );
        assert_eq!(
            LayoutClass::from_scaled_width(700.0, 1.3),
            LayoutClass::Compact
        );
        assert_eq!(
            LayoutClass::from_scaled_width(1200.0, 1.5),
            LayoutClass::Medium
        );
        assert_eq!(
            LayoutClass::from_scaled_width(900.0, 0.75),
            LayoutClass::Large
        );
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                LayoutClass::from_scaled_width(700.0, bad),
                LayoutClass::Medium
            );
        }
    }

    /// tui's column twins of the table.
    #[test]
    fn the_column_thresholds_pin_the_tui_column() {
        let at = LayoutClass::from_columns;
        assert_eq!(at(0), LayoutClass::Compact);
        assert_eq!(at(40), LayoutClass::Compact);
        assert_eq!(at(59), LayoutClass::Compact);
        assert_eq!(at(60), LayoutClass::Medium);
        assert_eq!(at(99), LayoutClass::Medium);
        assert_eq!(at(100), LayoutClass::Expanded);
        assert_eq!(at(139), LayoutClass::Expanded);
        assert_eq!(at(140), LayoutClass::Large);
        assert_eq!(at(u16::MAX), LayoutClass::Large);
    }

    /// Short is under 480 scaled units (tui: under 24 rows), text scale
    /// applied; the floors and the reading cap are the README's numbers.
    #[test]
    fn short_floors_and_reading_width_are_the_readme_numbers() {
        assert!(layout::is_short(479.0, 1.0));
        assert!(!layout::is_short(480.0, 1.0));
        assert!(layout::is_short(600.0, 1.3));
        assert!(layout::is_short_rows(23));
        assert!(!layout::is_short_rows(24));
        assert_eq!(
            (layout::FLOOR_WIDTH_UNITS, layout::FLOOR_HEIGHT_UNITS),
            (320.0, 480.0)
        );
        assert_eq!((layout::FLOOR_COLUMNS, layout::FLOOR_ROWS), (40, 15));
        assert_eq!(layout::READING_MAX_UNITS, 720.0);
        assert_eq!(layout::READING_MAX_COLUMNS, 100);
        // The floor window is compact and, at its own height, not short.
        assert_eq!(
            LayoutClass::from_scaled_width(layout::FLOOR_WIDTH_UNITS, 1.0),
            LayoutClass::Compact
        );
        assert!(!layout::is_short(layout::FLOOR_HEIGHT_UNITS, 1.0));
    }

    /// The protocol spelling round-trips and matches the serde form.
    #[test]
    fn the_class_name_round_trips() {
        for class in [
            LayoutClass::Compact,
            LayoutClass::Medium,
            LayoutClass::Expanded,
            LayoutClass::Large,
        ] {
            assert_eq!(LayoutClass::parse(class.as_str()), Some(class));
            assert_eq!(
                serde_json::to_string(&class).unwrap(),
                format!("\"{}\"", class.as_str())
            );
        }
        assert_eq!(LayoutClass::parse("tablet"), None);
    }

    const CLASSES: [LayoutClass; 4] = [
        LayoutClass::Compact,
        LayoutClass::Medium,
        LayoutClass::Expanded,
        LayoutClass::Large,
    ];
    const TIERS: [Tier; 3] = [Tier::First, Tier::Back, Tier::Settings];

    fn possibilities() -> [Possibility; 3] {
        [
            Possibility::Possible,
            Possibility::blocked(LocalizedText::key("common.still_loading")),
            Possibility::Absent,
        ]
    }

    fn row(tier: TierByClass, surface: &'static str) -> Placement {
        Placement {
            page: "notifications",
            id: "notification-clear",
            tier,
            surface,
            shown_when: None,
            possibility: None,
        }
    }

    /// Every combination of possibility, relevance, tier and class: placed is
    /// the tier exactly when the element is shown (not absent) and relevant
    /// (not hidden); blocked is placed like possible.
    #[test]
    fn presentation_placed_over_every_combination() {
        for possibility in possibilities() {
            for relevance in [Relevance::Shown, Relevance::Hidden] {
                for tier in TIERS {
                    for class in CLASSES {
                        let placement = row(TierByClass::all(tier), "notifications");
                        let p = Presentation::of(
                            Some(&placement),
                            class,
                            possibility.clone(),
                            relevance,
                        );
                        assert_eq!(p.tier, tier);
                        assert_eq!(p.possibility, possibility);
                        assert_eq!(p.relevance, relevance);
                        let expect = (possibility.is_shown() && relevance == Relevance::Shown)
                            .then_some(tier);
                        assert_eq!(p.placed(), expect, "{possibility:?} {relevance:?} {tier:?}");
                    }
                }
            }
        }
    }

    /// Absent and hidden are not placed; blocked is.
    #[test]
    fn presentation_absent_and_hidden_are_not_placed_blocked_is() {
        let blocked = Possibility::blocked(LocalizedText::key("common.still_loading"));
        let of = |p, r| Presentation::of(None, LayoutClass::Compact, p, r).placed();
        assert_eq!(of(Possibility::Absent, Relevance::Shown), None);
        assert_eq!(of(Possibility::Possible, Relevance::Hidden), None);
        assert_eq!(of(blocked.clone(), Relevance::Hidden), None);
        assert_eq!(of(blocked, Relevance::Shown), Some(Tier::First));
        assert_eq!(
            of(Possibility::Possible, Relevance::Shown),
            Some(Tier::First)
        );
    }

    /// An element with no row is placed first on its own page, in every class.
    #[test]
    fn presentation_without_a_row_is_first_on_the_page() {
        for class in CLASSES {
            let p = Presentation::of(None, class, Possibility::Possible, Relevance::Shown);
            assert_eq!(p.tier, Tier::First);
            assert_eq!(p.surface, PAGE_SURFACE);
        }
    }

    /// A row's tier is read per class, and its surface is carried through.
    #[test]
    fn presentation_reads_the_row_per_class() {
        let tier = TierByClass {
            compact: Tier::Settings,
            medium: Tier::Back,
            expanded: Tier::First,
            large: Tier::First,
        };
        let placement = row(tier, "settings-notifications");
        let of = |class| {
            Presentation::of(
                Some(&placement),
                class,
                Possibility::Possible,
                Relevance::Shown,
            )
        };
        assert_eq!(of(LayoutClass::Compact).placed(), Some(Tier::Settings));
        assert_eq!(of(LayoutClass::Medium).placed(), Some(Tier::Back));
        assert_eq!(of(LayoutClass::Expanded).placed(), Some(Tier::First));
        assert_eq!(of(LayoutClass::Large).surface, "settings-notifications");
    }

    /// `find` matches on (page, id) only; `settings_rows_on` keeps the rows
    /// placed `Settings` in the asked class on the asked sub-page, in order.
    #[test]
    fn presentation_table_lookups() {
        let mut moved = row(
            TierByClass {
                compact: Tier::Settings,
                medium: Tier::Back,
                expanded: Tier::Settings,
                large: Tier::Settings,
            },
            "tui-settings",
        );
        moved.id = "notification-mark-read";
        let table = [row(TierByClass::all(Tier::Settings), "tui-settings"), moved];
        assert_eq!(
            find(&table, "notifications", "notification-mark-read").map(|r| r.id),
            Some("notification-mark-read")
        );
        assert!(find(&table, "feed", "notification-clear").is_none());
        let on = |surface, class| -> Vec<&str> {
            settings_rows_on(&table, surface, class)
                .map(|r| r.id)
                .collect()
        };
        assert_eq!(
            on("tui-settings", LayoutClass::Compact),
            ["notification-clear", "notification-mark-read"]
        );
        assert_eq!(
            on("tui-settings", LayoutClass::Medium),
            ["notification-clear"]
        );
        assert!(on("mail-settings", LayoutClass::Compact).is_empty());
    }

    /// The containers: first in the body; back in the overflow unless its
    /// surface is the page's own disclosure; settings in the Settings entry
    /// unless its surface is the page itself; absent nowhere. A row of a
    /// sub-page's own page is not a Settings-entry row of that sub-page.
    #[test]
    fn presentation_container_on_its_own_page() {
        let at = |tier, surface: &'static str| {
            Presentation::of(
                Some(&row(TierByClass::all(tier), surface)),
                LayoutClass::Medium,
                Possibility::Possible,
                Relevance::Shown,
            )
            .container_on("notifications")
        };
        assert_eq!(at(Tier::First, PAGE_SURFACE), Some(Container::Primary));
        assert_eq!(at(Tier::Back, "overflow"), Some(Container::Overflow));
        assert_eq!(at(Tier::Back, DISCLOSURE_SURFACE), Some(Container::Primary));
        assert_eq!(
            at(Tier::Settings, "tui-settings"),
            Some(Container::SettingsEntry)
        );
        assert_eq!(
            at(Tier::Settings, "notifications"),
            Some(Container::Primary)
        );
        let absent = Presentation::of(
            None,
            LayoutClass::Medium,
            Possibility::Absent,
            Relevance::Shown,
        );
        assert_eq!(absent.container_on("notifications"), None);

        let table = [row(TierByClass::all(Tier::Settings), "notifications")];
        assert!(
            settings_rows_on(&table, "notifications", LayoutClass::Medium)
                .next()
                .is_none()
        );
    }

    /// The serde form the web SPA reads: snake_case words, the possibility
    /// in its own tagged form.
    #[test]
    fn presentation_serializes_in_snake_case() {
        let p = Presentation::of(
            None,
            LayoutClass::Medium,
            Possibility::Possible,
            Relevance::Shown,
        );
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "possibility": {"state": "possible"},
                "relevance": "shown",
                "tier": "first",
                "surface": "page",
            })
        );
    }
}
