pub mod destinations;
pub mod file_list;
pub mod restore;
pub mod snapshot_list;
pub mod snapshot_restore;

use adw::prelude::*;
use std::rc::Rc;
use std::sync::Arc;

use fauna_backups_machine::{BackupsMachine, BackupsObserver, build_backups_machine};
use fauna_core::possibility::Possibility;

use crate::client::FaunaClient;

/// Handles for backups view widgets that need dynamic updates.
pub struct BackupsHandles {
    // The snapshot half's widgets are deliberately NOT surfaced here. They are
    // owned by the page's own render loop, which is the only thing that writes
    // them — every mutation is a `BackupsMachine` gesture, so there is nothing
    // for app.rs to poke. Handing them out again is how a second writer, with
    // its own idea of the page's state, used to get in.
    /// The file list box — populated from the machine's opened detail.
    pub snapshot_file_list_box: gtk::ListBox,
    pub detail_header: adw::HeaderBar,
    /// The shared-Rust `BackupsMachine`. app.rs refreshes it on auth; the page
    /// refreshes it again on every nav (`connect_map`).
    pub machine: Arc<BackupsMachine>,
    /// Restore surfaces (history list, divergence banner/modal, local
    /// restore action) — see `restore.rs`.
    pub restore: restore::RestoreHandles,
    /// The destinations section's own re-read (what its `connect_map` runs) —
    /// the store-change notice re-drives it while the page is open
    /// (`crate::store_surfaces`).
    pub destinations_refresh: Rc<dyn Fn()>,
}

/// A press asks the answer its control was painted from again (`ui/README.md`
/// § Offer only what is possible, rule 7): `true` when the gesture may run;
/// otherwise the reason goes on the page's one `error-message`, never a silent
/// no-op. An absent answer is a control that is not offered at all — a stale
/// press on it does nothing.
pub(crate) fn allowed(error_label: &gtk::Label, answer: &Possibility) -> bool {
    match answer {
        Possibility::Possible => true,
        Possibility::Blocked { reason } => {
            error_label.add_css_class("error");
            crate::settings::render_error_label(
                error_label,
                Some(&reason.resolve(crate::i18n::strings::lookup)),
            );
            false
        }
        Possibility::Absent => false,
    }
}

/// [`crate::possible::paint`] for an icon-only button, whose tooltip is also
/// its only visible name: blocked, the tooltip carries the reason (the seam's
/// own write); live, it goes back to naming the button rather than to nothing.
pub(crate) fn paint_icon(button: &gtk::Button, name: &str, answer: Possibility) {
    crate::possible::paint(button, None, answer);
    if button.tooltip_text().is_none() {
        button.set_tooltip_text(Some(name));
    }
}

crate::async_helper::snapshot_wake_observer!(
    /// Bridges `BackupsMachine` notifications to the GTK main loop: each
    /// `on_changed` pushes a tick onto an `async-channel` the render loop drains.
    /// The same `GtkObserver` shape the Devices/Folders pages use — gestures run
    /// on the client's tokio runtime, so the thread-safe sender is the hand-off.
    GtkBackupsObserver,
    BackupsObserver
);

/// The restore + destinations section's height bounds, in GTK units: the
/// lower pair while the split is collapsed (a window down to the 480-unit
/// floor), the higher one wider — macos's `BackupSplitView` figures.
const SECTION_MIN_COMPACT: i32 = 96;
const SECTION_MAX_COMPACT: i32 = 180;
const SECTION_MIN_WIDER: i32 = 140;
const SECTION_MAX_WIDER: i32 = 420;
/// The snapshot list's own floor, in GTK units — what it keeps when the page
/// is laid out at its minimum inside the page scroller.
pub(crate) const SNAPSHOT_LIST_MIN_HEIGHT: i32 = 120;

/// Build the full backups view: the audit banners, then the navigation split
/// (snapshot list beside the open snapshot's detail), then the restore and
/// destination section beneath both panes.
/// Returns the page and widget handles.
pub fn build_backups_view(client: &Rc<FaunaClient>) -> (gtk::ScrolledWindow, BackupsHandles) {
    // ── Machine + observer wiring ───────────────────────────────────────
    let (tx, rx) = crate::async_helper::snapshot_wake_channel();
    // The carve-out controls (a file's download, the whole-snapshot restore)
    // paint from the connection word, which moves without a machine tick: a
    // change of it owes this page the same repaint a tick does.
    {
        let tx = tx.clone();
        crate::offline_gate::on_connection_change(Rc::new(move || {
            let _ = tx.try_send(());
        }));
    }
    let observer: Arc<dyn BackupsObserver> = Arc::new(GtkBackupsObserver { tx });
    // Custody is a construction input, so a sealed set's snapshot paths arrive
    // opened rather than as envelopes (`behavior/path-sealing.md` § THE
    // CONSUMER-WIRING RULE) — the machine never bypasses sealing, it is wired
    // through it.
    let machine = build_backups_machine(
        Arc::clone(client.nest_rpc()),
        observer,
        client.label_custody(),
    );
    // Row provenance: manual creates stamp this shell's stable sync device id
    // when it has one. A device with no id records an unattributed snapshot
    // rather than refusing the capture.
    machine.set_device_id(crate::sync::device_id().ok().map(|id| id.to_vec()));

    // The destinations section is built first because it owns the page's one
    // `error-message`, which every half's press refusal writes to.
    let (audit_alerts, destinations_box, error_label, destinations_refresh) =
        destinations::build_destinations_section(client);

    let (list_widget, snapshot_handles) =
        snapshot_list::build_snapshot_list(client, &machine, &error_label);

    let list_page = adw::NavigationPage::builder()
        .title(crate::i18n::strings::backups::TITLE)
        .child(&list_widget)
        .build();

    // Content holds the open snapshot's detail: its file list and the
    // whole-snapshot restore (`ui/backups.md` § Whole-snapshot restore).
    let content_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let (file_list_widget, snapshot_file_list_box, detail_header) =
        file_list::build_snapshot_file_list(crate::i18n::strings::backups::SNAPSHOT_TITLE);
    content_box.append(&file_list_widget);
    let restore_panel = snapshot_restore::SnapshotRestorePanel::build(client, &error_label);
    content_box.append(&restore_panel.widget);

    let detail_page = adw::NavigationPage::builder()
        .title(crate::i18n::strings::backups::SNAPSHOT_TITLE)
        .child(&content_box)
        .build();

    let split = adw::NavigationSplitView::new();
    split.set_sidebar(Some(&list_page));
    split.set_content(Some(&detail_page));
    split.set_vexpand(true);

    // The always-shown surfaces belong to the page, not to either pane — the
    // shape macos paints at every class (`BackupSplitView.swift`): the
    // `backup-audit-alert` banners at the top of the page, outside every
    // scroller, so a warning that a backup is not keeping up is visible
    // without scrolling (`docs/goal/ui/backups.md` § Audit-alert surface);
    // the restore surfaces (history + local restore action) and the
    // destination list, with the page's one `error-message`, beneath both
    // panes. So a collapsed split reaches them with no snapshot open
    // (`docs/goal/ui/README.md` § Navigation model → *Page shape per class*:
    // compact opens on the list unless a snapshot is open), and a refusal
    // from the pushed detail still reaches the one `error-message`.
    let (restore_box, restore_handles) = restore::build_restore_section(client, &error_label);
    let scroll_inner = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scroll_inner.append(&restore_box);
    scroll_inner.append(&destinations_box);
    let restore_scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .child(&scroll_inner)
        .build();
    // Its natural height is a ceiling, never a demand: the section takes up
    // to its cap and scrolls within itself, so the panes above keep the rest.
    // Collapsed, the window may be the 480-unit floor, so the cap is lower —
    // macos's 180 / 420 points.
    let size_section = {
        let restore_scrolled = restore_scrolled.clone();
        move |collapsed: bool| {
            let (min, max) = if collapsed {
                (SECTION_MIN_COMPACT, SECTION_MAX_COMPACT)
            } else {
                (SECTION_MIN_WIDER, SECTION_MAX_WIDER)
            };
            // Order matters: GTK refuses a max below the current min.
            restore_scrolled.set_min_content_height(-1);
            restore_scrolled.set_max_content_height(max);
            restore_scrolled.set_min_content_height(min);
        }
    };
    size_section(split.is_collapsed());
    split.connect_collapsed_notify(move |sp| size_section(sp.is_collapsed()));

    let page_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page_box.append(&audit_alerts);
    page_box.append(&split);
    page_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    page_box.append(&restore_scrolled);
    // Where the window is shorter than the page's minimum — a compact window
    // down to the 480-unit floor, under its header and bar — the page scrolls
    // as one column, so the section beneath the split is reached by scrolling
    // rather than laid out below the window's bottom. Taller, the scroller
    // gives the page the whole height and never shows.
    let page = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .child(&page_box)
        .build();

    // ── Render loop ─────────────────────────────────────────────────────
    // One pass per observer tick paints the whole snapshot half off a single
    // `machine.snapshot()`, so no two surfaces can read different states.
    {
        let machine = Arc::clone(&machine);
        let client = Rc::clone(client);
        let file_list_box = snapshot_file_list_box.clone();
        let restore_panel = Rc::clone(&restore_panel);
        let error_label = error_label.clone();
        // `SnapshotPaneHandles` lives in the returned `BackupsHandles`, so the
        // loop keeps its own clone — a refcount bump over the same widgets.
        let panes = snapshot_handles.clone();
        let split_weak = split.downgrade();
        crate::async_helper::spawn_wake_loop(rx, move || {
            {
                let page = machine.snapshot();
                // The open snapshot is the page's selection: a collapsed split
                // shows its detail with the way back to the list.
                if let Some(split) = split_weak.upgrade() {
                    let open = page.detail.as_ref().map(|d| d.snapshot_id.to_string());
                    crate::layout_class::note_selection(&split, open.as_deref());
                }
                snapshot_list::render_snapshot_pane(&panes, &machine, &page, &client);
                file_list::populate_snapshot_file_list(
                    &file_list_box,
                    page.detail.as_ref(),
                    &client,
                    &error_label,
                );
                restore_panel.update(page.detail.as_ref());
                // The machine's `error` is the page's ONE `error-message`
                // (e2e Rule 2). A completed check with errors is NOT one — it
                // reports through the check-result surface (rule 6).
                let text = page
                    .error
                    .as_ref()
                    .map(|t| t.clone().resolve(crate::i18n::strings::lookup));
                crate::settings::render_error_label(&error_label, text.as_deref());
            }
            glib::ControlFlow::Continue
        });
    }

    // Refresh the machine off WS-RPC whenever the page becomes visible, the
    // same `connect_map` shape the Devices / Folders sub-pages use.
    {
        let machine = Arc::clone(&machine);
        let handle = client.runtime_handle();
        split.connect_map(move |_| {
            let machine = Arc::clone(&machine);
            handle.spawn(async move { machine.refresh().await });
        });
    }

    let handles = BackupsHandles {
        snapshot_file_list_box,
        detail_header,
        machine,
        restore: restore_handles,
        destinations_refresh,
    };

    (page, handles)
}
