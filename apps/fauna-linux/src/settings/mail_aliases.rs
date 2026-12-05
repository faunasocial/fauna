//! The user-facing "Aliases" preferences page (linux; the mail-UX seed's lead
//! app).
//!
//! Where a person manages **their own** per-account mail addresses: the
//! canonical `<handle>@<domain>` exact alias minted at mail-enable, extra exact
//! aliases, a wildcard prefix, and one-click disposable mints — each with an
//! optional label, a per-alias spam-threshold / rate-limit override, and
//! disable / revoke / delete controls. Target behavior: `docs/goal/behavior/
//! mail-aliases.md` § Aliases UX. UX/IDs: `tests/e2e-unified/ui.yaml`
//! (`mail-aliases` page + `mail-aliases-list` component).
//!
//! Per `mail-aliases.md` § Where logic lives this layer holds **no** business
//! logic — it is a dumb renderer of [`MailAliasesSnapshot`] + dispatcher of
//! [`MailAliasesAction`]; the projection, validators, default-domain derivation,
//! and action sequencing all live in the shared
//! `fauna_client_mail_settings::aliases` machine (priority #2/#4), the prior art
//! the other five apps lift. Direct sibling: `settings/mail.rs`.
//!
//! # AT-SPI discoverability + inline reveals
//!
//! Same idiom as `mail.rs`: read-only fields carry a 1px marker `gtk::Label`
//! tagged with `set_test_id`; directly-actuable controls (`gtk::Entry`,
//! `gtk::Button`, `gtk::CheckButton`) carry the ID on the widget itself. The
//! add/edit sheet, the bulk paste-import sheet, and the per-row Delete confirm
//! are **inline reveals** (not modals) — the linux state protocol can't open the
//! separate `adw::PreferencesWindow`, so the whole page is embedded in the
//! status view (`views/status.rs`) and an inline form stays inside that
//! reachable tree.
//!
//! # Bulk paste-import
//!
//! `mail-aliases-import-button` reveals `mail-aliases-import-sheet`: a
//! multi-line `gtk::TextView` (one address per line) →
//! [`MailAliasesAction::Import`] → the per-line outcome summary in
//! `mail-aliases-import-result` (`mail-aliases.md` § Bulk import). Structurally
//! this mirrors `settings/mail_list_members.rs`'s import sheet — the same
//! TextView-in-a-ScrolledWindow + submit/cancel shape, which `ui.yaml`'s
//! `mail-aliases-import-sheet` component explicitly points at ("Mirrors
//! mail-list-members-import").
//!
//! # Re-enable is wired; one honest gap remains
//!
//! - **Disable / re-enable**: the per-row "Active" toggle is **two-way** —
//!   turning it off revokes (`disabled=true`), turning it back on re-enables
//!   (`fauna.bridges.enable_account_alias`, `disabled=false`). Disable is no
//!   longer a one-way trap (`mail-aliases.md:156`). The nest rejects disabling
//!   or deleting the **canonical** `<handle>@<domain>` alias
//!   (`canonical_alias_protected`), surfaced as an error.
//! - **Show-audit** (gap): `mail-aliases-list-item-show-audit` is rendered
//!   inert — the per-alias hit list (`list_account_alias_hits`) is a follow-on
//!   slice; the machine doesn't expose it yet.
//! - **Canonical read-only row** (follow-on): the canonical row should render
//!   read-only (no toggle/delete, marked "primary") once the `is_canonical`
//!   wire flag lands; today the nest guard prevents the damage and surfaces the
//!   error.

use fauna_ui_ids as ids;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use fauna_client_mail_settings::{
    AliasKind, AliasView, ImportAliasStatusView, MailAliasesAction, MailAliasesMachine,
    MailAliasesSnapshot,
};
use fauna_core::possibility::Possibility;

use crate::async_helper::spawn_with_snapshot;
use crate::i18n::strings::mail_aliases as S;
use crate::testid::set_test_id;

/// Which dispatch the add/edit sheet's submit maps to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FormMode {
    /// New alias → `Create` (kind from the picker).
    Add,
    /// Edit an existing alias → `Update` (kind immutable, picker read-only).
    Edit,
}

/// The add sheet's kind picker states. One click steps Exact → Wildcard →
/// Disposable → Exact; the `kind` attr carries the selection (ui.yaml: "Selection
/// exposed via attribute"), the same shape tui and android use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SheetKind {
    Exact,
    Wildcard,
    Disposable,
}

impl SheetKind {
    fn from_alias(kind: AliasKind) -> Self {
        match kind {
            AliasKind::Wildcard => Self::Wildcard,
            AliasKind::Disposable => Self::Disposable,
            _ => Self::Exact,
        }
    }

    /// The alias kind this sheet kind submits — what the shared
    /// `submit_possibility` reads.
    fn alias_kind(self) -> AliasKind {
        match self {
            Self::Exact => AliasKind::Exact,
            Self::Wildcard => AliasKind::Wildcard,
            Self::Disposable => AliasKind::Disposable,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Exact => Self::Wildcard,
            Self::Wildcard => Self::Disposable,
            Self::Disposable => Self::Exact,
        }
    }

    fn attr(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Wildcard => "wildcard",
            Self::Disposable => "disposable",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Exact => S::KIND_EXACT,
            Self::Wildcard => S::KIND_WILDCARD,
            Self::Disposable => S::KIND_DISPOSABLE,
        }
    }
}

/// Handles to the widgets the snapshot renders into. GTK objects are
/// reference-counted, so cloning this is cheap and shares the same widgets.
#[derive(Clone)]
struct AliasesWidgets {
    error_label: gtk::Label,

    // Manage group (add + import + generate buttons).
    add_button: gtk::Button,
    import_button: gtk::Button,
    generate_button: gtk::Button,
    minted_toast: gtk::Label,

    // Aliases list group + dynamic rows.
    list_group: adw::PreferencesGroup,
    list_placeholder: adw::ActionRow,
    rows: Rc<RefCell<Vec<adw::ActionRow>>>,

    // Add/edit inline sheet.
    sheet_group: adw::PreferencesGroup,
    kind_picker: gtk::Button,
    ttl_input: gtk::Entry,
    uses_input: gtk::Entry,
    pattern_input: gtk::Entry,
    label_input: gtk::Entry,
    spam_threshold_input: gtk::Entry,
    rate_per_hour_input: gtk::Entry,
    submit_button: gtk::Button,
    cancel_button: gtk::Button,

    // Bulk paste-import inline sheet (mail-aliases-import-sheet).
    import_sheet: adw::PreferencesGroup,
    import_input: gtk::TextView,
    import_submit: gtk::Button,
    import_cancel: gtk::Button,
    import_result: gtk::Label,
}

/// Everything the page's handlers + render need. `Rc`-shared into every closure.
struct AliasesCtx {
    machine: Arc<MailAliasesMachine>,
    rt: tokio::runtime::Handle,
    form_mode: Cell<FormMode>,
    /// The add sheet's kind picker selection (Add mode only; Edit shows the row's).
    sheet_kind: Cell<SheetKind>,
    /// `Some(hex)` while the sheet is editing that row (Edit mode).
    editing_id: RefCell<Option<String>>,
    w: AliasesWidgets,
}

/// Build the "Aliases" preferences page, plus the on-visible refresh closure
/// the settings shell calls on the navigation edge (mirrors
/// `build_mail_lists_page`).
pub fn build_mail_aliases_page() -> (adw::PreferencesPage, Rc<dyn Fn()>) {
    let (page, widgets) = build_page_parts();
    let refresh = wire_machine(widgets);
    (page, refresh)
}

/// The page and its widget handles, unwired (the tests paint them directly).
fn build_page_parts() -> (adw::PreferencesPage, AliasesWidgets) {
    let page = adw::PreferencesPage::builder()
        .title(S::TITLE)
        .icon_name("mail-message-new-symbolic")
        .build();

    // --- Top group: heading + page-level error + add/generate buttons ---
    let top_group = adw::PreferencesGroup::builder()
        .title(S::TITLE)
        .description(S::DESCRIPTION)
        .build();
    top_group.set_header_suffix(Some(&super::marker("page-heading")));

    // error-message — page-level error label (Rule 2), hidden until set.
    let error_label = gtk::Label::builder().visible(false).build();
    set_test_id(&error_label, ids::ERROR_MESSAGE);
    let error_row = adw::ActionRow::builder().activatable(false).build();
    error_row.add_suffix(&error_label);
    top_group.add(&error_row);

    // mail-aliases-add-button — opens the add sheet.
    let add_button = gtk::Button::builder()
        .label(S::ADD_BUTTON)
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    set_test_id(&add_button, ids::MAIL_ALIASES_ADD_BUTTON);
    let add_row = adw::ActionRow::builder().activatable(false).build();
    add_row.add_suffix(&add_button);
    top_group.add(&add_row);

    // mail-aliases-import-button — opens the bulk paste-import sheet
    // (`mail-aliases.md` § Bulk import: the recipient-whitelist import path —
    // paste ~100 approved addresses in one shot instead of one dialog each).
    let import_button = gtk::Button::builder()
        .label(S::IMPORT_BUTTON)
        .valign(gtk::Align::Center)
        .build();
    set_test_id(&import_button, ids::MAIL_ALIASES_IMPORT_BUTTON);
    let import_row = adw::ActionRow::builder().activatable(false).build();
    import_row.add_suffix(&import_button);
    top_group.add(&import_row);

    // mail-aliases-generate-disposable-button — one-click disposable mint.
    let generate_button = gtk::Button::builder()
        .label(S::GENERATE_BUTTON)
        .valign(gtk::Align::Center)
        .build();
    set_test_id(
        &generate_button,
        ids::MAIL_ALIASES_GENERATE_DISPOSABLE_BUTTON,
    );
    crate::offline_gate::declare_wire_kind(
        &generate_button,
        "fauna.bridges.generate_disposable_alias",
    );
    let generate_row = adw::ActionRow::builder().activatable(false).build();
    generate_row.add_suffix(&generate_button);
    // A transient "copied <address>" confirmation after a successful mint.
    let minted_toast = gtk::Label::builder()
        .label("")
        .visible(false)
        .css_classes(["dim-label"])
        .build();
    generate_row.add_suffix(&minted_toast);
    top_group.add(&generate_row);
    page.add(&top_group);

    // --- Aliases list group ---
    // mail-aliases-list — the group container. Per-alias rows
    // (mail-aliases-list-item*) are rebuilt from MailAliasesSnapshot.aliases on
    // every render().
    let list_group = adw::PreferencesGroup::builder().title(S::TITLE).build();
    list_group.set_header_suffix(Some(&super::marker("mail-aliases-list")));
    // Un-hydrated first paint must not claim "No aliases yet" — the page does
    // not know that yet, and the claim is worse than silence while every
    // create affordance sits dead above it with no reason (`ui/README.md`
    // rule 5). `render()` below overwrites the title once a real snapshot
    // lands.
    let list_placeholder = adw::ActionRow::builder().title(S::LOADING).build();
    list_group.add(&list_placeholder);
    page.add(&list_group);

    // --- Add/edit inline sheet (hidden) ---
    let sheet_group = adw::PreferencesGroup::builder()
        .title(S::FORM_TITLE)
        .build();
    sheet_group.set_visible(false);
    let sheet_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    sheet_box.set_margin_top(8);
    sheet_box.set_margin_bottom(8);

    // mail-aliases-add-sheet-kind-picker — value-via-state kind selector. One
    // button with one stable id; a click steps Exact → Wildcard → Disposable and
    // the `kind` attr carries the selection (the shape tui and android share).
    // Read-only on Edit (a wildcard cannot become a disposable mid-life).
    let kind_picker = gtk::Button::builder().halign(gtk::Align::Start).build();
    set_test_id(&kind_picker, ids::MAIL_ALIASES_ADD_SHEET_KIND_PICKER);
    paint_kind_picker(&kind_picker, SheetKind::Exact);
    sheet_box.append(&kind_picker);

    // mail-aliases-add-sheet-pattern-input.
    let pattern_input = gtk::Entry::builder()
        .placeholder_text(S::PATTERN_PLACEHOLDER)
        .build();
    set_test_id(&pattern_input, ids::MAIL_ALIASES_ADD_SHEET_PATTERN_INPUT);
    sheet_box.append(&pattern_input);

    // mail-aliases-add-sheet-label-input (optional).
    let label_input = gtk::Entry::builder()
        .placeholder_text(S::LABEL_PLACEHOLDER)
        .build();
    set_test_id(&label_input, ids::MAIL_ALIASES_ADD_SHEET_LABEL_INPUT);
    sheet_box.append(&label_input);

    // mail-aliases-add-sheet-spam-threshold-input (optional, 0–15).
    let spam_threshold_input = gtk::Entry::builder()
        .placeholder_text(S::SPAM_THRESHOLD_PLACEHOLDER)
        .build();
    set_test_id(
        &spam_threshold_input,
        ids::MAIL_ALIASES_ADD_SHEET_SPAM_THRESHOLD_INPUT,
    );
    sheet_box.append(&spam_threshold_input);

    // mail-aliases-add-sheet-rate-per-hour-input (optional).
    let rate_per_hour_input = gtk::Entry::builder()
        .placeholder_text(S::RATE_PER_HOUR_PLACEHOLDER)
        .build();
    set_test_id(
        &rate_per_hour_input,
        ids::MAIL_ALIASES_ADD_SHEET_RATE_PER_HOUR_INPUT,
    );
    sheet_box.append(&rate_per_hour_input);

    // mail-aliases-add-sheet-ttl-input / -uses-input — disposable-only: how many
    // days a throwaway address lasts and how many messages it takes. Hidden until
    // the kind picker reads Disposable (`apply_sheet_kind`); empty = the per-user
    // default.
    let ttl_input = gtk::Entry::builder()
        .placeholder_text(S::TTL_PLACEHOLDER)
        .visible(false)
        .build();
    set_test_id(&ttl_input, ids::MAIL_ALIASES_ADD_SHEET_TTL_INPUT);
    sheet_box.append(&ttl_input);
    let uses_input = gtk::Entry::builder()
        .placeholder_text(S::USES_PLACEHOLDER)
        .visible(false)
        .build();
    set_test_id(&uses_input, ids::MAIL_ALIASES_ADD_SHEET_USES_INPUT);
    sheet_box.append(&uses_input);

    // mail-aliases-add-sheet-submit-button / -cancel-button.
    let submit_button = gtk::Button::builder()
        .label(S::SUBMIT)
        .css_classes(["suggested-action"])
        .build();
    set_test_id(&submit_button, ids::MAIL_ALIASES_ADD_SHEET_SUBMIT_BUTTON);
    // `submit_sheet` dispatches `Create` in Add mode and `Update` in Edit mode
    // — a coin flip between two distinct kinds tui closed by carrying the mode
    // on its `MailAliasesSubmit` action.
    // This button is a persistent GTK widget, not rebuilt when `ctx.form_mode`
    // flips, so the shape here is `declare_wire_kind`'s re-declare: seeded
    // `Create` here (matching `FormMode::Add`, `wire_machine`'s seeded state),
    // then re-declared in `open_add_sheet`/`open_edit_sheet` — the two places
    // that ever change the mode — so the declaration never drifts from it.
    crate::offline_gate::declare_wire_kind(&submit_button, "fauna.bridges.create_account_alias");
    sheet_box.append(&submit_button);
    let cancel_button = gtk::Button::builder().label(S::CANCEL).build();
    set_test_id(&cancel_button, ids::MAIL_ALIASES_ADD_SHEET_CANCEL_BUTTON);
    sheet_box.append(&cancel_button);

    sheet_group.add(&sheet_box);
    page.add(&sheet_group);

    // --- Bulk paste-import inline sheet (hidden) ---
    // mail-aliases-import-sheet — the group *is* the sheet; the marker in its
    // header suffix carries the component id (same idiom as the
    // `mail-aliases-list` group marker) and is only mapped while the sheet is
    // revealed, so the e2e `is_visible` contract tracks the reveal.
    let import_sheet = adw::PreferencesGroup::builder()
        .title(S::IMPORT_TITLE)
        .description(S::IMPORT_SUBTITLE)
        .build();
    import_sheet.set_visible(false);
    import_sheet.set_header_suffix(Some(&super::marker("mail-aliases-import-sheet")));
    let import_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    import_box.set_margin_top(8);
    import_box.set_margin_bottom(8);

    // GtkTextView has no native placeholder (it's TextBuffer-backed, not a
    // gtk::Editable), so the "One address per line" hint the other apps pass
    // as the textarea's placeholder renders as a dim label above it.
    let import_hint = gtk::Label::builder()
        .label(S::IMPORT_PLACEHOLDER)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    import_box.append(&import_hint);

    // mail-aliases-import-textarea — multi-line, one address per line. The
    // in-process automation agent drives a gtk::TextView through its TextBuffer
    // (`automation/agent.rs` type_text/clear; `automation/find.rs` text_of) —
    // the same widget `mail_list_members.rs`'s import sheet uses.
    let import_input = gtk::TextView::new();
    import_input.set_height_request(120);
    import_input.set_monospace(true);
    import_input.set_wrap_mode(gtk::WrapMode::WordChar);
    set_test_id(&import_input, ids::MAIL_ALIASES_IMPORT_TEXTAREA);
    let import_scroll = gtk::ScrolledWindow::builder().child(&import_input).build();
    import_box.append(&import_scroll);

    // mail-aliases-import-submit-button / -cancel-button.
    let import_submit = gtk::Button::builder()
        .label(S::IMPORT_SUBMIT)
        .css_classes(["suggested-action"])
        .build();
    set_test_id(&import_submit, ids::MAIL_ALIASES_IMPORT_SUBMIT_BUTTON);
    crate::offline_gate::declare_wire_kind(&import_submit, "fauna.bridges.import_account_aliases");
    import_box.append(&import_submit);
    let import_cancel = gtk::Button::builder().label(S::IMPORT_CANCEL).build();
    set_test_id(&import_cancel, ids::MAIL_ALIASES_IMPORT_CANCEL_BUTTON);
    import_box.append(&import_cancel);

    // mail-aliases-import-result — the per-line outcome summary
    // ("N created · M already existed · K invalid") rendered from the snapshot's
    // `last_import_result`. A *readable* tagged label, not the 1px
    // `value_marker`: the user has to actually read the outcome (windows renders
    // the same string in a visible TextBlock — priority #1/#3). Wrapped +
    // width-capped so a long summary can't widen the embedded status view.
    let import_result = gtk::Label::builder()
        .label("")
        .visible(false)
        .wrap(true)
        .xalign(0.0)
        .max_width_chars(40)
        .css_classes(["dim-label"])
        .build();
    set_test_id(&import_result, ids::MAIL_ALIASES_IMPORT_RESULT);
    import_box.append(&import_result);

    import_sheet.add(&import_box);
    page.add(&import_sheet);

    let widgets = AliasesWidgets {
        error_label,
        add_button,
        import_button,
        generate_button,
        minted_toast,
        list_group,
        list_placeholder,
        rows: Rc::new(RefCell::new(Vec::new())),
        sheet_group,
        kind_picker,
        ttl_input,
        uses_input,
        pattern_input,
        label_input,
        spam_threshold_input,
        rate_per_hour_input,
        submit_button,
        cancel_button,
        import_sheet,
        import_input,
        import_submit,
        import_cancel,
        import_result,
    };
    // Not known before the first snapshot (rule 5): every create path waits.
    paint_create(&widgets, &Possibility::once_read(false));
    crate::possible::paint(&widgets.submit_button, None, Possibility::once_read(false));

    (page, widgets)
}

/// Connect the page to the shared `MailAliasesMachine`, hydrate on mount, and
/// wire every interaction. Returns the shell's on-visible refresh closure —
/// a no-op (page stays at static placeholders) when no client is available,
/// e.g. the unit test, which has no registered client.
fn wire_machine(widgets: AliasesWidgets) -> Rc<dyn Fn()> {
    let client = match crate::settings::get_client() {
        Some(c) => c,
        // No client (unit test / pre-auth): no machine, so every create path
        // — the page's only machine gestures before a list exists — is
        // blocked with the unbuilt reason (rule 7: never silent). Becoming
        // visible later has nothing to refresh.
        None => {
            let unbuilt = fauna_client_mail_settings::mail_usable_unbuilt();
            paint_create(&widgets, &unbuilt);
            crate::possible::paint(&widgets.submit_button, None, unbuilt);
            return Rc::new(|| {});
        }
    };
    let machine = Arc::new(crate::mail_glue::build_mail_aliases_machine(&client));

    let ctx = Rc::new(AliasesCtx {
        machine,
        rt: client.runtime_handle(),
        form_mode: Cell::new(FormMode::Add),
        sheet_kind: Cell::new(SheetKind::Exact),
        editing_id: RefCell::new(None),
        w: widgets,
    });

    hydrate_and_render(&ctx);

    // Add button → open the sheet in Add mode.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.add_button.clone().connect_clicked(move |_| {
            open_add_sheet(&ctx);
        });
    }

    // Generate-disposable button → mint with the per-user defaults.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.generate_button.clone().connect_clicked(move |_| {
            dispatch_action(
                &ctx,
                MailAliasesAction::GenerateDisposable {
                    ttl_days: None,
                    uses: None,
                    label: String::new(),
                },
            );
        });
    }

    // Kind picker → step Exact → Wildcard → Disposable (inert on Edit).
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.kind_picker.clone().connect_clicked(move |_| {
            if ctx.form_mode.get() != FormMode::Add {
                return;
            }
            let next = ctx.sheet_kind.get().next();
            ctx.sheet_kind.set(next);
            apply_sheet_kind(&ctx.w, next, false);
            paint_submit(&ctx, &ctx.machine.snapshot());
        });
    }

    // The pattern is part of the submit's draft: repaint as it is typed.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.pattern_input.clone().connect_changed(move |_| {
            paint_submit(&ctx, &ctx.machine.snapshot());
        });
    }

    // Submit → Create / Update.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.submit_button.clone().connect_clicked(move |_| {
            submit_sheet(&ctx);
        });
    }

    // Cancel → hide the sheet, re-render.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.cancel_button.clone().connect_clicked(move |_| {
            ctx.w.sheet_group.set_visible(false);
            hydrate_and_render(&ctx);
        });
    }

    // Import button → open the bulk paste-import sheet.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.import_button.clone().connect_clicked(move |_| {
            open_import_sheet(&ctx);
        });
    }

    // Import submit → Import { lines }.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.import_submit.clone().connect_clicked(move |_| {
            submit_import(&ctx);
        });
    }

    // Import cancel → hide the sheet, re-render.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.import_cancel.clone().connect_clicked(move |_| {
            ctx.w.import_sheet.set_visible(false);
            hydrate_and_render(&ctx);
        });
    }

    // The settings shell's on-visible hook (`views/settings_shell.rs`), which
    // eight sibling pages already use and which tui applies to this very page.
    // Without it this page DEADLOCKED: `render` gates add, generate AND import
    // on the create answer (`snap.default_domain`), and `default_domain`'s only writer is
    // the shared machine's `refresh` — reached from the list round trip those
    // very buttons perform. So a client that enabled mail after login (the page
    // having hydrated once here at settings-shell build time) had every control
    // that could fetch the domain disabled, with no way forward from the UI.
    // Measured 2026-08-28 at 60 s, and invisible for months because the e2e
    // action clicked the disabled button directly.
    Rc::new(move || hydrate_and_render(&ctx))
}

/// Paint the picker for `kind`: the label names the current choice and the
/// `kind` attr is what a test reads back.
fn paint_kind_picker(picker: &gtk::Button, kind: SheetKind) {
    picker.set_label(kind.label());
    crate::testid::set_test_attr(picker, "kind", kind.attr());
}

/// Show `kind` in the sheet: the picker, and which inputs belong to it. A
/// disposable's address is minted, never typed, and the mint takes a lifetime,
/// a use count and a label — so the pattern and the two per-alias controls hide
/// and the ttl/uses pair shows (`mail-aliases.md` § Layout). Editing never
/// shows the pair.
fn apply_sheet_kind(w: &AliasesWidgets, kind: SheetKind, editing: bool) {
    paint_kind_picker(&w.kind_picker, kind);
    let minting = !editing && kind == SheetKind::Disposable;
    w.pattern_input.set_visible(!minting);
    w.spam_threshold_input.set_visible(!minting);
    w.rate_per_hour_input.set_visible(!minting);
    w.ttl_input.set_visible(minting);
    w.uses_input.set_visible(minting);
}

/// Paint every create path — add, import, the disposable mint and the import
/// sheet's submit — from the shared `MailAliasesSnapshot::create_possibility`
/// answer (`ui/README.md` § Offer only what is possible, rule 6), through the
/// seam: blocked → inert with the reason on the tooltip (the page's own line
/// also says why); possible → live. The add/edit sheet's own submit paints
/// from its draft answer ([`paint_submit`]).
fn paint_create(w: &AliasesWidgets, create: &Possibility) {
    for button in [
        &w.add_button,
        &w.import_button,
        &w.generate_button,
        &w.import_submit,
    ] {
        crate::possible::paint(button, None, create.clone());
    }
}

/// The add/edit sheet's submit answer: the shared
/// `MailAliasesSnapshot::submit_possibility` over the sheet's kind and the
/// typed pattern (a create waits on the domain; an exact or wildcard pattern
/// must be typed, create or edit; a disposable create needs none).
fn submit_answer(ctx: &AliasesCtx, snap: &MailAliasesSnapshot) -> Possibility {
    snap.submit_possibility(
        ctx.form_mode.get() == FormMode::Edit,
        ctx.sheet_kind.get().alias_kind(),
        &ctx.w.pattern_input.text(),
    )
}

/// Paint the sheet's submit from its answer over the machine's snapshot.
fn paint_submit(ctx: &AliasesCtx, snap: &MailAliasesSnapshot) {
    crate::possible::paint(&ctx.w.submit_button, None, submit_answer(ctx, snap));
}

/// Open the add/edit sheet in `Add` mode, resetting it to an empty exact alias.
fn open_add_sheet(ctx: &Rc<AliasesCtx>) {
    ctx.form_mode.set(FormMode::Add);
    *ctx.editing_id.borrow_mut() = None;
    crate::offline_gate::declare_wire_kind(
        &ctx.w.submit_button,
        "fauna.bridges.create_account_alias",
    );
    let w = &ctx.w;
    // The add/edit and import sheets are mutually exclusive reveals.
    w.import_sheet.set_visible(false);
    ctx.sheet_kind.set(SheetKind::Exact);
    apply_sheet_kind(w, SheetKind::Exact, false);
    w.kind_picker.set_sensitive(true);
    w.ttl_input.set_text("");
    w.uses_input.set_text("");
    w.pattern_input.set_text("");
    w.label_input.set_text("");
    w.spam_threshold_input.set_text("");
    w.rate_per_hour_input.set_text("");
    w.submit_button.set_label(S::SUBMIT);
    let snap = ctx.machine.snapshot();
    paint_create(w, &snap.create_possibility());
    paint_submit(ctx, &snap);
    super::render_error_label(&w.error_label, None);
    w.sheet_group.set_visible(true);
}

/// Open the sheet in `Edit` mode pre-populated from `view`. The kind picker is
/// read-only — kind is immutable (`mail-aliases.md`: can't change a wildcard
/// into a disposable mid-life).
fn open_edit_sheet(ctx: &Rc<AliasesCtx>, view: &AliasView) {
    ctx.form_mode.set(FormMode::Edit);
    *ctx.editing_id.borrow_mut() = Some(view.alias_id_hex.clone());
    crate::offline_gate::declare_wire_kind(
        &ctx.w.submit_button,
        "fauna.bridges.update_account_alias",
    );
    let w = &ctx.w;
    w.import_sheet.set_visible(false);
    ctx.sheet_kind.set(SheetKind::from_alias(view.kind));
    apply_sheet_kind(w, SheetKind::from_alias(view.kind), true);
    w.kind_picker.set_sensitive(false);
    w.pattern_input.set_text(&view.pattern);
    w.label_input.set_text(&view.label);
    w.spam_threshold_input.set_text(
        &view
            .spam_threshold_override
            .map(|v| v.to_string())
            .unwrap_or_default(),
    );
    w.rate_per_hour_input.set_text(
        &view
            .rate_limit_per_hour
            .map(|v| v.to_string())
            .unwrap_or_default(),
    );
    w.submit_button.set_label(S::SUBMIT);
    let snap = ctx.machine.snapshot();
    paint_create(w, &snap.create_possibility());
    paint_submit(ctx, &snap);
    super::render_error_label(&w.error_label, None);
    w.sheet_group.set_visible(true);
}

/// Read the sheet, build the Create/Update action, dispatch, then render.
fn submit_sheet(ctx: &Rc<AliasesCtx>) {
    let w = &ctx.w;
    // The press asks the answer the submit was painted from, and refuses with
    // its reason on `error-message`; the typed draft stays as it is.
    if crate::form_gate::refuse(&submit_answer(ctx, &ctx.machine.snapshot()), &w.error_label) {
        return;
    }
    let pattern = w.pattern_input.text().trim().to_string();
    let label = w.label_input.text().trim().to_string();
    let spam_threshold_override = fauna_core::format::parse_count(&w.spam_threshold_input.text());
    let rate_limit_per_hour = fauna_core::format::parse_count_i64(&w.rate_per_hour_input.text());

    let action = match ctx.form_mode.get() {
        FormMode::Add => {
            match ctx.sheet_kind.get() {
                // A disposable's address is minted: the sheet sends its
                // lifetime, use count and label (empty = the per-user default).
                SheetKind::Disposable => MailAliasesAction::GenerateDisposable {
                    ttl_days: fauna_core::format::parse_count(&w.ttl_input.text()),
                    uses: fauna_core::format::parse_count(&w.uses_input.text()),
                    label,
                },
                kind => MailAliasesAction::Create {
                    kind: if kind == SheetKind::Wildcard {
                        AliasKind::Wildcard
                    } else {
                        AliasKind::Exact
                    },
                    pattern,
                    label,
                    spam_threshold_override,
                    rate_limit_per_hour,
                },
            }
        }
        FormMode::Edit => {
            let Some(alias_id_hex) = ctx.editing_id.borrow().clone() else {
                return;
            };
            MailAliasesAction::Update {
                alias_id_hex,
                pattern,
                label,
                spam_threshold_override,
                rate_limit_per_hour,
            }
        }
    };

    let machine = Arc::clone(&ctx.machine);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            let _ = machine.dispatch(action).await;
            machine.snapshot()
        },
        move |snap| {
            render(&ctx_render, &snap);
            // Close the sheet only on success; on error render() surfaced
            // snap.error and we leave the sheet open for retry.
            if snap.error.is_none() {
                ctx_render.w.sheet_group.set_visible(false);
            }
        },
    );
}

/// Open the bulk paste-import sheet on an empty textarea + a cleared result
/// (`mail-aliases.md` § Bulk import).
fn open_import_sheet(ctx: &Rc<AliasesCtx>) {
    let w = &ctx.w;
    // Mutually exclusive with the add/edit sheet (mirrors mail_list_members.rs).
    w.sheet_group.set_visible(false);
    w.import_input.buffer().set_text("");
    w.import_result.set_text("");
    w.import_result.set_visible(false);
    super::render_error_label(&w.error_label, None);
    w.import_sheet.set_visible(true);
}

/// Read the import textarea, split it into per-line addresses, and dispatch
/// [`MailAliasesAction::Import`]; `render` then surfaces the per-line outcome
/// summary in `mail-aliases-import-result` (and the refreshed alias list — the
/// shared machine re-lists after a successful import, `aliases.rs::import`).
///
/// Each line is trimmed and blanks are dropped **client-side**, per
/// `mail-aliases.md` § Bulk import ("Blank lines are trimmed and produce no
/// outcome") — a trailing newline in a pasted block must not become an `invalid`
/// outcome. Everything else (validation, dedupe, per-line status) is the nest's
/// + the shared machine's job; this layer holds no import logic.
///
/// The sheet deliberately stays open on submit: `mail-aliases-import-result`
/// lives *inside* it (ui.yaml's `mail-aliases-import-sheet` component), so
/// closing it on success would hide the very outcome the user asked for. Cancel
/// closes it.
fn submit_import(ctx: &Rc<AliasesCtx>) {
    let buf = ctx.w.import_input.buffer();
    let (start, end) = buf.bounds();
    let text = buf.text(&start, &end, false).to_string();
    let lines: Vec<String> = text
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return;
    }
    dispatch_action(ctx, MailAliasesAction::Import { lines });
}

/// Run `machine.hydrate()` on the tokio runtime (retrying while the WS socket
/// comes up after login), then render the snapshot on the GTK main thread.
fn hydrate_and_render(ctx: &Rc<AliasesCtx>) {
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

/// Dispatch a fire-and-render action (generate / revoke / delete) on the tokio
/// runtime, then render the resulting snapshot.
fn dispatch_action(ctx: &Rc<AliasesCtx>, action: MailAliasesAction) {
    let machine = Arc::clone(&ctx.machine);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            let _ = machine.dispatch(action).await;
            machine.snapshot()
        },
        move |snap| render(&ctx_render, &snap),
    );
}

/// Render a `MailAliasesSnapshot` into the page widgets (GTK main thread).
fn render(ctx: &Rc<AliasesCtx>, snap: &MailAliasesSnapshot) {
    let w = &ctx.w;

    super::render_error_label(&w.error_label, snap.error.as_deref());

    // Every create path (add, import — which creates exact aliases too — and
    // the disposable mint) needs a domain to create on: all paint from the
    // shared `MailAliasesSnapshot::create_possibility` answer, never an
    // app-side derivation, and the page says why while it is blocked.
    let create = snap.create_possibility();
    paint_create(w, &create);
    paint_submit(ctx, snap);
    if !create.is_possible() && snap.error.is_none() {
        super::render_error_label(&w.error_label, Some(S::NO_DEFAULT_DOMAIN));
    }

    // Disposable-mint success: copy the full address + show a transient toast.
    if let Some(addr) = &snap.last_minted_address {
        crate::clipboard::copy_text(addr);
        // `copied` reports the exact address that reached the clipboard — the
        // copy-button contract (`account-actor-id-copy-btn`): the clipboard is
        // fire-and-forget, so the confirmation carries what was copied.
        crate::testid::set_test_attr(&w.generate_button, "copied", addr);
        w.minted_toast.set_text(&format!("{} {addr}", S::COPIED));
        w.minted_toast.set_visible(true);
        let toast = w.minted_toast.downgrade();
        glib::timeout_add_local_once(Duration::from_secs(4), move || {
            if let Some(t) = toast.upgrade() {
                t.set_visible(false);
            }
        });
    }

    // Bulk-import outcome (mail-aliases-import-result): the shared
    // `ImportResultView` counts rendered through the `mail_aliases.import_result`
    // template ("{created} created · {existed} already existed · {invalid}
    // invalid" — `existed` is the view's `skipped_duplicate`), plus one
    // `mail_aliases.import_invalid_line` row per invalid outcome
    // (mail-aliases.md:199-201 requires the reason be rendered, not just
    // tallied). The machine clears `last_import_result` at the start of the
    // next dispatch, so the label hides itself again on any following action.
    match &snap.last_import_result {
        Some(result) => {
            let mut text = S::import_result(
                &result.created.to_string(),
                &result.skipped_duplicate.to_string(),
                &result.invalid.to_string(),
            );
            for outcome in &result.outcomes {
                if outcome.status == ImportAliasStatusView::Invalid {
                    text.push('\n');
                    text.push_str(&S::import_invalid_line(
                        &outcome.address,
                        outcome.reason.as_deref().unwrap_or(""),
                    ));
                }
            }
            w.import_result.set_text(&text);
            w.import_result.set_visible(true);
        }
        None => {
            w.import_result.set_text("");
            w.import_result.set_visible(false);
        }
    }

    // Aliases list: tear down the previous rows, rebuild from the snapshot.
    {
        let mut rows = w.rows.borrow_mut();
        for row in rows.drain(..) {
            w.list_group.remove(&row);
        }
        for view in &snap.aliases {
            let audit = snap
                .audit
                .as_ref()
                .filter(|audit| audit.alias_id_hex == view.alias_id_hex);
            let row = build_alias_row(ctx, view, audit);
            w.list_group.add(&row);
            rows.push(row);
        }
    }
    // A real snapshot has landed — the loading window is over, so the
    // placeholder (if shown at all) now means "genuinely empty," not
    // "unknown yet."
    w.list_placeholder.set_title(S::EMPTY);
    w.list_placeholder.set_visible(snap.aliases.is_empty());
}

/// Build one `mail-aliases-list-item` row from an [`AliasView`]. The row
/// itself carries the `mail-aliases-list-item` id (not a sibling marker — a
/// scoped lookup like `mail-aliases-list-item[i]/mail-aliases-list-item-
/// revoke-button` walks the *named widget's own descendants*
/// (`automation/find.rs::scope_root`/`collect_in`), and prefix/suffix
/// children of an `adw::ActionRow` are only reachable that way if the row
/// itself carries the id, mirroring `labeler-catalog-item`'s row-is-the-
/// container shape). Read-only fields carry 1px marker labels; the revoke +
/// overflow-delete are two-click inline confirms (no modal).
fn build_alias_row(
    ctx: &Rc<AliasesCtx>,
    view: &AliasView,
    audit: Option<&fauna_client_mail_settings::AliasAuditView>,
) -> adw::ActionRow {
    let kind_label = fauna_client_mail_settings::alias_kind_badge(view.kind)
        .resolve(crate::i18n::strings::lookup);
    let row = adw::ActionRow::builder()
        .title(&view.address)
        .subtitle(if view.label.is_empty() {
            kind_label.to_string()
        } else {
            format!("{kind_label} · {}", view.label)
        })
        .build();
    set_test_id(&row, ids::MAIL_ALIASES_LIST_ITEM);
    // The row's identity is the address (title); the subtitle is kind/label
    // detail. Declare it — see `testid::set_test_text` for the full story.
    crate::testid::set_test_text(&row, &view.address);

    // Read-only marker labels carrying per-field text for the e2e driver.
    row.add_suffix(&super::value_marker(
        "mail-aliases-list-item-pattern",
        &view.address,
    ));
    row.add_suffix(&super::value_marker(
        "mail-aliases-list-item-kind",
        &kind_label,
    ));
    row.add_suffix(&super::value_marker(
        "mail-aliases-list-item-label",
        &view.label,
    ));
    row.add_suffix(&super::value_marker(
        "mail-aliases-list-item-hits",
        &format_hits(view),
    ));

    // A disposable's expiry and its extend (`mail-aliases.md` § Don't do these
    // — never auto-expire without telling the user, who can extend before it
    // lapses). Both decided by the shared helpers at paint time; the row is
    // rebuilt on every list refresh, so the clock read here is fresh.
    let now_ms = fauna_core::data::Timestamp::now_millis_or_zero() as i64;
    if let Some(expiry) = format_expiry(view, now_ms) {
        row.add_suffix(&super::value_marker(
            ids::MAIL_ALIASES_LIST_ITEM_EXPIRES_AT,
            &expiry,
        ));
    }
    if fauna_client_mail_settings::alias_is_extendable(
        view.kind,
        view.expires_at_ms,
        view.uses_remaining,
        now_ms,
    ) {
        let extend_button = gtk::Button::builder()
            .label(S::EXTEND)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        set_test_id(&extend_button, ids::MAIL_ALIASES_LIST_ITEM_EXTEND_BUTTON);
        crate::offline_gate::declare_wire_kind(
            &extend_button,
            "fauna.bridges.update_account_alias",
        );
        let ctx = Rc::clone(ctx);
        let alias_id_hex = view.alias_id_hex.clone();
        extend_button.connect_clicked(move |_| {
            dispatch_action(
                &ctx,
                MailAliasesAction::Extend {
                    alias_id_hex: alias_id_hex.clone(),
                    // The one moment the gesture fires; the shared machine
                    // refuses a row no longer extendable before any round trip.
                    now_ms: fauna_core::data::Timestamp::now_millis_or_zero() as i64,
                },
            );
        });
        row.add_suffix(&extend_button);
    }

    // The canonical `<handle>@<domain>` row is the user's primary mailbox +
    // AUTH-login identity; the nest rejects disabling, renaming, or deleting it
    // (`canonical_alias_protected`). Render it **read-only** — no
    // toggle/edit/revoke/delete, marked as the primary address — so the
    // protection is visible rather than surfacing only as an error on attempt
    // (`mail-aliases.md` § Aliases UX). This closes the live-found disable-trap
    // at the UI layer; the nest guard backs it for every app. The history
    // disclosure stays (mail history of the primary address).
    // The four mutating controls paint from the shared
    // `AliasView::row_controls_possibility` (absent on the canonical row); each
    // press asks it again.
    let controls = view.row_controls_possibility();
    if !controls.is_shown() {
        let primary_badge = gtk::Label::new(Some(S::PRIMARY_ADDRESS_BADGE));
        primary_badge.add_css_class("dim-label");
        primary_badge.set_valign(gtk::Align::Center);
        primary_badge.set_tooltip_text(Some(S::PRIMARY_ADDRESS_TOOLTIP));
        row.add_suffix(&primary_badge);
        add_audit_disclosure(ctx, &row, view, audit);
        return row;
    }

    // mail-aliases-list-item-disabled-toggle — the alias on/off switch, now
    // **two-way** and **labelled** ("Active"): ON = receiving (enabled); turning
    // it OFF disables (→ Revoke), turning it back ON re-enables (→ Enable). The
    // disable direction is no longer a one-way trap (`mail-aliases.md:156`; the
    // nest also rejects disabling the canonical address, surfaced as an error).
    let active_label = gtk::Label::new(Some(S::ACTIVE_TOGGLE_LABEL));
    active_label.add_css_class("dim-label");
    let disabled_toggle = gtk::Switch::builder()
        .active(!view.disabled)
        .valign(gtk::Align::Center)
        .tooltip_text(S::ACTIVE_TOGGLE_TOOLTIP)
        .build();
    set_test_id(
        &disabled_toggle,
        ids::MAIL_ALIASES_LIST_ITEM_DISABLED_TOGGLE,
    );
    // ON dispatches `Enable` (`fauna.bridges.enable_account_alias`); OFF
    // dispatches `Revoke` (`fauna.bridges.revoke_account_alias`) — distinct
    // kinds on one control, the case tui closed on its
    // `MailAliasesToggleActive` action.
    // Unlike the submit button above, this widget is torn down and rebuilt on
    // every list refresh (`hydrate_and_render`'s `list_group.remove` +
    // `build_alias_row` pass), so `view.disabled` is read fresh at
    // construction every time — no re-declare call is needed, only the one
    // declaration here, keyed on what the NEXT click (the flip from today's
    // state) will issue.
    crate::offline_gate::declare_wire_kind(
        &disabled_toggle,
        if view.disabled {
            "fauna.bridges.enable_account_alias"
        } else {
            "fauna.bridges.revoke_account_alias"
        },
    );
    {
        let ctx = Rc::clone(ctx);
        let alias_id_hex = view.alias_id_hex.clone();
        let controls = controls.clone();
        let syncing = Cell::new(false);
        disabled_toggle.connect_active_notify(move |sw| {
            if syncing.get()
                || crate::possible::refused_toggle(sw, &controls, &ctx.w.error_label, &syncing)
            {
                return;
            }
            // ON → Enable (re-enable); OFF → Revoke (soft-off). On rebuild the
            // switch is constructed with its state before this handler is
            // connected, so a snapshot refresh never re-fires it.
            let action = if sw.is_active() {
                MailAliasesAction::Enable {
                    alias_id_hex: alias_id_hex.clone(),
                }
            } else {
                MailAliasesAction::Revoke {
                    alias_id_hex: alias_id_hex.clone(),
                }
            };
            dispatch_action(&ctx, action);
        });
    }
    let toggle_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    toggle_box.set_valign(gtk::Align::Center);
    toggle_box.append(&active_label);
    toggle_box.append(&disabled_toggle);
    row.add_suffix(&toggle_box);

    // mail-aliases-list-item-edit-button — opens the sheet pre-populated.
    let edit_button = gtk::Button::builder()
        .label(S::EDIT)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    set_test_id(&edit_button, ids::MAIL_ALIASES_LIST_ITEM_EDIT_BUTTON);
    {
        let ctx = Rc::clone(ctx);
        let view = view.clone();
        let controls = controls.clone();
        edit_button.connect_clicked(move |_| {
            if !crate::form_gate::refuse(&controls, &ctx.w.error_label) {
                open_edit_sheet(&ctx, &view);
            }
        });
    }
    row.add_suffix(&edit_button);

    // mail-aliases-list-item-revoke-button — two-click inline confirm → Revoke.
    let revoke_button = gtk::Button::builder()
        .label(S::REVOKE)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    set_test_id(&revoke_button, ids::MAIL_ALIASES_LIST_ITEM_REVOKE_BUTTON);
    crate::offline_gate::declare_wire_kind(&revoke_button, "fauna.bridges.revoke_account_alias");
    {
        let ctx = Rc::clone(ctx);
        let alias_id_hex = view.alias_id_hex.clone();
        let controls = controls.clone();
        super::wire_two_click(
            &revoke_button,
            S::REVOKE,
            crate::i18n::strings::common::CONFIRM_Q,
            false,
            |btn| {
                btn.remove_css_class("flat");
                btn.add_css_class("destructive-action");
            },
            |btn| {
                btn.remove_css_class("destructive-action");
                btn.add_css_class("flat");
            },
            move || {
                if crate::form_gate::refuse(&controls, &ctx.w.error_label) {
                    return;
                }
                dispatch_action(
                    &ctx,
                    MailAliasesAction::Revoke {
                        alias_id_hex: alias_id_hex.clone(),
                    },
                )
            },
        );
    }
    row.add_suffix(&revoke_button);

    // mail-aliases-list-item-overflow-menu — overflow Delete (destructive,
    // irreversible). Two-click inline confirm, no modal.
    let overflow_menu = gtk::Button::builder()
        .label(S::DELETE)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    set_test_id(&overflow_menu, ids::MAIL_ALIASES_LIST_ITEM_OVERFLOW_MENU);
    crate::offline_gate::declare_wire_kind(&overflow_menu, "fauna.bridges.delete_account_alias");
    {
        let ctx = Rc::clone(ctx);
        let alias_id_hex = view.alias_id_hex.clone();
        let controls = controls.clone();
        super::wire_two_click(
            &overflow_menu,
            S::DELETE,
            crate::i18n::strings::common::CONFIRM_Q,
            false,
            |btn| {
                btn.remove_css_class("flat");
                btn.add_css_class("destructive-action");
            },
            |btn| {
                btn.remove_css_class("destructive-action");
                btn.add_css_class("flat");
            },
            move || {
                if crate::form_gate::refuse(&controls, &ctx.w.error_label) {
                    return;
                }
                dispatch_action(
                    &ctx,
                    MailAliasesAction::Delete {
                        alias_id_hex: alias_id_hex.clone(),
                    },
                )
            },
        );
    }
    row.add_suffix(&overflow_menu);
    paint_row_controls(
        &controls,
        [
            disabled_toggle.upcast_ref(),
            edit_button.upcast_ref(),
            revoke_button.upcast_ref(),
            overflow_menu.upcast_ref(),
        ],
    );

    add_audit_disclosure(ctx, &row, view, audit);

    row
}

/// Paint a row's four mutating controls (the Active toggle, Edit, Revoke and
/// the overflow Delete) from the one shared
/// `AliasView::row_controls_possibility` answer.
fn paint_row_controls(controls: &Possibility, widgets: [&gtk::Widget; 4]) {
    for widget in widgets {
        crate::possible::paint(widget, None, controls.clone());
    }
}

/// The history disclosure (`mail-aliases.md` § Per-alias-hit audit list):
/// `mail-aliases-list-item-show-audit`, and — when `audit` (the machine's one
/// open history) is this row's own — one `mail-aliases-audit-item` per hit or
/// the `mail-aliases-audit-empty` line. Which way the click goes is read off
/// the snapshot at paint time (tui's `audit_elements` shape). Shared by the
/// ordinary and canonical (read-only) row layouts.
fn add_audit_disclosure(
    ctx: &Rc<AliasesCtx>,
    row: &adw::ActionRow,
    view: &AliasView,
    audit: Option<&fauna_client_mail_settings::AliasAuditView>,
) {
    let show_audit = gtk::Button::builder()
        .label(if audit.is_some() {
            S::HIDE_AUDIT
        } else {
            S::SHOW_AUDIT
        })
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    set_test_id(&show_audit, ids::MAIL_ALIASES_LIST_ITEM_SHOW_AUDIT);
    {
        let ctx = Rc::clone(ctx);
        let action = if audit.is_some() {
            MailAliasesAction::HideAudit
        } else {
            MailAliasesAction::ShowAudit {
                alias_id_hex: view.alias_id_hex.clone(),
            }
        };
        show_audit.connect_clicked(move |_| dispatch_action(&ctx, action.clone()));
    }
    row.add_suffix(&show_audit);

    let Some(audit) = audit else {
        return;
    };
    let history = gtk::Box::new(gtk::Orientation::Vertical, 2);
    history.set_valign(gtk::Align::Center);
    if audit.hits.is_empty() {
        let empty = gtk::Label::new(Some(S::AUDIT_EMPTY));
        empty.add_css_class("dim-label");
        set_test_id(&empty, ids::MAIL_ALIASES_AUDIT_EMPTY);
        history.append(&empty);
    }
    for hit in &audit.hits {
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        set_test_id(&item, ids::MAIL_ALIASES_AUDIT_ITEM);
        for (id, text) in [
            (
                ids::MAIL_ALIASES_AUDIT_ITEM_MATCHED_ADDRESS,
                hit.matched_address.clone(),
            ),
            (
                ids::MAIL_ALIASES_AUDIT_ITEM_SENDER_DOMAIN,
                hit.sender_domain.clone(),
            ),
            (
                ids::MAIL_ALIASES_AUDIT_ITEM_RECEIVED_AT,
                crate::i18n::local_date(hit.received_at_ms),
            ),
        ] {
            let label = gtk::Label::new(Some(&text));
            label.add_css_class("dim-label");
            set_test_id(&label, id);
            item.append(&label);
        }
        history.append(&item);
    }
    row.add_suffix(&history);
}

/// `mail-aliases-list-item-expires-at` text — the shared `alias_expiry_label`
/// with the expiry date formatted natively (the [`format_hits`] split); `None`
/// for an alias with no expiry.
fn format_expiry(view: &AliasView, now_ms: i64) -> Option<String> {
    let date = view
        .expires_at_ms
        .map(crate::i18n::local_date)
        .unwrap_or_default();
    fauna_client_mail_settings::alias_expiry_label(view.expires_at_ms, now_ms, date)
        .map(|text| text.resolve(crate::i18n::strings::lookup))
}

/// `mail-aliases-list-item-hits` text: hit count + last-hit date if any. The
/// surrounding English template is single-sourced in the shared
/// `fauna_client_mail_settings::alias_hits_label`; only the native local-tz date
/// formatting (`crate::i18n::local_date`) stays here.
fn format_hits(view: &AliasView) -> String {
    fauna_client_mail_settings::alias_hits_label(
        view.hit_count,
        view.last_hit_at_ms.map(crate::i18n::local_date),
    )
    .resolve(crate::i18n::strings::lookup)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testid::widget_names;

    /// Every create path paints from the shared create answer: before the
    /// first snapshot it waits (rule 5); without a canonical alias it is
    /// blocked with the domain reason; with one it is live; with no machine
    /// it is blocked with the unbuilt reason. The edit sheet's submit needs no
    /// domain. Red-verify by making `paint_create` a no-op.
    #[test]
    fn every_create_path_paints_from_the_shared_answer() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            // Online, so the offline gate (which only ever narrows) leaves
            // the page's own painting to be read.
            crate::offline_gate::reset_for_test("connected");
            let (_page, w) = build_page_parts();
            let creates = [
                &w.add_button,
                &w.import_button,
                &w.generate_button,
                &w.import_submit,
            ];
            let reason =
                |a: &Possibility| a.reason().map(|r| r.resolve(crate::i18n::strings::lookup));

            // Before the first snapshot: waiting, with its reason.
            let waiting = Possibility::once_read(false);
            for b in creates {
                // `get_visible`: the widget's own property — the sheets'
                // submits sit inside a sheet hidden until it opens.
                assert!(
                    b.get_visible() && !b.is_sensitive(),
                    "{}: shown {} sensitive {}",
                    b.widget_name(),
                    b.get_visible(),
                    b.is_sensitive()
                );
                assert_eq!(b.tooltip_text().map(|t| t.to_string()), reason(&waiting));
            }

            // Blocked: no canonical alias, so no domain (the shared answer's
            // own reason, `MailAliasesSnapshot::create_possibility`).
            let blocked = Possibility::blocked(fauna_core::localized::LocalizedText::key(
                "mail_aliases.no_default_domain",
            ));
            paint_create(&w, &blocked);
            for b in creates {
                assert!(!b.is_sensitive());
                assert_eq!(
                    b.tooltip_text().as_deref(),
                    Some(S::NO_DEFAULT_DOMAIN),
                    "the domain reason rides the control"
                );
            }
            // Possible once the canonical alias gives a domain.
            paint_create(&w, &Possibility::Possible);
            for b in creates {
                assert!(b.is_sensitive());
            }

            // No machine: blocked with the unbuilt reason (rule 7).
            let unbuilt = fauna_client_mail_settings::mail_usable_unbuilt();
            paint_create(&w, &unbuilt);
            for b in creates {
                assert!(!b.is_sensitive());
                assert_eq!(b.tooltip_text().map(|t| t.to_string()), reason(&unbuilt));
            }
            crate::offline_gate::reset_for_test("disconnected");
        });
    }

    /// A row's four mutating controls paint from the one shared answer:
    /// absent on the canonical row (none shown), live on any other.
    #[test]
    fn row_controls_paint_absent_on_the_canonical_row_and_live_otherwise() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            crate::offline_gate::reset_for_test("connected");
            let toggle = gtk::Switch::new();
            let edit = gtk::Button::new();
            let revoke = gtk::Button::new();
            let overflow = gtk::Button::new();
            let paint = |answer: &Possibility| {
                paint_row_controls(
                    answer,
                    [
                        toggle.upcast_ref(),
                        edit.upcast_ref(),
                        revoke.upcast_ref(),
                        overflow.upcast_ref(),
                    ],
                )
            };
            let mut view = fauna_client_mail_settings::AliasView {
                alias_id_hex: "a1".into(),
                local_domain: "example.net".into(),
                kind: AliasKind::Exact,
                pattern: "shop".into(),
                address: "shop@example.net".into(),
                label: String::new(),
                disabled: false,
                is_canonical: true,
                hit_count: 0,
                last_hit_at_ms: None,
                spam_threshold_override: None,
                rate_limit_per_hour: None,
                rate_limit_per_day: None,
                uses_remaining: None,
                expires_at_ms: None,
            };
            paint(&view.row_controls_possibility());
            for w in [
                toggle.upcast_ref::<gtk::Widget>(),
                edit.upcast_ref(),
                revoke.upcast_ref(),
                overflow.upcast_ref(),
            ] {
                assert!(!w.is_visible(), "absent on the canonical row");
            }
            view.is_canonical = false;
            paint(&view.row_controls_possibility());
            for w in [
                toggle.upcast_ref::<gtk::Widget>(),
                edit.upcast_ref(),
                revoke.upcast_ref(),
                overflow.upcast_ref(),
            ] {
                assert!(w.is_visible() && w.is_sensitive(), "live on another row");
            }
            crate::offline_gate::reset_for_test("disconnected");
        });
    }

    /// The sheet's submit paints from `submit_possibility` over its draft:
    /// blocked on an empty exact pattern with `mail_aliases.pattern_required`,
    /// live once typed, live for a disposable mint without one, and an edit
    /// needs no domain but still a pattern.
    #[test]
    fn the_sheet_submit_paints_from_its_draft_answer() {
        let snap = MailAliasesSnapshot {
            aliases: Vec::new(),
            default_domain: Some("example.net".into()),
            last_minted_address: None,
            last_import_result: None,
            status: fauna_client_mail_settings::AliasesStatus::Idle,
            error: None,
            audit: None,
        };
        let required = |a: Possibility| a.reason().map(|r| r.key.to_string());
        let answer = snap.submit_possibility(false, AliasKind::Exact, "");
        assert_eq!(
            required(answer),
            Some("mail_aliases.pattern_required".to_string())
        );
        assert!(
            snap.submit_possibility(false, AliasKind::Exact, "shop")
                .is_possible()
        );
        assert!(
            snap.submit_possibility(false, AliasKind::Disposable, "")
                .is_possible()
        );
        crate::testid::run_on_gtk_thread(move || {
            let _ = adw::init();
            crate::offline_gate::reset_for_test("connected");
            let button = gtk::Button::new();
            let paint = |a: Possibility| crate::possible::paint(&button, None, a);
            paint(snap.submit_possibility(true, AliasKind::Exact, ""));
            assert!(!button.is_sensitive(), "an edit still needs its pattern");
            paint(snap.submit_possibility(true, AliasKind::Exact, "shop"));
            assert!(button.is_sensitive());
            crate::offline_gate::reset_for_test("disconnected");
        });
    }

    /// The Aliases page exposes every static ui.yaml ID for the `mail-aliases`
    /// page + the add-sheet fields. The indexed `mail-aliases-list-item*` rows
    /// are added from the snapshot at render time (no registered client in this
    /// test), so they're not asserted here.
    #[test]
    fn aliases_page_exposes_static_ui_yaml_ids() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let (page, _refresh) = build_mail_aliases_page();
            let names = widget_names(&page);
            for id in [
                "page-heading",
                "error-message",
                "mail-aliases-add-button",
                "mail-aliases-import-button",
                "mail-aliases-generate-disposable-button",
                "mail-aliases-list",
                "mail-aliases-add-sheet-kind-picker",
                "mail-aliases-add-sheet-pattern-input",
                "mail-aliases-add-sheet-label-input",
                "mail-aliases-add-sheet-spam-threshold-input",
                "mail-aliases-add-sheet-rate-per-hour-input",
                "mail-aliases-add-sheet-ttl-input",
                "mail-aliases-add-sheet-uses-input",
                "mail-aliases-add-sheet-submit-button",
                "mail-aliases-add-sheet-cancel-button",
                // The bulk paste-import sheet (ui.yaml `mail-aliases-import-sheet`
                // component). Hidden until `mail-aliases-import-button` reveals it,
                // but present in the widget tree from page-build.
                "mail-aliases-import-sheet",
                "mail-aliases-import-textarea",
                "mail-aliases-import-submit-button",
                "mail-aliases-import-cancel-button",
                "mail-aliases-import-result",
            ] {
                assert!(
                    names.iter().any(|n| n == id),
                    "missing widget id {id:?}; have {names:?}",
                );
            }
        });
    }
}
