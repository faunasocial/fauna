//! The presentation answer's UniFFI faces (`docs/goal/ui/README.md` § Offer
//! only what is possible → *The presentation answer: its type, its seam and
//! the containers*): one face for the placement table's row,
//! [`placement`], and one for [`fauna_core::presentation::Presentation::of`],
//! [`presentation_of`] — so Swift, Kotlin and C# read the same table and the
//! same assembly tui does, at their own one assembly place, and none
//! re-derives a tier, a surface or the reading rule.
//!
//! The `of` face takes the row's key (page, id), not a row: it reads the row
//! from the same table itself, so an app cannot hand it a row the table does
//! not hold. `Presentation::placed` is the one reading rule; its face is
//! [`presentation_placed`], so no app spells "absent or hidden is not placed".
//! `Presentation::container_on` is the second, which of the page's three
//! containers paints the element; its face is [`presentation_container_on`],
//! so no app spells the ruling on the two surfaces a page paints itself. A
//! Settings sub-page's Settings-entry container asks [`settings_rows_on`]
//! for the rows the table aims at it, and nothing else.
//!
//! The layout-class faces (`docs/goal/ui/README.md` § Navigation model) sit
//! here too: each platform family's one width observer asks
//! [`layout_class_from_scaled_width`] (tui, natively, `from_columns`) for the
//! class it passes to [`presentation_of`], and [`layout_metrics`] carries the
//! floors, the short line and the reading cap, so no app spells a breakpoint.
//!
//! Gated `value-format` with the other possibility faces (`src/offline.rs`):
//! the answer embeds `Possibility`, whose `LocalizedText` reason the Go
//! mail-bridge binding cannot carry.

use fauna_core::possibility::Possibility;
use fauna_core::presentation::{
    Container, LayoutClass, PaneShape, Presentation, Relevance, Tier, TierByClass,
};

/// One placement row, owned for the FFI edge: the table's
/// `fauna_core::presentation::Placement` with its `&'static str` fields as
/// strings.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiPlacement {
    /// The ui.yaml page key.
    pub page: String,
    /// The ui.yaml element id.
    pub id: String,
    /// The tier in each layout class.
    pub tier: TierByClass,
    /// `page`, or the Settings sub-page a settings-tier element is painted on.
    pub surface: String,
    /// The id of the switch element or condition that governs it, if any.
    pub shown_when: Option<String>,
    /// The name of the predicate that answers its possibility, if any.
    pub possibility: Option<String>,
}

impl From<&fauna_core::presentation::Placement> for FfiPlacement {
    fn from(row: &fauna_core::presentation::Placement) -> Self {
        FfiPlacement {
            page: row.page.to_string(),
            id: row.id.to_string(),
            tier: row.tier,
            surface: row.surface.to_string(),
            shown_when: row.shown_when.map(str::to_string),
            possibility: row.possibility.map(str::to_string),
        }
    }
}

/// UniFFI face of `fauna_ui_ids::placement`: the placement row for `id` on
/// `page`, or `None` when it has none (then it is placed first on its own
/// page).
#[uniffi::export]
pub fn placement(page: String, id: String) -> Option<FfiPlacement> {
    fauna_ui_ids::placement(&page, &id).map(FfiPlacement::from)
}

/// UniFFI face of [`Presentation::of`] over the table's row for (`page`,
/// `id`): the element's tier for `class` and its surface (first on its own
/// page when it has no row), its `possibility`, and the relevance its
/// governing switch or condition gave (`governed`).
#[uniffi::export]
pub fn presentation_of(
    page: String,
    id: String,
    class: LayoutClass,
    possibility: Possibility,
    governed: Relevance,
) -> Presentation {
    Presentation::of(
        fauna_ui_ids::placement(&page, &id),
        class,
        possibility,
        governed,
    )
}

/// UniFFI face of [`Presentation::placed`]: `None` when the element is absent
/// or hidden (painted nowhere), else the container that holds it.
#[uniffi::export]
pub fn presentation_placed(presentation: Presentation) -> Option<Tier> {
    presentation.placed()
}

/// UniFFI face of [`Presentation::container_on`]: which container paints the
/// element on its own page `page` — the primary area, the overflow or the
/// Settings entry — or `None` when it is not placed.
#[uniffi::export]
pub fn presentation_container_on(presentation: Presentation, page: String) -> Option<Container> {
    presentation.container_on(&page)
}

/// UniFFI face of `fauna_core::presentation::settings_rows_on` over the
/// table: the rows the Settings sub-page `surface` paints in its
/// Settings-entry container in layout class `class`, in table order.
#[uniffi::export]
pub fn settings_rows_on(surface: String, class: LayoutClass) -> Vec<FfiPlacement> {
    fauna_core::presentation::settings_rows_on(fauna_ui_ids::PLACEMENTS, &surface, class)
        .map(FfiPlacement::from)
        .collect()
}

/// The layout-class measures of `ui/README.md` § Navigation model, owned for
/// the FFI edge (UniFFI exports no constants): the thresholds, the short
/// line, the floors and the reading cap, as `fauna_core::presentation::layout`
/// spells them, so no app re-spells a number.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LayoutMetrics {
    pub medium_min_units: f64,
    pub expanded_min_units: f64,
    pub large_min_units: f64,
    pub medium_min_columns: u16,
    pub expanded_min_columns: u16,
    pub large_min_columns: u16,
    pub short_under_units: f64,
    pub short_under_rows: u16,
    pub floor_width_units: f64,
    pub floor_height_units: f64,
    pub floor_columns: u16,
    pub floor_rows: u16,
    pub reading_max_units: f64,
    pub reading_max_columns: u16,
}

/// UniFFI face of the `fauna_core::presentation::layout` constants.
#[uniffi::export]
pub fn layout_metrics() -> LayoutMetrics {
    use fauna_core::presentation::layout as l;
    LayoutMetrics {
        medium_min_units: l::MEDIUM_MIN_UNITS,
        expanded_min_units: l::EXPANDED_MIN_UNITS,
        large_min_units: l::LARGE_MIN_UNITS,
        medium_min_columns: l::MEDIUM_MIN_COLUMNS,
        expanded_min_columns: l::EXPANDED_MIN_COLUMNS,
        large_min_columns: l::LARGE_MIN_COLUMNS,
        short_under_units: l::SHORT_UNDER_UNITS,
        short_under_rows: l::SHORT_UNDER_ROWS,
        floor_width_units: l::FLOOR_WIDTH_UNITS,
        floor_height_units: l::FLOOR_HEIGHT_UNITS,
        floor_columns: l::FLOOR_COLUMNS,
        floor_rows: l::FLOOR_ROWS,
        reading_max_units: l::READING_MAX_UNITS,
        reading_max_columns: l::READING_MAX_COLUMNS,
    }
}

/// UniFFI face of [`LayoutClass::from_scaled_width`]: the class of a window
/// `logical_width` logical units wide at text scale `text_scale`.
#[uniffi::export]
pub fn layout_class_from_scaled_width(logical_width: f64, text_scale: f64) -> LayoutClass {
    LayoutClass::from_scaled_width(logical_width, text_scale)
}

/// UniFFI face of [`LayoutClass::from_columns`].
#[uniffi::export]
pub fn layout_class_from_columns(columns: u16) -> LayoutClass {
    LayoutClass::from_columns(columns)
}

/// UniFFI face of [`LayoutClass::as_str`]: the class's one spelling, the
/// value every app publishes as `layout_class` in its state protocol
/// (`ui/README.md` § Navigation model) — so no app spells the four names
/// itself.
#[uniffi::export]
pub fn layout_class_name(class: LayoutClass) -> String {
    class.as_str().to_owned()
}

/// UniFFI face of `fauna_core::presentation::layout::is_short`.
#[uniffi::export]
pub fn layout_is_short(logical_height: f64, text_scale: f64) -> bool {
    fauna_core::presentation::layout::is_short(logical_height, text_scale)
}

/// UniFFI face of `fauna_core::presentation::layout::is_short_rows`.
#[uniffi::export]
pub fn layout_is_short_rows(rows: u16) -> bool {
    fauna_core::presentation::layout::is_short_rows(rows)
}

/// UniFFI face of [`PaneShape::of`]: which of a page's `panes` panes paint at
/// `layout_class`, the page's selection at push depth `depth` and
/// `root_panes` panes showing with nothing selected (`ui/README.md`
/// § Navigation model → *Page shape per class*) — so no app spells the
/// per-class page shape.
#[uniffi::export]
pub fn pane_shape(layout_class: LayoutClass, panes: u8, root_panes: u8, depth: u8) -> PaneShape {
    PaneShape::of(layout_class, panes, root_panes, depth)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The faces forward to the table and to the type: the pilot page's row
    /// comes back owned, a page with no row answers first on the page, and
    /// absent is not placed.
    /// The name face spells each class as `as_str` does, narrowest first.
    #[test]
    fn the_class_name_face_is_as_str() {
        let names: Vec<String> = [
            LayoutClass::Compact,
            LayoutClass::Medium,
            LayoutClass::Expanded,
            LayoutClass::Large,
        ]
        .into_iter()
        .map(layout_class_name)
        .collect();
        assert_eq!(names, ["compact", "medium", "expanded", "large"]);
    }

    #[test]
    fn the_faces_forward_to_the_table_and_the_type() {
        let row = placement(
            "notifications".into(),
            fauna_ui_ids::NOTIFICATION_CLEAR.into(),
        )
        .expect("the pilot page has a row");
        assert_eq!(row.id, fauna_ui_ids::NOTIFICATION_CLEAR);
        assert_eq!(row.tier, TierByClass::all(Tier::First));
        assert_eq!(row.surface, fauna_core::presentation::PAGE_SURFACE);
        assert!(placement("feed".into(), "no-such-id".into()).is_none());

        let answer = presentation_of(
            "feed".into(),
            "no-such-id".into(),
            LayoutClass::Compact,
            Possibility::Possible,
            Relevance::Shown,
        );
        assert_eq!(presentation_placed(answer.clone()), Some(Tier::First));
        assert_eq!(answer.surface, fauna_core::presentation::PAGE_SURFACE);
        let absent = presentation_of(
            "notifications".into(),
            fauna_ui_ids::NOTIFICATION_CLEAR.into(),
            LayoutClass::Medium,
            Possibility::Absent,
            Relevance::Shown,
        );
        assert_eq!(presentation_placed(absent.clone()), None);
        assert_eq!(
            presentation_container_on(absent, "notifications".into()),
            None
        );
    }

    /// The container face forwards the ruling: a back-tier element on the
    /// page's own disclosure stays in the primary area, on `overflow` it goes
    /// to the overflow; a settings-tier one naming its own page stays, one
    /// naming another sub-page goes to the Settings entry. Every settings row
    /// the table aims at a sub-page comes from another page.
    #[test]
    fn the_container_face_forwards_the_ruling() {
        let at = |tier, surface: &str| {
            presentation_container_on(
                Presentation {
                    possibility: Possibility::Possible,
                    relevance: Relevance::Shown,
                    tier,
                    surface: surface.into(),
                },
                "notifications".into(),
            )
        };
        assert_eq!(at(Tier::First, "page"), Some(Container::Primary));
        assert_eq!(at(Tier::Back, "disclosure"), Some(Container::Primary));
        assert_eq!(at(Tier::Back, "overflow"), Some(Container::Overflow));
        assert_eq!(
            at(Tier::Settings, "notifications"),
            Some(Container::Primary)
        );
        assert_eq!(
            at(Tier::Settings, "settings-notifications"),
            Some(Container::SettingsEntry)
        );
        let surfaces: std::collections::BTreeSet<&str> = fauna_ui_ids::PLACEMENTS
            .iter()
            .map(|row| row.surface)
            .collect();
        for surface in surfaces {
            for entry in settings_rows_on(surface.into(), LayoutClass::Medium) {
                assert_eq!(entry.surface, surface);
                assert_ne!(entry.page, entry.surface);
            }
        }
    }

    /// The layout faces forward to the core: one boundary each, and the
    /// metrics carry the README's numbers.
    #[test]
    fn the_layout_faces_forward_to_the_core() {
        assert_eq!(
            layout_class_from_scaled_width(700.0, 1.3),
            LayoutClass::Compact
        );
        assert_eq!(
            layout_class_from_scaled_width(840.0, 1.0),
            LayoutClass::Expanded
        );
        assert_eq!(layout_class_from_columns(140), LayoutClass::Large);
        assert!(layout_is_short(479.0, 1.0));
        assert!(!layout_is_short_rows(24));
        let m = layout_metrics();
        assert_eq!(
            (m.medium_min_units, m.expanded_min_units, m.large_min_units),
            (600.0, 840.0, 1200.0)
        );
        assert_eq!(
            (m.floor_columns, m.floor_rows, m.reading_max_columns),
            (40, 15, 100)
        );
        let s = pane_shape(LayoutClass::Medium, 3, 1, 2);
        assert_eq!((s.shown, s.back), (vec![true, false, true], true));
    }
}
