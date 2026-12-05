//! The user-facing "Export mailbox" wizard page (linux; the mail-UX seed's lead
//! app).
//!
//! A five-step wizard (Format → Scope → Confirm → Progress → Done) that pulls the
//! user's mail-area state out in one of three MUA-portable formats, sealed-blob
//! delivered. Target behavior: `docs/goal/behavior/mail-export.md` § UX shape /
//! § Session row model / § Wire shapes. UX/IDs: `tests/e2e-unified/ui.yaml`
//! `mail-export` page + `mail-export-mailbox-progress-list` component.
//!
//! Per `mail-export.md` § Where logic lives this layer holds **no** business
//! logic — it is a dumb renderer of [`MailExportSnapshot`] + dispatcher of
//! [`MailExportAction`]; the wizard FSM (step transitions, format pick, scope
//! default-selection, the start/pause/resume/cancel sequencing) lives in the
//! shared `fauna_client_mail_settings::export` machine (priority #2/#4), the prior
//! art the other five apps lift. Direct sibling: `settings/mail_spam.rs`.
//!
//! # One element set, shown conditionally by step
//!
//! All five steps' `mail-export-*` widgets are built once into the tree (so every
//! ui.yaml ID is statically present); `render()` shows only the active step's
//! group (same pattern the goal doc names — `mail-add-credential`'s conditional
//! fields). The Format→Scope→Confirm navigation is client-side, on the SHARED
//! `wizard-next-button` / `wizard-back-button` ids (real ui.yaml elements here
//! since the 2026-08-29 approval that mirrored `mail-import`'s already-ratified
//! shape — they were untagged before); the durable commit is the tagged
//! `mail-export-start-button`.
//!
//! Each shared nav id is painted TWICE (Format+Scope each carry a Next,
//! Scope+Confirm each carry a Back) and is disambiguated purely by the step
//! gating above: `automation::find` prunes non-showing subtrees, so exactly one
//! of each is findable at a time — the same mechanism that keeps a background
//! stack page's `error-message` from shadowing the live one. That is why the
//! non-Format groups are built `visible(false)` rather than merely hidden on
//! the first render: an ambiguous window between build and first hydrate would
//! be a real flake. `settings/mail_import.rs` is the twin, built the same way.
//!
//! # This page drives the export (`mail-export.md` § Implementation status today)
//!
//! The machine has key custody (`mail_glue::build_mail_export_machine`), so the
//! page does the three things custody obliges — tui's leg, lifted:
//!
//! 1. **It spawns `MailExportMachine::run_export`** after a `Start` or `Resume`
//!    whose post-dispatch snapshot reads `Running` (`after_snapshot`). Custody
//!    and the spawn land together: custody alone would open a session nothing
//!    drives — a Progress screen stuck at zero holding one of the user's three
//!    concurrency slots.
//! 2. **It repaints Progress on a tick** while the loop mutates the machine's
//!    snapshot (`start_progress_tick`, `mail_import.rs`'s twin). The tick only
//!    renders; Cancel's two-click arm is widget state (`wire_two_click`), which
//!    `render()` never touches, so a repaint cannot disarm a Cancel the user just
//!    armed — the trap tui's `disarm_cancel` exists for.
//! 3. **Download runs § Download flow** (`MailExportAction::Download`): the
//!    archive lands in the user's downloads directory and the Done summary says
//!    where (`mail_export.saved_summary_fmt`), so the press is visible; a refused
//!    archive surfaces on `error-message` and leaves no file behind.

use fauna_ui_ids as ids;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;

use fauna_client_mail_settings::{
    ExportFormat, ExportSessionState, ExportStep, MailExportAction, MailExportMachine,
    MailExportSnapshot,
};

use crate::async_helper::spawn_with_snapshot;
use crate::i18n::strings::mail_export as S;
use crate::testid::set_test_id;

/// Handles to the widgets the snapshot renders into.
#[derive(Clone)]
struct ExportWidgets {
    error_label: gtk::Label,

    // Step 1 — Format.
    format_group: adw::PreferencesGroup,
    format_picker: gtk::DropDown,

    // Step 2 — Scope.
    scope_group: adw::PreferencesGroup,
    mailboxes_group: adw::PreferencesGroup,
    mailbox_rows: Rc<std::cell::RefCell<Vec<gtk::CheckButton>>>,
    mailboxes_placeholder: adw::ActionRow,
    date_from_input: gtk::Entry,
    date_to_input: gtk::Entry,
    strip_headers_toggle: gtk::Switch,
    /// The Scope step's `wizard-next-button` — painted from
    /// `MailExportSnapshot::next_possibility` (`mail-export.md` § Wizard steps).
    scope_next: gtk::Button,

    // Step 3 — Confirm.
    confirm_group: adw::PreferencesGroup,
    /// `mail-export-start-button` — painted from `start_possibility`.
    start_button: gtk::Button,
    confirm_row: adw::ActionRow,
    confirm_summary: gtk::Label,

    // Step 4 — Progress.
    progress_group: adw::PreferencesGroup,
    progress_summary: gtk::Label,
    progress_bar: gtk::ProgressBar,
    progress_controls_row: adw::ActionRow,
    dismiss_row: adw::ActionRow,
    // The run controls, painted from `run_control_possibility` in `render`
    // (clones of the buttons `WizardButtons` wires).
    pause_button: gtk::Button,
    resume_button: gtk::Button,
    cancel_button: gtk::Button,
    error_log: gtk::Label,
    mailbox_progress_group: adw::PreferencesGroup,
    mailbox_progress_rows: Rc<std::cell::RefCell<Vec<adw::ActionRow>>>,

    // Step 5 — Done.
    done_group: adw::PreferencesGroup,
    done_summary: gtk::Label,
    download_url: gtk::Label,
    /// `mail-export-download-button` — painted from the offline carve-out
    /// answer ([`paint_download`]); also threaded into `WizardButtons`.
    download_button: gtk::Button,
}

/// Everything the page's handlers + render need. `Rc`-shared into every closure.
struct ExportCtx {
    machine: Arc<MailExportMachine>,
    rt: tokio::runtime::Handle,
    /// Set while `render()` programmatically updates the format picker, so its
    /// `selected_notify` handler doesn't echo the change back as a dispatch.
    syncing: Cell<bool>,
    /// Set while the Progress repaint tick is scheduled, so a second
    /// `Start`/`Resume` never stacks a second timer.
    ticking: Cell<bool>,
    w: ExportWidgets,
}

/// A tagged wizard nav button (Next / Back). These carry the SHARED
/// `wizard-next-button` / `wizard-back-button` ids — real ui.yaml elements on
/// this page since the 2026-08-29 approval that mirrored `mail-import`'s
/// already-ratified shape. Each id is painted twice (Format+Scope carry a Next,
/// Scope+Confirm carry a Back) and is disambiguated purely by step gating:
/// `automation::find` prunes non-showing subtrees, so exactly one of each is
/// findable at a time. That is why the non-Format groups are built
/// `visible(false)` rather than merely hidden on the first render.
fn nav_button(id: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(label)
        .valign(gtk::Align::Center)
        .build();
    set_test_id(&button, id);
    button
}

/// Build the "Export mailbox" wizard page.
pub fn build_mail_export_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title(S::TITLE)
        .icon_name("document-save-symbolic")
        .build();

    // --- Heading + page-level error (always visible) ---
    let top_group = adw::PreferencesGroup::builder()
        .title(S::TITLE)
        .description(S::DESCRIPTION)
        .build();
    top_group.set_header_suffix(Some(&super::marker("page-heading")));
    let error_label = gtk::Label::builder().visible(false).build();
    set_test_id(&error_label, ids::ERROR_MESSAGE);
    let error_row = adw::ActionRow::builder().activatable(false).build();
    error_row.add_suffix(&error_label);
    top_group.add(&error_row);
    page.add(&top_group);

    // === Step 1 — Format =====================================================
    let format_group = adw::PreferencesGroup::builder()
        .title(S::FORMAT_TITLE)
        .build();
    // mail-export-format-picker — a 3-way DropDown (the in-process agent reads it
    // via driver.select). value-via-state, ID on the DropDown.
    let format_picker =
        gtk::DropDown::from_strings(&[S::FORMAT_MBOX, S::FORMAT_MAILDIR, S::FORMAT_EML]);
    format_picker.set_valign(gtk::Align::Center);
    set_test_id(&format_picker, ids::MAIL_EXPORT_FORMAT_PICKER);
    let format_row = adw::ActionRow::builder().title(S::FORMAT_TITLE).build();
    format_row.add_suffix(&format_picker);
    format_group.add(&format_row);
    let format_next = nav_button(ids::WIZARD_NEXT_BUTTON, S::NEXT);
    let format_next_row = adw::ActionRow::builder().activatable(false).build();
    format_next_row.add_suffix(&format_next);
    format_group.add(&format_next_row);
    page.add(&format_group);

    // === Step 2 — Scope ======================================================
    let scope_group = adw::PreferencesGroup::builder()
        .title(S::SCOPE_TITLE)
        .visible(false)
        .build();
    // mail-export-scope-mailboxes — the multi-select container (per-mailbox
    // CheckButtons are rebuilt from the snapshot; the ID rides the group marker).
    let mailboxes_group = adw::PreferencesGroup::builder()
        .title(S::SCOPE_MAILBOXES_LABEL)
        .visible(false)
        .build();
    mailboxes_group.set_header_suffix(Some(&super::marker("mail-export-scope-mailboxes")));
    let mailboxes_placeholder = adw::ActionRow::builder()
        .title(S::SCOPE_MAILBOXES_EMPTY)
        .build();
    mailboxes_group.add(&mailboxes_placeholder);

    let date_from_input = gtk::Entry::builder()
        .placeholder_text(S::SCOPE_DATE_FROM_PLACEHOLDER)
        .build();
    set_test_id(&date_from_input, ids::MAIL_EXPORT_SCOPE_DATE_FROM);
    let date_from_row = adw::ActionRow::builder().activatable(false).build();
    date_from_row.add_suffix(&date_from_input);

    let date_to_input = gtk::Entry::builder()
        .placeholder_text(S::SCOPE_DATE_TO_PLACEHOLDER)
        .build();
    set_test_id(&date_to_input, ids::MAIL_EXPORT_SCOPE_DATE_TO);
    let date_to_row = adw::ActionRow::builder().activatable(false).build();
    date_to_row.add_suffix(&date_to_input);

    let strip_headers_toggle = gtk::Switch::builder().valign(gtk::Align::Center).build();
    set_test_id(
        &strip_headers_toggle,
        ids::MAIL_EXPORT_SCOPE_STRIP_HEADERS_TOGGLE,
    );
    let strip_row = adw::ActionRow::builder()
        .title(S::SCOPE_STRIP_HEADERS_LABEL)
        .subtitle(S::SCOPE_STRIP_HEADERS_SUBTITLE)
        .activatable(false)
        .build();
    strip_row.add_suffix(&strip_headers_toggle);

    scope_group.add(&date_from_row);
    scope_group.add(&date_to_row);
    scope_group.add(&strip_row);

    let scope_back = nav_button(ids::WIZARD_BACK_BUTTON, S::BACK);
    let scope_next = nav_button(ids::WIZARD_NEXT_BUTTON, S::NEXT);
    let scope_nav_row = adw::ActionRow::builder().activatable(false).build();
    scope_nav_row.add_suffix(&scope_back);
    scope_nav_row.add_suffix(&scope_next);
    scope_group.add(&scope_nav_row);

    // Step 2 is two top-level groups (both gated visible at the Scope step): the
    // mailbox multi-select, then the scope fields.
    page.add(&mailboxes_group);
    page.add(&scope_group);

    // === Step 3 — Confirm ====================================================
    let confirm_group = adw::PreferencesGroup::builder()
        .title(S::CONFIRM_TITLE)
        .visible(false)
        .build();
    let confirm_summary = super::blank_value_marker("mail-export-confirm-summary");
    let confirm_row = adw::ActionRow::builder().title(S::CONFIRM_TITLE).build();
    confirm_row.add_suffix(&confirm_summary);
    confirm_group.add(&confirm_row);
    let start_button = gtk::Button::builder()
        .label(S::START_BUTTON)
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    set_test_id(&start_button, ids::MAIL_EXPORT_START_BUTTON);
    let confirm_back = nav_button(ids::WIZARD_BACK_BUTTON, S::BACK);
    let confirm_nav_row = adw::ActionRow::builder().activatable(false).build();
    confirm_nav_row.add_suffix(&confirm_back);
    confirm_nav_row.add_suffix(&start_button);
    confirm_group.add(&confirm_nav_row);
    page.add(&confirm_group);

    // === Step 4 — Progress ===================================================
    let progress_group = adw::PreferencesGroup::builder()
        .title(S::PROGRESS_TITLE)
        .visible(false)
        .build();
    let progress_summary = super::blank_value_marker("mail-export-progress-summary");
    let progress_summary_row = adw::ActionRow::builder().title(S::PROGRESS_TITLE).build();
    progress_summary_row.add_suffix(&progress_summary);
    progress_group.add(&progress_summary_row);
    let progress_bar = gtk::ProgressBar::builder()
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    set_test_id(&progress_bar, ids::MAIL_EXPORT_PROGRESS_BAR);
    progress_group.add(&progress_bar);

    let pause_button = gtk::Button::builder()
        .label(S::PAUSE_BUTTON)
        .valign(gtk::Align::Center)
        .build();
    set_test_id(&pause_button, ids::MAIL_EXPORT_PAUSE_BUTTON);
    let resume_button = gtk::Button::builder()
        .label(S::RESUME_BUTTON)
        .valign(gtk::Align::Center)
        .build();
    set_test_id(&resume_button, ids::MAIL_EXPORT_RESUME_BUTTON);
    let cancel_button = gtk::Button::builder()
        .label(S::CANCEL_BUTTON)
        .valign(gtk::Align::Center)
        .css_classes(["destructive-action"])
        .build();
    set_test_id(&cancel_button, ids::MAIL_EXPORT_CANCEL_BUTTON);
    let progress_controls_row = adw::ActionRow::builder().activatable(false).build();
    progress_controls_row.add_suffix(&pause_button);
    progress_controls_row.add_suffix(&resume_button);
    progress_controls_row.add_suffix(&cancel_button);
    progress_group.add(&progress_controls_row);
    // A failed export is a record, not a run (`mail-export.md` § A failed export
    // is a record the wizard shows until the user moves on): the three controls
    // give way to this one, the Done step's discard under its own label. It
    // carries the same id as the Done step's button — `automation::find` prunes
    // the non-showing group, so exactly one is findable (`nav_button`).
    let dismiss_button = gtk::Button::builder()
        .label(S::DISMISS_FAILED_BUTTON)
        .valign(gtk::Align::Center)
        .build();
    set_test_id(&dismiss_button, ids::MAIL_EXPORT_DISCARD_BUTTON);
    let dismiss_row = adw::ActionRow::builder()
        .activatable(false)
        .visible(false)
        .build();
    dismiss_row.add_suffix(&dismiss_button);
    progress_group.add(&dismiss_row);

    let error_log = super::blank_value_marker("mail-export-error-log");
    let error_log_row = adw::ActionRow::builder().title(S::ERROR_LOG_TITLE).build();
    error_log_row.add_suffix(&error_log);
    progress_group.add(&error_log_row);

    let mailbox_progress_group = adw::PreferencesGroup::new();
    mailbox_progress_group
        .set_header_suffix(Some(&super::marker("mail-export-mailbox-progress-list")));
    progress_group.add(&mailbox_progress_group);
    page.add(&progress_group);

    // === Step 5 — Done =======================================================
    let done_group = adw::PreferencesGroup::builder()
        .title(S::DONE_TITLE)
        .visible(false)
        .build();
    let done_summary = super::blank_value_marker("mail-export-done-summary");
    let done_summary_row = adw::ActionRow::builder().title(S::DONE_TITLE).build();
    done_summary_row.add_suffix(&done_summary);
    done_group.add(&done_summary_row);
    let download_button = gtk::Button::builder()
        .label(S::DOWNLOAD_BUTTON)
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    set_test_id(&download_button, ids::MAIL_EXPORT_DOWNLOAD_BUTTON);
    paint_download(&download_button);
    // The connection word moved, so the carve-out answer may have.
    {
        let weak = download_button.downgrade();
        crate::offline_gate::on_connection_change(Rc::new(move || {
            if let Some(button) = weak.upgrade() {
                paint_download(&button);
            }
        }));
    }
    let download_row = adw::ActionRow::builder().activatable(false).build();
    download_row.add_suffix(&download_button);
    done_group.add(&download_row);
    let download_url = super::blank_value_marker("mail-export-download-url");
    let download_url_row = adw::ActionRow::builder()
        .title(S::DOWNLOAD_URL_LABEL)
        .build();
    download_url_row.add_suffix(&download_url);
    done_group.add(&download_url_row);
    let discard_button = gtk::Button::builder()
        .label(S::DISCARD_BUTTON)
        .valign(gtk::Align::Center)
        .build();
    set_test_id(&discard_button, ids::MAIL_EXPORT_DISCARD_BUTTON);
    let discard_row = adw::ActionRow::builder().activatable(false).build();
    discard_row.add_suffix(&discard_button);
    done_group.add(&discard_row);
    page.add(&done_group);

    let widgets = ExportWidgets {
        error_label,
        format_group,
        format_picker,
        scope_group,
        mailboxes_group,
        mailbox_rows: Rc::new(std::cell::RefCell::new(Vec::new())),
        mailboxes_placeholder,
        date_from_input,
        date_to_input,
        strip_headers_toggle,
        scope_next: scope_next.clone(),
        confirm_group,
        start_button: start_button.clone(),
        confirm_row,
        confirm_summary,
        progress_group,
        progress_summary,
        progress_bar,
        progress_controls_row,
        dismiss_row,
        pause_button: pause_button.clone(),
        resume_button: resume_button.clone(),
        cancel_button: cancel_button.clone(),
        error_log,
        mailbox_progress_group,
        mailbox_progress_rows: Rc::new(std::cell::RefCell::new(Vec::new())),
        done_group,
        done_summary,
        download_url,
        download_button: download_button.clone(),
    };
    // Re-read the export sessions every time the page is shown — tui's
    // self-hydrate-on-every-visit, and for its reasons: an export started,
    // finished, discarded or cancelled on another of the user's devices changes
    // what this page must show, and the settings shell builds every sub-page
    // once at app init, so without this the wizard would keep its build-time
    // hydrate for the whole run of the app (`mail_spam.rs`'s `connect_map`).
    if let Some(refresh) = wire_machine(
        widgets,
        WizardButtons {
            format_next,
            scope_back,
            scope_next,
            confirm_back,
            start_button,
            pause_button,
            resume_button,
            cancel_button,
            download_button,
            discard_button,
            dismiss_button,
        },
    ) {
        let refresh = Rc::new(refresh);
        let on_map = Rc::clone(&refresh);
        page.connect_map(move |_| on_map());
        // The page already open when another device starts, finishes, fails or
        // dismisses an export (`StaleSurfaces::mail_export`, `mail-export.md`
        // § A failed export is a record the wizard shows until the user moves
        // on): page-gated on GTK's map state, the same fact `connect_map` fires
        // on — a visit re-reads anyway, and a run's progress is one push per
        // chunk. The machine's `Refresh` ignores the nudge while it holds a run.
        let weak = page.downgrade();
        crate::settings::set_mail_export_rehydrate_handler(Rc::new(move || {
            if weak.upgrade().is_some_and(|p| p.is_mapped()) {
                refresh();
            }
        }));
    }

    page
}

/// The interaction buttons threaded into `wire_machine` (kept out of
/// `ExportWidgets`, which only holds widgets `render()` writes into).
struct WizardButtons {
    format_next: gtk::Button,
    scope_back: gtk::Button,
    scope_next: gtk::Button,
    confirm_back: gtk::Button,
    start_button: gtk::Button,
    pause_button: gtk::Button,
    resume_button: gtk::Button,
    cancel_button: gtk::Button,
    download_button: gtk::Button,
    discard_button: gtk::Button,
    dismiss_button: gtk::Button,
}

/// Connect the page to the shared `MailExportMachine`, hydrate on mount, and wire
/// every interaction. Returns the re-hydrate the page runs each time it is
/// shown; `None` (and a no-op) when no client is available (the unit test).
fn wire_machine(widgets: ExportWidgets, b: WizardButtons) -> Option<impl Fn() + 'static> {
    let Some(client) = crate::settings::get_client() else {
        // No machine: every gesture says so on `error-message` (rule 7:
        // never silent) instead of doing nothing.
        super::mail_gate::wire_unbuilt(
            &widgets.error_label,
            &[
                &b.format_next,
                &b.scope_back,
                &b.scope_next,
                &b.confirm_back,
                &b.start_button,
                &b.pause_button,
                &b.resume_button,
                &b.cancel_button,
                &b.download_button,
                &b.discard_button,
                &b.dismiss_button,
            ],
        );
        return None;
    };
    let machine = Arc::new(crate::mail_glue::build_mail_export_machine(&client));

    let ctx = Rc::new(ExportCtx {
        machine,
        rt: client.runtime_handle(),
        syncing: Cell::new(false),
        ticking: Cell::new(false),
        w: widgets,
    });

    hydrate_and_render(&ctx);

    // Format picker → SelectFormat (skip render()'s echo).
    {
        let ctx = Rc::clone(&ctx);
        ctx.w
            .format_picker
            .clone()
            .connect_selected_notify(move |dd| {
                if ctx.syncing.get() {
                    return;
                }
                dispatch_action(
                    &ctx,
                    MailExportAction::SelectFormat {
                        format: format_at(dd.selected()),
                    },
                );
            });
    }
    // Scope inputs.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.date_from_input.clone().connect_changed(move |e| {
            dispatch_action(
                &ctx,
                MailExportAction::SetDateFrom {
                    value: e.text().trim().to_string(),
                },
            );
        });
    }
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.date_to_input.clone().connect_changed(move |e| {
            dispatch_action(
                &ctx,
                MailExportAction::SetDateTo {
                    value: e.text().trim().to_string(),
                },
            );
        });
    }
    {
        let ctx = Rc::clone(&ctx);
        ctx.w
            .strip_headers_toggle
            .clone()
            .connect_active_notify(move |sw| {
                if ctx.syncing.get() {
                    return;
                }
                dispatch_action(
                    &ctx,
                    MailExportAction::SetStripHeaders { on: sw.is_active() },
                );
            });
    }

    // Navigation + lifecycle buttons.
    wire_dispatch(&ctx, &b.format_next, MailExportAction::Next);
    wire_dispatch(&ctx, &b.scope_back, MailExportAction::Back);
    // Scope's Next and the Start ask the machine's answer again at the press
    // (rule 6): blocked → the reason the button painted, on `error-message`.
    wire_asked(&ctx, &b.scope_next, MailExportAction::Next, |s| {
        s.next_possibility()
    });
    wire_dispatch(&ctx, &b.confirm_back, MailExportAction::Back);
    wire_asked(&ctx, &b.start_button, MailExportAction::Start, |s| {
        s.start_possibility()
    });
    // Pause, Resume and Cancel ask `run_control_possibility` again at the
    // press (rule 6).
    wire_asked(&ctx, &b.pause_button, MailExportAction::Pause, |s| {
        s.run_control_possibility()
    });
    wire_asked(&ctx, &b.resume_button, MailExportAction::Resume, |s| {
        s.run_control_possibility()
    });
    // Download asks its own answer first (rule 6): offline, the GET cannot
    // reach the nest, so the press refuses with the reason the button carries
    // on `error-message` rather than failing inside the stream.
    {
        let ctx = Rc::clone(&ctx);
        b.download_button.connect_clicked(move |_| {
            if download_allowed(&ctx.w.error_label) {
                dispatch_action(&ctx, MailExportAction::Download);
            }
        });
    }
    wire_dispatch(&ctx, &b.discard_button, MailExportAction::Discard);
    wire_dispatch(&ctx, &b.dismiss_button, MailExportAction::Discard);
    // Cancel is destructive — two-click inline confirm.
    let refresh_ctx = Rc::clone(&ctx);
    super::wire_two_click(
        &b.cancel_button,
        S::CANCEL_BUTTON,
        crate::i18n::strings::common::CONFIRM_Q,
        true,
        |_| {},
        |_| {},
        move || {
            let snap = ctx.machine.snapshot();
            if !crate::form_gate::refuse(&snap.run_control_possibility(), &ctx.w.error_label) {
                dispatch_action(&ctx, MailExportAction::Cancel);
            }
        },
    );
    Some(move || hydrate_and_render(&refresh_ctx))
}

/// Paint the Download from the offline carve-out answer
/// (`crate::offline_gate::carve_out_possibility`): the GET of the session's
/// `download_url` has no wire kind, so the carve-out answer stands in for it —
/// it needs a live nest, the backups page's file-download shape. Blocked → the
/// reason on its tooltip.
fn paint_download(button: &gtk::Button) {
    crate::possible::paint(button, None, crate::offline_gate::carve_out_possibility());
}

/// Ask the Download's answer again at the press: blocked → the reason on the
/// page's `error-message` and `false` (tui's `mail_export_download_possibility`
/// refusal).
fn download_allowed(error_label: &gtk::Label) -> bool {
    match crate::offline_gate::carve_out_possibility() {
        fauna_core::possibility::Possibility::Possible => true,
        fauna_core::possibility::Possibility::Blocked { reason } => {
            super::render_error_label(
                error_label,
                Some(&reason.resolve(crate::i18n::strings::lookup)),
            );
            false
        }
        fauna_core::possibility::Possibility::Absent => false,
    }
}

/// Wire a button whose press first asks `answer` of the machine's snapshot
/// (the one its paint came from — the date drafts are dispatched as typed, so
/// the snapshot already holds them): blocked → refused with the reason on
/// `error-message`, nothing dispatched.
fn wire_asked(
    ctx: &Rc<ExportCtx>,
    button: &gtk::Button,
    action: MailExportAction,
    answer: fn(&MailExportSnapshot) -> fauna_core::possibility::Possibility,
) {
    let ctx = Rc::clone(ctx);
    button.connect_clicked(move |_| {
        let snap = ctx.machine.snapshot();
        if crate::form_gate::refuse(&answer(&snap), &ctx.w.error_label) {
            return;
        }
        dispatch_action(&ctx, action.clone());
    });
}

/// Wire a button to a single fire-and-render action.
fn wire_dispatch(ctx: &Rc<ExportCtx>, button: &gtk::Button, action: MailExportAction) {
    let ctx = Rc::clone(ctx);
    button.connect_clicked(move |_| dispatch_action(&ctx, action.clone()));
}

/// `ExportFormat` for a DropDown position (0 = mbox, 1 = maildir, 2 = eml-zip).
fn format_at(index: u32) -> ExportFormat {
    match index {
        1 => ExportFormat::MaildirPlus,
        2 => ExportFormat::EmlZip,
        _ => ExportFormat::Mbox,
    }
}

/// DropDown position for an `ExportFormat`.
fn index_of(format: ExportFormat) -> u32 {
    match format {
        ExportFormat::Mbox => 0,
        ExportFormat::MaildirPlus => 1,
        ExportFormat::EmlZip => 2,
    }
}

fn hydrate_and_render(ctx: &Rc<ExportCtx>) {
    let machine = Arc::clone(&ctx.machine);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            let _ = machine.hydrate().await;
            machine.snapshot()
        },
        move |snap| render(&ctx_render, &snap),
    );
}

fn dispatch_action(ctx: &Rc<ExportCtx>, action: MailExportAction) {
    let should_run = matches!(action, MailExportAction::Start | MailExportAction::Resume);
    if should_run || matches!(action, MailExportAction::Download) {
        // The handle names the archive's root directory and the saved file, and
        // arrives after sign-in (`AccountLoaded`) or changes with the user — so
        // it is read here, at the gesture, never baked at page build.
        if let Some(handle) = crate::settings::get_handle() {
            ctx.machine.set_actor_handle(handle);
        }
    }
    let machine = Arc::clone(&ctx.machine);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            let _ = machine.dispatch(action).await;
            machine.snapshot()
        },
        move |snap| after_snapshot(&ctx_render, &snap, should_run),
    );
}

/// Render `snap`, and — when it followed a `Start`/`Resume` that actually landed
/// a `Running` session — spawn the drive loop and the Progress repaint tick
/// (`settings/mail_import.rs::after_snapshot`'s twin).
fn after_snapshot(ctx: &Rc<ExportCtx>, snap: &MailExportSnapshot, should_run: bool) {
    render(ctx, snap);
    if should_run && snap.session_state == Some(ExportSessionState::Running) {
        // Fire-and-forget: `run_export` mutates the machine's own snapshot as it
        // goes (a failure lands on the snapshot's `error` and the session is
        // failed nest-side), and the tick below is what repaints it.
        let machine = Arc::clone(&ctx.machine);
        ctx.rt.spawn(async move {
            if let Err(e) = machine.run_export().await {
                tracing::warn!("[settings/mail_export] run_export: {e:?}");
            }
        });
        start_progress_tick(ctx);
    }
}

/// Whether the Progress repaint tick keeps running. Two ends: the wizard
/// leaving Progress, and the canonical drop — the second
/// matters because a Paused or Errored session stays on Progress
/// (`export.rs`'s step mapping; `mail-export.md` § A failed export is a record
/// the wizard shows until the user moves on), so the step alone never ends it.
fn progress_tick_continues(still_current: bool, step: ExportStep) -> bool {
    still_current && step == ExportStep::Progress
}

/// Repaint the Progress screen from the machine while `run_export` runs — a
/// pure, synchronous snapshot read on the GTK thread, no RPC. Stops as soon as
/// the wizard leaves the Progress step (Done, or a Cancel that unwinds it).
fn start_progress_tick(ctx: &Rc<ExportCtx>) {
    if ctx.ticking.get() {
        return;
    }
    ctx.ticking.set(true);
    let ctx = Rc::clone(ctx);
    let generation = crate::actor_scope::current_generation();
    glib::timeout_add_local(
        std::time::Duration::from_millis(u64::from(super::mail_import::PROGRESS_TICK_MS)),
        move || {
            let snap = ctx.machine.snapshot();
            let (flow, painted) = progress_tick_fire(
                crate::actor_scope::poll_still_current,
                generation,
                &ctx.ticking,
                snap.step,
            );
            if painted {
                render(&ctx, &snap);
            }
            flow
        },
    );
}

/// One fire of the Progress tick, minus the GTK work: the closure above reads the
/// snapshot, calls this, and paints only when it answers `painted`. The generation
/// check is a parameter so a test drives it with a local counter
/// (`actor_scope::poll_still_current_in`), not the process-global one.
///
/// A retired tick paints nothing: the page and machine are the outgoing
/// account's (`account-scoping.md` in-memory corollary).
fn progress_tick_fire(
    still_current: impl FnOnce(u64) -> bool,
    generation: u64,
    ticking: &Cell<bool>,
    step: ExportStep,
) -> (glib::ControlFlow, bool) {
    let current = still_current(generation);
    let flow = if progress_tick_continues(current, step) {
        glib::ControlFlow::Continue
    } else {
        ticking.set(false);
        glib::ControlFlow::Break
    };
    (flow, current)
}

/// The Progress step's Pause / Resume / Cancel paint from the shared
/// `MailExportSnapshot::run_control_possibility` (absent on a failed export,
/// `mail-export.md` § A failed export is a record the wizard shows until the
/// user moves on); Dismiss is the one control that takes their place, shown
/// exactly while that answer hides them.
fn apply_progress_controls(
    controls_row: &adw::ActionRow,
    run_buttons: [&gtk::Button; 3],
    dismiss_row: &adw::ActionRow,
    snap: &MailExportSnapshot,
) {
    let answer = snap.run_control_possibility();
    for button in run_buttons {
        crate::possible::paint(button, None, answer.clone());
    }
    controls_row.set_visible(answer.is_shown());
    dismiss_row.set_visible(!answer.is_shown());
}

/// Render a `MailExportSnapshot` into the page widgets (GTK main thread).
fn render(ctx: &Rc<ExportCtx>, snap: &MailExportSnapshot) {
    let w = &ctx.w;

    super::render_error_label(&w.error_label, snap.error.as_deref());

    // Step-gated group visibility (the Scope step spans two groups).
    w.format_group.set_visible(snap.step == ExportStep::Format);
    w.mailboxes_group
        .set_visible(snap.step == ExportStep::Scope);
    w.scope_group.set_visible(snap.step == ExportStep::Scope);
    w.confirm_group
        .set_visible(snap.step == ExportStep::Confirm);
    w.progress_group
        .set_visible(snap.step == ExportStep::Progress);
    w.done_group.set_visible(snap.step == ExportStep::Done);

    // Next off Scope and the Start, from the machine's own answers (zero
    // mailboxes, a malformed or inverted range — `mail-export.md` § Wizard
    // steps); blocked → insensitive with the reason on the tooltip.
    crate::possible::paint(&w.scope_next, None, snap.next_possibility());
    crate::possible::paint(&w.start_button, None, snap.start_possibility());

    // Format picker (echo-guarded).
    ctx.syncing.set(true);
    if w.format_picker.selected() != index_of(snap.format) {
        w.format_picker.set_selected(index_of(snap.format));
    }
    if w.strip_headers_toggle.is_active() != snap.strip_headers {
        w.strip_headers_toggle.set_active(snap.strip_headers);
    }
    ctx.syncing.set(false);
    // The EXPLICIT `state` marker, as on the mailbox rows below: linux's agent
    // otherwise answers a Switch's `true`/`false`, not the `on`/`off` the
    // cross-app `MailExportActions.strip_headers_on` reads.
    let (on, off) = if snap.strip_headers {
        ("test-attr-state-on", "test-attr-state-off")
    } else {
        ("test-attr-state-off", "test-attr-state-on")
    };
    w.strip_headers_toggle.remove_css_class(off);
    w.strip_headers_toggle.add_css_class(on);

    // Mailbox multi-select: rebuild the CheckButtons from the snapshot.
    {
        let mut rows = w.mailbox_rows.borrow_mut();
        for cb in rows.drain(..) {
            w.mailboxes_group.remove(&cb);
        }
        for mb in &snap.mailboxes {
            let cb = gtk::CheckButton::with_label(&mb.name);
            cb.set_active(mb.selected);
            // The indexed ui.yaml row id (approved 2026-08-29) plus an EXPLICIT
            // `state` marker: linux's agent falls back to a CheckButton's live
            // checked state and answers `true`/`false`, not the `on`/`off` the
            // cross-app `MailExportActions.mailbox_selected` asserts.
            set_test_id(&cb, ids::MAIL_EXPORT_SCOPE_MAILBOX_ITEM);
            cb.add_css_class(if mb.selected {
                "test-attr-state-on"
            } else {
                "test-attr-state-off"
            });
            {
                let ctx = Rc::clone(ctx);
                let name = mb.name.clone();
                cb.connect_toggled(move |_| {
                    dispatch_action(
                        &ctx,
                        MailExportAction::ToggleMailbox {
                            mailbox: name.clone(),
                        },
                    );
                });
            }
            w.mailboxes_group.add(&cb);
            rows.push(cb);
        }
        w.mailboxes_placeholder
            .set_visible(snap.mailboxes.is_empty());
    }

    // Confirm summary.
    w.confirm_summary.set_text(&confirm_text(snap));
    w.confirm_row
        .set_subtitle(if confirm_estimate_unavailable(snap) {
            S::CONFIRM_ESTIMATE_UNAVAILABLE
        } else {
            ""
        });

    // Progress fields.
    w.progress_summary.set_text(&progress_text(snap));
    let frac =
        fauna_core::format::quota_fraction(snap.exported_count as i64, snap.total_count as i64);
    w.progress_bar.set_fraction(frac);
    apply_progress_controls(
        &w.progress_controls_row,
        [&w.pause_button, &w.resume_button, &w.cancel_button],
        &w.dismiss_row,
        snap,
    );
    w.error_log.set_text(&snap.error_log.join("\n"));
    {
        let mut rows = w.mailbox_progress_rows.borrow_mut();
        for row in rows.drain(..) {
            w.mailbox_progress_group.remove(&row);
        }
        for mp in &snap.mailbox_progress {
            let row = adw::ActionRow::builder().title(&mp.name).build();
            row.add_prefix(&super::marker("mail-export-mailbox-progress-list-item"));
            let name_marker = gtk::Label::new(Some(&mp.name));
            name_marker.set_height_request(1);
            name_marker.set_overflow(gtk::Overflow::Hidden);
            set_test_id(
                &name_marker,
                ids::MAIL_EXPORT_MAILBOX_PROGRESS_LIST_ITEM_NAME,
            );
            row.add_suffix(&name_marker);
            let prog_marker = gtk::Label::new(Some(&format!("{}/{}", mp.exported, mp.total)));
            prog_marker.set_height_request(1);
            prog_marker.set_overflow(gtk::Overflow::Hidden);
            set_test_id(
                &prog_marker,
                ids::MAIL_EXPORT_MAILBOX_PROGRESS_LIST_ITEM_PROGRESS,
            );
            row.add_suffix(&prog_marker);
            w.mailbox_progress_group.add(&row);
            rows.push(row);
        }
    }

    // Done fields.
    w.done_summary.set_text(&done_text(snap));
    w.download_url.set_text(&snap.download_url);
    paint_download(&w.download_button);
}

/// The confirm step's summary (`mail-export.md` § Wizard steps step 3): the
/// counts line, with the shared estimate's bytes and time folded in when the
/// nest reports sizes (tui's `confirm_step_elements` shape).
fn confirm_text(snap: &MailExportSnapshot) -> String {
    let selected = snap.mailboxes.iter().filter(|m| m.selected).count();
    let estimate = fauna_client_mail_settings::export_confirm_estimate(snap.mailboxes.clone());
    let counts = S::confirm_summary_count_fmt(
        &format_label(snap.format),
        &selected.to_string(),
        &estimate.messages.to_string(),
    );
    if estimate.sealed_bytes == 0 {
        counts
    } else {
        S::confirm_summary_estimated_fmt(
            &counts,
            &fauna_core::format::byte_size(estimate.sealed_bytes)
                .resolve(crate::i18n::strings::lookup),
            &duration_text(estimate.secs),
        )
    }
}

/// Selected messages with no reported bytes: a nest that sends no sizes gets
/// the "not estimated" note, never an invented figure.
fn confirm_estimate_unavailable(snap: &MailExportSnapshot) -> bool {
    let estimate = fauna_client_mail_settings::export_confirm_estimate(snap.mailboxes.clone());
    estimate.messages > 0 && estimate.sealed_bytes == 0
}

/// The progress summary with the run's elapsed time and, while it is
/// running, the time left (`mail-export.md` § Wizard steps step 4; the shared
/// `transfer_timing` decides both).
fn progress_text(snap: &MailExportSnapshot) -> String {
    let summary = S::progress_summary_fmt(
        &snap.exported_count.to_string(),
        &snap.total_count.to_string(),
        &snap.skipped_count.to_string(),
        &snap.errored_count.to_string(),
    );
    let t = snap.timing(fauna_core::data::Timestamp::now_secs());
    match (t.elapsed_secs, t.remaining_secs) {
        (Some(elapsed), Some(remaining)) => {
            S::progress_remaining_fmt(&summary, &duration_text(elapsed), &duration_text(remaining))
        }
        (Some(elapsed), None) => S::progress_elapsed_fmt(&summary, &duration_text(elapsed)),
        _ => summary,
    }
}

/// A duration in the shared coarse format (`value-formatting.md` § Duration).
fn duration_text(secs: u64) -> String {
    fauna_core::format::duration_secs(secs).resolve(crate::i18n::strings::lookup)
}

/// § Wizard steps step 5: "X messages exported, Y bytes, time elapsed". A
/// snapshot with no clock yet (not read from the nest) keeps the untimed form.
fn done_text(snap: &MailExportSnapshot) -> String {
    let format = format_label(snap.format);
    let exported = snap.exported_count.to_string();
    let elapsed = snap
        .timing(fauna_core::data::Timestamp::now_secs())
        .elapsed_secs
        .map(duration_text);
    match (snap.blob_bytes, snap.saved_archive_path.as_str(), elapsed) {
        // Once the archive is on disk the summary says WHERE — the visible
        // answer to the Download press (tui's `done_step_elements` shape).
        (Some(b), path, Some(elapsed)) if !path.is_empty() => {
            S::saved_summary_timed_fmt(&exported, &format, &b.to_string(), &elapsed, path)
        }
        (Some(b), _, Some(elapsed)) => {
            S::done_summary_timed_fmt(&exported, &format, &b.to_string(), &elapsed)
        }
        (Some(b), path, None) if !path.is_empty() => {
            S::saved_summary_fmt(&format, &b.to_string(), path)
        }
        (Some(b), _, None) => S::done_summary_fmt(&format, &b.to_string()),
        (None, _, _) => format,
    }
}

/// Resolve the shared `export_format_label` map through the local i18n runtime.
fn format_label(format: ExportFormat) -> String {
    fauna_client_mail_settings::export_format_label(format).resolve(crate::i18n::strings::lookup)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Download paints from the offline carve-out answer and its press asks
    /// it again: offline → inert with the reason, and a press refuses with that
    /// reason on `error-message`; online → live and the press goes through.
    /// Red-verify by making `paint_download` a no-op.
    #[test]
    fn the_download_is_blocked_while_offline_with_its_reason() {
        crate::testid::run_on_gtk_thread(|| {
            crate::offline_gate::reset_for_test("disconnected");
            let button = gtk::Button::new();
            paint_download(&button);
            let reason = crate::offline_gate::carve_out_possibility()
                .reason()
                .expect("offline, the carve-out is blocked")
                .resolve(crate::i18n::strings::lookup);
            assert!(button.is_visible() && !button.is_sensitive());
            assert_eq!(button.tooltip_text().as_deref(), Some(reason.as_str()));
            let error_label = gtk::Label::new(None);
            assert!(!download_allowed(&error_label));
            assert!(error_label.is_visible());
            assert_eq!(error_label.text().as_str(), reason);

            crate::offline_gate::reset_for_test("connected");
            paint_download(&button);
            assert!(button.is_sensitive());
            assert!(download_allowed(&gtk::Label::new(None)));
            crate::offline_gate::reset_for_test("disconnected");
        });
    }

    /// With no machine, a wizard press refuses with the unbuilt reason on
    /// `error-message` instead of doing nothing (rule 7). Red-verify by
    /// dropping `wire_unbuilt` from `wire_machine`'s no-client path.
    #[test]
    fn a_press_with_no_machine_says_so() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let page = build_mail_export_page();
            let next = crate::testid::find_by_test_id(&page, fauna_ui_ids::WIZARD_NEXT_BUTTON)
                .and_then(|w| w.downcast::<gtk::Button>().ok())
                .expect("the Format step's Next");
            next.emit_clicked();
            let error = crate::testid::find_by_test_id(&page, fauna_ui_ids::ERROR_MESSAGE)
                .and_then(|w| w.downcast::<gtk::Label>().ok())
                .expect("error-message");
            assert!(error.is_visible());
            assert_eq!(
                error.text().as_str(),
                crate::i18n::strings::mail_settings::USABLE_UNBUILT
            );
        });
    }

    #[test]
    fn the_progress_tick_arm_site_captures_the_generation_and_passes_the_real_check() {
        super::super::mail_import::tests::assert_progress_tick_arm_site(
            include_str!("mail_export.rs"),
            "export",
        );
    }

    /// Behavioural pin of the tick's canonical-drop retirement through the
    /// lifted per-fire body, on a LOCAL generation counter: a live generation
    /// keeps ticking and paints; after the drop a tick still on Progress (the
    /// Paused/Errored case) breaks, clears `ticking` and paints nothing.
    #[test]
    fn the_progress_tick_fire_retires_on_the_canonical_drop() {
        use crate::actor_scope::{bump_actor_generation_in, poll_still_current_in};
        use std::sync::atomic::AtomicU64;
        let counter = AtomicU64::new(0);
        let armed = 0;
        let ticking = Cell::new(true);
        let (flow, painted) = progress_tick_fire(
            |g| poll_still_current_in(&counter, g),
            armed,
            &ticking,
            ExportStep::Progress,
        );
        assert_eq!(flow, glib::ControlFlow::Continue, "live generation");
        assert!(
            painted && ticking.get(),
            "live generation paints, keeps ticking"
        );

        bump_actor_generation_in(&counter);
        let (flow, painted) = progress_tick_fire(
            |g| poll_still_current_in(&counter, g),
            armed,
            &ticking,
            ExportStep::Progress,
        );
        assert_eq!(flow, glib::ControlFlow::Break, "dropped generation");
        assert!(!painted, "a retired tick paints nothing");
        assert!(!ticking.get(), "a retired tick clears ticking");
    }

    use crate::testid::widget_names;
    use fauna_client_mail_settings::MailboxOption;

    /// A Paused (or Errored) session stays on Progress, so before
    /// the generation gate the tick outlived an account switch. The tick ends
    /// on the drop even while the step is still Progress, and still ends on
    /// leaving Progress for the live account.
    #[test]
    fn the_progress_tick_ends_on_an_account_switch_while_paused() {
        use fauna_client_mail_settings::ExportSessionState;
        let mut paused = a_snapshot();
        paused.session_state = Some(ExportSessionState::Paused);
        paused.step = ExportStep::Progress;
        assert!(progress_tick_continues(true, paused.step), "live account");
        assert!(!progress_tick_continues(false, paused.step), "switched");
        assert!(!progress_tick_continues(true, ExportStep::Done), "done");
    }

    fn a_snapshot() -> MailExportSnapshot {
        fauna_client_mail_settings::testing::a_mail_export_snapshot(ExportStep::Confirm)
    }

    /// § Wizard steps step 3's two estimates: the selected mailboxes' bytes and
    /// time ride the summary through the shared computation; a nest reporting
    /// no sizes gets the bare counts and the "not estimated" note. Mirrors tui's
    /// `the_confirm_step_estimates_the_selected_bytes_and_time`.
    #[test]
    fn the_confirm_step_estimates_the_selected_bytes_and_time() {
        let option = |name: &str, selected, sealed_bytes| MailboxOption {
            name: name.into(),
            selected,
            message_count: 10,
            sealed_bytes,
        };
        let mut snap = a_snapshot();
        snap.mailboxes = vec![
            option("INBOX", true, 150 << 20),
            option("Trash", false, 900 << 20),
        ];
        let counts = S::confirm_summary_count_fmt(&format_label(snap.format), "1", "10");
        // 150 MiB at the shared 1 MiB/s is 150 s.
        assert_eq!(
            confirm_text(&snap),
            S::confirm_summary_estimated_fmt(
                &counts,
                &fauna_core::format::byte_size(150 << 20).resolve(crate::i18n::strings::lookup),
                &duration_text(150),
            )
        );
        assert!(confirm_text(&snap).ends_with(" · about 150 MB · about 2m to export"));
        assert!(!confirm_estimate_unavailable(&snap));

        for m in &mut snap.mailboxes {
            m.sealed_bytes = 0;
        }
        assert_eq!(confirm_text(&snap), counts);
        assert!(confirm_estimate_unavailable(&snap));
    }

    /// The three wizard summary lines render through the GENERATED i18n
    /// templates, not hard-coded English — linux was the original source of the
    /// duplication found (apple/windows/tui had each copied linux's
    /// inline `format!`s verbatim). Mirrors tui's own pin
    /// (`all_three_summary_lines_render_through_the_i18n_templates`): the
    /// **rendered text** stays the pre-existing byte-identical form (so this
    /// swap is provably zero-behavior-change), and it's compared against
    /// `S::*_summary_fmt` called directly, not re-derived here, so reverting to
    /// a local `format!` goes red.
    #[test]
    fn summary_lines_render_through_the_i18n_templates() {
        for key in [
            "mail_export.confirm_summary_count_fmt",
            "mail_export.confirm_estimate_unavailable",
            "mail_export.progress_summary_fmt",
            "mail_export.progress_elapsed_fmt",
            "mail_export.progress_remaining_fmt",
            "mail_export.done_summary_fmt",
            "mail_export.done_summary_timed_fmt",
            "mail_export.saved_summary_fmt",
            "mail_export.saved_summary_timed_fmt",
        ] {
            assert!(
                crate::i18n::strings::lookup(key).is_some(),
                "{key} must resolve — a summary line rendered off a missing key is \
                 hard-coded English wearing an i18n costume"
            );
        }

        let mut snap = a_snapshot();
        snap.mailboxes = vec![MailboxOption {
            name: "INBOX".into(),
            selected: true,
            message_count: 42,
            sealed_bytes: 0,
        }];
        assert_eq!(
            confirm_text(&snap),
            "mbox (one file per mailbox — broadest support) · 1 mailbox(es) · 42 messages"
        );
        assert_eq!(
            confirm_text(&snap),
            S::confirm_summary_count_fmt(&format_label(snap.format), "1", "42")
        );

        let mut snap = a_snapshot();
        snap.exported_count = 3;
        snap.total_count = 10;
        snap.skipped_count = 1;
        snap.errored_count = 2;
        assert_eq!(progress_text(&snap), "3 of 10 · 1 skipped · 2 errored");
        assert_eq!(
            progress_text(&snap),
            S::progress_summary_fmt("3", "10", "1", "2")
        );

        let mut snap = a_snapshot();
        snap.blob_bytes = Some(2048);
        assert_eq!(
            done_text(&snap),
            "mbox (one file per mailbox — broadest support) · 2048 bytes"
        );
        assert_eq!(
            done_text(&snap),
            S::done_summary_fmt(&format_label(snap.format), "2048")
        );

        let mut snap = a_snapshot();
        snap.blob_bytes = None;
        assert_eq!(
            done_text(&snap),
            "mbox (one file per mailbox — broadest support)"
        );

        // After Download the summary names where the archive landed — the
        // visible answer to the press.
        let mut snap = a_snapshot();
        snap.blob_bytes = Some(2048);
        snap.saved_archive_path = "/home/u/Downloads/fauna-export-u-mbox-2026-09-25.zip.zst".into();
        assert_eq!(
            done_text(&snap),
            S::saved_summary_fmt(
                &format_label(snap.format),
                "2048",
                "/home/u/Downloads/fauna-export-u-mbox-2026-09-25.zip.zst"
            )
        );
        assert!(
            done_text(&snap).contains("/home/u/Downloads/"),
            "{}",
            done_text(&snap)
        );
    }

    /// A finished session reports how long it took (frozen at its last
    /// transition) on the Done card; a running one adds elapsed time and the
    /// time left to the progress summary — both from the shared
    /// `transfer_timing`, rendered through the new templates.
    #[test]
    fn timed_summaries_render_through_the_shared_timing() {
        let mut snap = a_snapshot();
        snap.started_at = 1_000;
        snap.last_progress_at = 1_090; // session_state None → not running → 90 s
        snap.exported_count = 7;
        snap.blob_bytes = Some(2048);
        let took = duration_text(90);
        assert_eq!(
            done_text(&snap),
            S::done_summary_timed_fmt("7", &format_label(snap.format), "2048", &took)
        );
        assert!(done_text(&snap).contains("took"), "{}", done_text(&snap));
        snap.saved_archive_path = "/home/u/x.zst".into();
        assert_eq!(
            done_text(&snap),
            S::saved_summary_timed_fmt(
                "7",
                &format_label(snap.format),
                "2048",
                &took,
                "/home/u/x.zst"
            )
        );

        snap.total_count = 10;
        snap.exported_count = 4;
        let base = S::progress_summary_fmt("4", "10", "0", "0");
        assert_eq!(
            progress_text(&snap),
            S::progress_elapsed_fmt(&base, &took),
            "a session that is not running has no time left"
        );
    }

    /// A failed export offers Dismiss and none of the three controls; a live one
    /// the reverse. Mirrors tui's
    /// `a_failed_export_offers_dismiss_and_none_of_the_three_controls`.
    #[test]
    fn a_failed_export_offers_dismiss_and_none_of_the_three_controls() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let controls = adw::ActionRow::new();
            let dismiss = adw::ActionRow::new();
            let pause = gtk::Button::new();
            let resume = gtk::Button::new();
            let cancel = gtk::Button::new();
            let mut snap = a_snapshot();
            snap.step = ExportStep::Progress;

            snap.session_state = Some(ExportSessionState::Errored);
            apply_progress_controls(&controls, [&pause, &resume, &cancel], &dismiss, &snap);
            assert!(!controls.is_visible() && dismiss.is_visible());
            assert!(
                !pause.is_visible() && !resume.is_visible() && !cancel.is_visible(),
                "absent: none of the three is shown"
            );

            snap.session_state = Some(ExportSessionState::Running);
            apply_progress_controls(&controls, [&pause, &resume, &cancel], &dismiss, &snap);
            assert!(controls.is_visible() && !dismiss.is_visible());
            assert!(
                pause.is_visible() && pause.is_sensitive() && cancel.is_sensitive(),
                "possible: the controls are live"
            );
        });
    }

    /// The Export page exposes every static ui.yaml ID for the `mail-export`
    /// wizard. The indexed `mail-export-mailbox-progress-list-item*` rows are
    /// added from the snapshot at render time, so they're not asserted here.
    #[test]
    fn export_page_exposes_static_ui_yaml_ids() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let page = build_mail_export_page();
            let names = widget_names(&page);
            for id in [
                "page-heading",
                "error-message",
                "mail-export-format-picker",
                "mail-export-scope-mailboxes",
                "mail-export-scope-date-from",
                "mail-export-scope-date-to",
                "mail-export-scope-strip-headers-toggle",
                "mail-export-confirm-summary",
                "mail-export-start-button",
                "mail-export-progress-summary",
                "mail-export-progress-bar",
                "mail-export-pause-button",
                "mail-export-resume-button",
                "mail-export-cancel-button",
                "mail-export-error-log",
                "mail-export-done-summary",
                "mail-export-download-button",
                "mail-export-download-url",
                "mail-export-discard-button",
                "wizard-next-button",
                "wizard-back-button",
                "mail-export-mailbox-progress-list",
            ] {
                assert!(
                    names.iter().any(|n| n == id),
                    "missing widget id {id:?}; have {names:?}",
                );
            }
        });
    }
}
