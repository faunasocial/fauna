//! The renderer behind the UI tooling's `preview` verb (`docs/goal/architecture/ui-tooling.md`
//! § The verbs, the `preview` row; § The optimal layout, item 5): one ui.yaml
//! page drawn headlessly, on ratatui's test backend, at the narrowest terminal
//! of each layout class, over either the generated placement table or that
//! table with a proposal's rows laid over it — so the optimal layout is seen
//! as a real tui frame without ui.yaml being edited.
//!
//! It is a test-only entry, not a binary: the state it paints is the walk's
//! FRESH admin account (signed in, connected, every collection empty —
//! `walk.rs`), which only the test fixtures build. The tooling
//! writes a request file, runs the ignored test [`tests::ui_preview_request`]
//! through `just ui-preview-frames`, and reads the frames back.

use fauna_core::presentation::{LayoutClass, Placement, Tier, TierByClass};
use serde::Deserialize;

use crate::app::{App, PlacementTable};
use crate::layout::FrameSize;
use crate::pages::Page;

/// The rows of every preview frame: the ordinary terminal's 24, the first
/// height that is not *short* (`layout::SHORT_UNDER_ROWS`).
pub(crate) const PREVIEW_ROWS: u16 = fauna_core::presentation::layout::SHORT_UNDER_ROWS;

/// One row of an override table, as `preview.py` writes it: the element's
/// tier in each layout class and its surface (`page`, `disclosure`,
/// `overflow`, or the Settings sub-page a settings-tier element moves to).
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct OverrideRow {
    pub page: String,
    pub id: String,
    pub tier: OverrideTiers,
    pub surface: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct OverrideTiers {
    pub compact: String,
    pub medium: String,
    pub expanded: String,
    pub large: String,
}

fn tier(name: &str) -> Result<Tier, String> {
    match name {
        "first" => Ok(Tier::First),
        "back" => Ok(Tier::Back),
        "settings" => Ok(Tier::Settings),
        other => Err(format!("no tier {other:?}; one of first, back, settings")),
    }
}

/// `base` with every row of `overrides` laid over it: a row for the same
/// (page, id) is replaced — its `shown_when` and `possibility` kept, since a
/// proposal moves an element and never changes what governs it — and a row
/// for an element `base` has none for is added. The result is leaked to
/// `'static`, the seam's table type: a preview is one short-lived process.
pub(crate) fn overlaid(
    base: &[Placement],
    overrides: &[OverrideRow],
) -> Result<PlacementTable, String> {
    let mut table: Vec<Placement> = base.to_vec();
    for row in overrides {
        let tiers = TierByClass {
            compact: tier(&row.tier.compact)?,
            medium: tier(&row.tier.medium)?,
            expanded: tier(&row.tier.expanded)?,
            large: tier(&row.tier.large)?,
        };
        let leak = |s: &str| -> &'static str { Box::leak(s.to_owned().into_boxed_str()) };
        match table
            .iter_mut()
            .find(|p| p.page == row.page && p.id == row.id)
        {
            Some(existing) => {
                existing.tier = tiers;
                existing.surface = leak(&row.surface);
            }
            None => table.push(Placement {
                page: leak(&row.page),
                id: leak(&row.id),
                tier: tiers,
                surface: leak(&row.surface),
                shown_when: None,
                possibility: None,
            }),
        }
    }
    Ok(Box::leak(table.into_boxed_slice()))
}

/// The four layout classes, narrowest first.
pub(crate) const CLASSES: [LayoutClass; 4] = [
    LayoutClass::Compact,
    LayoutClass::Medium,
    LayoutClass::Expanded,
    LayoutClass::Large,
];

/// One drawn frame of a preview.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct PreviewFrame {
    pub class: &'static str,
    pub columns: u16,
    pub rows: u16,
    /// The ids of the page's first view, in the seam's order — what the frame
    /// shows, as data (the screen below is the same thing as a person reads it).
    pub first_view: Vec<String>,
    /// The ids behind the page's overflow toggle.
    pub overflow: Vec<String>,
    pub screen: Vec<String>,
}

/// `page` drawn at the narrowest terminal of `class`, over `table`, in the
/// fresh admin account's state.
pub(crate) fn frame_of(
    page: Page,
    class: LayoutClass,
    table: PlacementTable,
) -> Result<PreviewFrame, String> {
    let mut app: App = crate::walk::fresh_admin_app();
    app.placements = table;
    app.set_frame(FrameSize::narrowest_of(class, PREVIEW_ROWS));
    if page == Page::More && !app.uses_bar() {
        return Err(format!(
            "the More hub has no frame at {}: it is compact's alone",
            class.as_str()
        ));
    }
    app.set_page(page);
    let presented = app.presented_with(table);
    let (_, screen) = crate::ui::draw_screen_at_frame_size(&app);
    Ok(PreviewFrame {
        class: class.as_str(),
        columns: app.frame.columns,
        rows: app.frame.rows,
        first_view: presented.first.iter().map(|e| e.id.clone()).collect(),
        overflow: presented.back.iter().map(|e| e.id.clone()).collect(),
        screen: screen
            .into_iter()
            .map(|l| l.trim_end().to_string())
            .collect(),
    })
}

/// What `preview.py` asks for: one page, an optional override table, where to
/// write the answer.
#[derive(Debug, Deserialize)]
pub(crate) struct Request {
    pub page: String,
    #[serde(default)]
    pub overrides: Option<Vec<OverrideRow>>,
    pub out: std::path::PathBuf,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct Answer {
    pub page: String,
    /// `today` (the generated table) and, with an override table, `optimal`.
    pub frames: std::collections::BTreeMap<&'static str, Vec<PreviewFrame>>,
    /// Per variant, the classes it could not draw and why.
    pub errors: Vec<String>,
}

/// Answer one request: today's frames, and the overlaid table's when the
/// request carries one.
pub(crate) fn answer(request: &Request) -> Result<Answer, String> {
    let page = Page::from_view_name(&request.page).ok_or_else(|| {
        format!(
            "tui has no page {:?} (a ui.yaml page tui paints as a destination)",
            request.page
        )
    })?;
    let mut variants: Vec<(&'static str, PlacementTable)> =
        vec![("today", fauna_ui_ids::PLACEMENTS)];
    if let Some(rows) = &request.overrides {
        variants.push(("optimal", overlaid(fauna_ui_ids::PLACEMENTS, rows)?));
    }
    let mut out = Answer {
        page: request.page.clone(),
        frames: Default::default(),
        errors: Vec::new(),
    };
    for (name, table) in variants {
        let mut frames = Vec::new();
        for class in CLASSES {
            match frame_of(page, class, table) {
                Ok(frame) => frames.push(frame),
                Err(why) => out.errors.push(format!("{name}: {why}")),
            }
        }
        out.frames.insert(name, frames);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entry `just ui-preview-frames` runs: reads the request file named
    /// by `FAUNA_UI_PREVIEW_REQUEST`, writes the answer to its `out`. Ignored,
    /// so the ordinary suite never runs it without a request.
    #[tokio::test]
    #[ignore = "run by `just ui-preview-frames` with a request file"]
    async fn ui_preview_request() {
        let path = std::env::var_os("FAUNA_UI_PREVIEW_REQUEST")
            .expect("FAUNA_UI_PREVIEW_REQUEST names the request file");
        let request: Request =
            serde_json::from_slice(&std::fs::read(&path).expect("the request file reads"))
                .expect("the request parses");
        let answer = answer(&request).unwrap_or_else(|why| panic!("preview: {why}"));
        std::fs::write(
            &request.out,
            serde_json::to_vec_pretty(&answer).expect("the answer serializes"),
        )
        .expect("the answer writes");
    }

    fn row(page: &str, id: &str, t: &str, surface: &str) -> OverrideRow {
        OverrideRow {
            page: page.into(),
            id: id.into(),
            tier: OverrideTiers {
                compact: t.into(),
                medium: t.into(),
                expanded: t.into(),
                large: t.into(),
            },
            surface: surface.into(),
        }
    }

    /// The override path: a row moving one of the page's first-view elements
    /// one step back takes it out of the first view and behind the overflow
    /// toggle, at every class, while today's table keeps it first — the
    /// proposal reaches the frame through `Presentation::of` and tui's seam,
    /// with ui.yaml untouched.
    #[tokio::test]
    async fn an_override_row_moves_an_element_out_of_the_first_view() {
        let page = Page::Notifications;
        let today = frame_of(page, LayoutClass::Medium, fauna_ui_ids::PLACEMENTS).unwrap();
        let moved = today
            .first_view
            .first()
            .cloned()
            .expect("the notifications page paints a first-view element");
        let table = overlaid(
            fauna_ui_ids::PLACEMENTS,
            &[row("notifications", &moved, "back", "overflow")],
        )
        .unwrap();
        for class in CLASSES {
            let base = frame_of(page, class, fauna_ui_ids::PLACEMENTS).unwrap();
            let over = frame_of(page, class, table).unwrap();
            assert!(
                base.first_view.contains(&moved),
                "{moved} first today at {class:?}"
            );
            assert!(
                !over.first_view.contains(&moved),
                "{moved} left the first view at {class:?}: {:?}",
                over.first_view
            );
            assert!(
                over.overflow.contains(&moved),
                "{moved} behind the overflow at {class:?}: {:?}",
                over.overflow
            );
            assert_eq!(over.screen.len(), usize::from(PREVIEW_ROWS));
        }
    }

    /// An override row for an element the table has no row for is added, and
    /// a replaced row keeps what governs the element.
    #[test]
    fn overlaid_replaces_and_adds_rows() {
        let base = fauna_ui_ids::PLACEMENTS;
        // A row with a `shown_when` where the table has one, else any row.
        let governed = base
            .iter()
            .find(|p| p.shown_when.is_some())
            .or_else(|| base.first())
            .expect("the generated table has rows");
        let table = overlaid(
            base,
            &[
                row(governed.page, governed.id, "settings", "account-settings"),
                row(
                    "notifications",
                    "an-element-with-no-row",
                    "back",
                    "disclosure",
                ),
            ],
        )
        .unwrap();
        assert_eq!(table.len(), base.len() + 1);
        let replaced = fauna_core::presentation::find(table, governed.page, governed.id).unwrap();
        assert_eq!(replaced.tier, TierByClass::all(Tier::Settings));
        assert_eq!(replaced.surface, "account-settings");
        assert_eq!(replaced.shown_when, governed.shown_when);
        let added =
            fauna_core::presentation::find(table, "notifications", "an-element-with-no-row")
                .unwrap();
        assert_eq!(added.surface, "disclosure");
        assert!(overlaid(base, &[row("notifications", "x", "sideways", "page")]).is_err());
    }
}
