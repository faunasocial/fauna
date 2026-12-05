//! Shared widget-layout helpers for the settings + admin shells.

use adw::prelude::*;

/// Pin every clamped page column to the window's left edge instead of GTK's
/// default centering.
///
/// `adw::PreferencesPage` wraps its groups in an internal `AdwClampScrollable`
/// whose child defaults to `halign: Fill`, which `AdwClampLayout` renders
/// *centered* once the window grows wider than the clamp's maximum size — so on
/// a wide window every settings/admin page floats in the middle with large
/// empty gutters. Setting that child to `halign: Start` keeps the readable
/// max-width column but left-aligns it.
///
/// Recursively walks `root`'s widget tree and re-aligns every `adw::Clamp` /
/// `adw::ClampScrollable` it finds, so a single call on a shell's content box
/// covers all of its stacked pages — no per-page wiring at the ~20 mount sites.
/// Defensive: a clamp with no child (or a future libadwaita template change
/// that hides the clamp) is simply skipped, so the worst case is a page that
/// stays centered, never a panic.
pub fn left_align_clamped_pages(root: &impl IsA<gtk::Widget>) {
    let mut next = root.as_ref().first_child();
    while let Some(widget) = next {
        next = widget.next_sibling();

        // Either clamp variant exposes its single child the same way.
        let clamp_child = widget
            .downcast_ref::<adw::ClampScrollable>()
            .and_then(|c| c.child())
            .or_else(|| widget.downcast_ref::<adw::Clamp>().and_then(|c| c.child()));

        match clamp_child {
            Some(child) => child.set_halign(gtk::Align::Start),
            None => left_align_clamped_pages(&widget),
        }
    }
}

/// Remove every row from a `gtk::ListBox`, keeping its placeholder.
///
/// The placeholder is a child of the list like the rows are, so the
/// `while let Some(c) = list.first_child() { list.remove(&c) }` clear also
/// removes it — GTK treats removing the placeholder as `set_placeholder(None)`
/// — and an empty list then paints nothing at all. That is how the feed's empty
/// state never showed after the first render (`ui/feed.md` § Errors & edge
/// cases). Every child `append` adds is wrapped in a `gtk::ListBoxRow`; the
/// placeholder never is, so the row test is exact.
pub fn clear_list_box_rows(list: &gtk::ListBox) {
    let mut next = list.first_child();
    while let Some(child) = next {
        next = child.next_sibling();
        if child.is::<gtk::ListBoxRow>() {
            list.remove(&child);
        }
    }
}

/// Page-content scaffolding for a settings sub-page built outside
/// `adw::PreferencesPage` (which already centers/clamps its own content): a
/// centered, fixed-width column matching the rest of Settings. `spacing`
/// varies per page (Personalization uses 16, Devices/Folders 24 — a genuine
/// per-page choice both doc comments already called "matching the other
/// settings sub-pages" without ever centralizing the shared shape underneath
/// it — round 170 of the shared-Rust harvest sweep), so it stays a parameter rather than a hard-coded pick.
pub fn page_box(spacing: i32) -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .spacing(spacing)
        .halign(gtk::Align::Center)
        // No width request: page content never asks for more than the 320-unit
        // floor (`docs/goal/ui/README.md` § Navigation model → *Floors*); the
        // column takes its content's natural width, centred.
        .build()
}

/// A page's row of actions that wraps onto a second line when the window is
/// narrower than the row: the page-wide actions a header bar held, which in a
/// header could never wrap and, beside the window controls, asked for more
/// than the 320-unit floor (`docs/goal/ui/README.md` § Navigation model →
/// *Floors*). Each action keeps its own id and handlers; the row's cells take
/// no focus and no selection, so a press and a keyboard focus land on the
/// action itself. [`append_action`] adds one.
pub fn action_row() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .activate_on_single_click(false)
        .homogeneous(false)
        .min_children_per_line(1)
        .max_children_per_line(16)
        .column_spacing(6)
        .row_spacing(6)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(12)
        .margin_end(12)
        .build()
}

/// Add `widget` to an [`action_row`], its cell taking no focus and following
/// the widget's visibility (a hidden action leaves no gap).
pub fn append_action(row: &gtk::FlowBox, widget: &impl IsA<gtk::Widget>) {
    let cell = gtk::FlowBoxChild::new();
    cell.set_focusable(false);
    cell.set_child(Some(widget));
    widget
        .bind_property("visible", &cell, "visible")
        .sync_create()
        .build();
    row.append(&cell);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clear keeps the placeholder: after rows come and go, an empty list
    /// still carries it, and the automation walk finds it.
    #[test]
    fn clearing_rows_keeps_the_placeholder() {
        crate::testid::run_on_gtk_thread(|| {
            let list = gtk::ListBox::new();
            let empty = gtk::Label::new(Some("No posts yet."));
            crate::testid::set_test_id(&empty, fauna_ui_ids::FEED_EMPTY_STATE);
            list.set_placeholder(Some(&empty));
            list.append(&gtk::Label::new(Some("a row")));
            list.append(&gtk::Label::new(Some("another")));

            clear_list_box_rows(&list);

            let root: gtk::Widget = list.upcast();
            assert_eq!(
                crate::automation::find::count_in(&root, fauna_ui_ids::FEED_EMPTY_STATE),
                1
            );
            let mut children = 0;
            let mut c = root.first_child();
            while let Some(w) = c {
                assert!(!w.is::<gtk::ListBoxRow>(), "a row survived the clear");
                children += 1;
                c = w.next_sibling();
            }
            assert_eq!(children, 1, "only the placeholder is left");
        });
    }
}
