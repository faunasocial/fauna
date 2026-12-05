//! The user-facing "Mail" preferences page (I3 Phase C, linux).
//!
//! Single touchpoint for managing third-party-MUA (Thunderbird, Apple Mail)
//! access to the account: enable/disable mail, see and revoke credentials,
//! rotate the underlying MSEK, and read the MUA connection details. Target
//! state: `docs/goal/ui/mail-settings.md`; feature behavior:
//! `docs/goal/behavior/mail-credentials.md`.
//!
//! # Slice scope
//!
//! Slices 1–2 wired the static skeleton + the shared
//! `fauna_client_mail_settings::MailSettingsMachine` (enable flow). Slice 3
//! adds the credential lifecycle UI: the `mail-add-credential` inline form
//! (name + kind selector + PLAIN password / OAUTHBEARER one-time-token) and
//! soft-revoke — the app-password rows themselves now list on Settings →
//! Connected apps. Per mail-settings.md
//! § Where logic lives, this layer holds **no** business logic — it is dumb
//! rendering of `MailSettingsSnapshot` + dispatch of `MailSettingsAction`.
//!
//! Enable is the "first credential" case: per mail-settings.md § User actions,
//! the enabled-toggle opens the same add-credential form, and submit dispatches
//! `EnableMail` (vs `AddCredential` once mail is already on). Slice 4 wires
//! rotate-keys + the pending-rotation banner.
//!
//! # AT-SPI discoverability (why bare gtk widgets, not adw rows)
//!
//! `adw::PreferencesGroup`/`ActionRow` titles/subtitles and `adw::ComboRow`/
//! `SwitchRow` do not reliably surface their accessible name/description to
//! AT-SPI under Mutter, and a `GtkDropDown`'s selection can't be driven
//! coordinate-free in a headless session (a known coordinate-degraded-automation
//! limitation). So: read-only fields carry
//! a 1px marker `gtk::Label` tagged with `set_test_id`; directly-actuable
//! controls (`gtk::Entry`, `gtk::DropDown`, `gtk::Button`, `gtk::ToggleButton`)
//! carry the ID on the widget itself and are actuated by their own AT-SPI
//! action — the same idiom privacy.rs's email-filter form uses. The
//! add-credential surface is an **inline reveal** (not a modal): the linux
//! state protocol can't open the separate `adw::PreferencesWindow`, so the
//! whole page is embedded in the status view (`views/status.rs`); an inline
//! form stays inside that reachable tree.

use fauna_ui_ids as ids;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use fauna_client_mail_settings::{
    CredentialKind, MailSettingsAction, MailSettingsMachine, MailSettingsSnapshot, SecretBytes,
    SettingsStatus,
};

use fauna_client_bridges::MailAccountClient;
use fauna_core::possibility::{Possibility, ReadState};

use crate::async_helper::spawn_with_snapshot;
use crate::i18n::strings::common;
use crate::i18n::strings::mail_settings as MS;
use crate::i18n::strings::settings::mail as SM;
use crate::testid::{set_test_attr, set_test_id};

/// Which dispatch the add-credential form's submit maps to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FormMode {
    /// First credential on a never-enabled actor → `EnableMail`.
    Enable,
    /// New credential on an already-enabled actor → `AddCredential`.
    Add,
}

/// The credential-management section's widgets — everything
/// [`paint_credential_section`] paints from the shared
/// `MailSettingsSnapshot::credential_management_possibility()` answer.
#[derive(Clone)]
struct CredentialWidgets {
    /// The section title and the one-line pointer to Settings → Connected
    /// apps, where the app passwords now list (`mail-settings.md` § Where the
    /// credential rows render).
    group: adw::PreferencesGroup,
    pointer: gtk::Label,
    /// The add + rotate rows.
    manage_group: adw::PreferencesGroup,
    /// `mail-settings-add-credential-button`.
    add_btn: gtk::Button,
    /// The add button's reason line, beside it (rule 2: within eyeshot).
    reason: gtk::Label,
    /// The keys explainer + rotate-keys row.
    rotate_row: adw::ActionRow,
    /// The MUA connection details.
    mua_group: adw::PreferencesGroup,
    /// The serve-here toggle's group.
    serve_here_group: adw::PreferencesGroup,
}

/// Handles to the widgets the snapshot renders into. GTK objects are
/// reference-counted, so cloning this is cheap and shares the same widgets.
#[derive(Clone)]
struct MailPageWidgets {
    // Top group.
    enabled_toggle: adw::SwitchRow,
    unavailable_row: adw::ActionRow,
    status_marker: gtk::Label,
    status_row: adw::ActionRow,
    error_label: gtk::Label,

    // Pending-rotation banner.
    banner_group: adw::PreferencesGroup,
    resume_btn: gtk::Button,

    // The credential-management section, painted from one shared answer
    // ([`paint_credential_section`]).
    credentials: CredentialWidgets,
    rotate_keys_btn: gtk::Button,

    // Add-credential inline form.
    form_group: adw::PreferencesGroup,
    form_input_box: gtk::Box,
    name_input: gtk::Entry,
    type_selector: gtk::CheckButton,
    plain_box: gtk::Box,
    autogenerate_toggle: gtk::CheckButton,
    password_input: gtk::Entry,
    password_show_toggle: gtk::ToggleButton,
    password_strength: gtk::Label,
    weak_password_warning: gtk::Label,
    token_box: gtk::Box,
    token_display: gtk::Label,
    token_copy_btn: gtk::Button,
    submit_btn: gtk::Button,
    cancel_btn: gtk::Button,

    // Rotate-keys inline form (mail-rotate-keys-confirm).
    rotate_form_group: adw::PreferencesGroup,
    rotate_exclude_box: gtk::Box,
    rotate_exclude_checks: Rc<RefCell<Vec<(String, gtk::CheckButton)>>>,
    rotate_progress: gtk::Label,
    rotate_confirm_btn: gtk::Button,
    rotate_cancel_btn: gtk::Button,
    /// `Some(credentials to re-wrap)` while a confirmed rotation is still
    /// running — set on confirm, cleared when the rotation's own dispatch
    /// returns. While set, the rotate form stays open with its progress line
    /// painted and its controls disabled, so the multi-step rotation is visible
    /// while it runs and cannot be started twice (`mail-settings.md` § Element
    /// visibility) — the tui and web shape.
    rotation_in_flight: Rc<Cell<Option<u64>>>,

    // MUA instructions group. The IMAP/SMTP rows describe the email protocol and
    // render when email is enabled; the CalDAV rows describe the calendar protocol
    // and render when CalDAV is enabled (the two enable independently —
    // caldav-server.md § Independent enablement); the WebDAV row is a single URL
    // (no host/port split — no SRV autodiscovery exists for WebDAV) gated on
    // `serves_webdav_set` (the actor serving >=1 folder over WebDAV). Username +
    // AUTH are shared by all three, so they show whenever the group does. The
    // per-protocol row handles are held so render() can gate each protocol's rows
    // individually within the one `mail-settings-mua-instructions` group.
    mua_imap_host_row: adw::ActionRow,
    mua_imap_host: gtk::Label,
    mua_imap_port_row: adw::ActionRow,
    mua_imap_port: gtk::Label,
    mua_smtp_host_row: adw::ActionRow,
    mua_smtp_host: gtk::Label,
    mua_smtp_port_row: adw::ActionRow,
    mua_smtp_port: gtk::Label,
    mua_caldav_host_row: adw::ActionRow,
    mua_caldav_host: gtk::Label,
    mua_caldav_port_row: adw::ActionRow,
    mua_caldav_port: gtk::Label,
    mua_webdav_url_row: adw::ActionRow,
    mua_webdav_url: gtk::Label,
    mua_username: gtk::Label,
    mua_auth: gtk::Label,

    // Local IMAP/CalDAV-serving toggle (its group rides `credentials`).
    serve_here_toggle: adw::SwitchRow,

    // Forwarding group (visible while mail is enabled; mail-forwarding.md
    // § Per-account "forward all", § Per-account forward rate-limit).
    forwarding_group: adw::PreferencesGroup,
    forward_all_to_input: gtk::Entry,
    forward_per_hour_input: gtk::Entry,
    forward_per_hour_row: adw::ActionRow,
    /// The admin ceiling the nest returned beside the limit — the field's
    /// bound, never hard-coded. `None` until the first read resolves; the
    /// limit commit is inert until then.
    forward_ceiling: Rc<Cell<Option<u32>>>,

    // Per-account switches, automatic reply and quota (visible while mail is
    // enabled; `mail-policy-config.md` § Tier 3, `email-filters.md` § The
    // auto-respond setting). Every row stays hidden until its first nest read
    // lands, so a click can never write a guessed value.
    account_group: adw::PreferencesGroup,
    receive_toggle: adw::SwitchRow,
    send_toggle: adw::SwitchRow,
    scan_result_visible_toggle: adw::SwitchRow,
    autorespond_toggle: adw::SwitchRow,
    autorespond_message_input: gtk::Entry,
    mailbox_quota_row: adw::ActionRow,
    mailbox_quota: gtk::Label,
    submission_quota_row: adw::ActionRow,
    submission_quota: gtk::Label,
    over_quota_row: adw::ActionRow,
    over_quota_notice: gtk::Label,
    /// `(receive_enabled, send_enabled, scan_result_visible)` as the nest last
    /// confirmed them.
    switches: Rc<Cell<Option<(bool, bool, bool)>>>,
    /// Whether the automatic reply is on, as the filter rules last read it.
    autorespond_on: Rc<Cell<Option<bool>>>,
    /// Where the forward-all read stands: the input and its commit wait on it
    /// (`mail-settings.md` § Errors & edge cases, *Controls wait for their
    /// reads*), so a pre-read empty draft never clears a forward.
    forward_all_read: Rc<Cell<ReadState>>,
    /// Where the forward-rate read stands: the limit and its commit wait on
    /// it, since the ceiling that bounds the value comes with it.
    forward_per_hour_read: Rc<Cell<ReadState>>,
    /// Where the automatic-reply read stands: the toggle, the message input
    /// and its commit — which also turns the reply on — wait on it.
    autorespond_read: Rc<Cell<ReadState>>,
}

/// Everything the page's event handlers + render need: the shared machine, the
/// tokio handle for async dispatch, the toggle re-entrancy guard, the current
/// form mode, and the widget handles. `Rc`-shared into every closure.
struct MailPageCtx {
    machine: Arc<MailSettingsMachine>,
    nest: Arc<fauna_client::NestClient>,
    rt: tokio::runtime::Handle,
    guard: Rc<Cell<bool>>,
    form_mode: Cell<FormMode>,
    w: MailPageWidgets,
}

/// Build the "Mail & Calendar" preferences page.
pub fn build_mail_page() -> adw::PreferencesPage {
    // Ampersand handling: AdwPreferencesPage.title is NOT Pango markup (the bare
    // "&" renders literally), but AdwPreferencesGroup.title IS markup — empirically
    // it emits `Gtk-WARNING: Failed to set text … from markup` on a bare "&" (the
    // Adw GIR omits this, but the runtime warns; same root cause as the
    // AdwPreferencesRow `serve_here_toggle` set_use_markup(false) below). Groups
    // expose no use-markup property, so escape "&" → "&amp;" in group titles; the
    // page title stays raw.
    let page = adw::PreferencesPage::builder()
        .title(SM::SECTION_TITLE)
        .icon_name("mail-unread-symbolic")
        .build();

    // --- Top group: heading + enable toggle + status + page-level error ---
    let top_group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(SM::SECTION_TITLE).as_str())
        .description(SM::SECTION_DESCRIPTION)
        .build();

    // page-heading — global-rule heading element. A marker label so AT-SPI
    // resolves the ID; the visible group title carries the human-readable text.
    top_group.set_header_suffix(Some(&super::marker("page-heading")));

    // mail-settings-enabled-toggle — a native adw::SwitchRow. The in-process
    // agent actuates a Switch via set_active, so no ToggleButton work-around is
    // needed; the separate status row below mirrors the on/off state.
    let enabled_toggle = adw::SwitchRow::builder()
        .title(SM::ENABLE_TITLE)
        .subtitle(SM::ENABLE_SUBTITLE)
        .active(false)
        .build();
    set_test_id(&enabled_toggle, ids::MAIL_SETTINGS_ENABLED_TOGGLE);
    // The toggle is a composite: ON opens the add-credential form, whose own
    // `mail-add-credential-submit-button` already declares the kind that binds
    // that leg (`MailAddCredentialSubmit`). OFF's ceremony instead dead-ends at
    // an `adw::AlertDialog` confirm button (via `crate::confirm_dialog`) with no
    // persistent widget reference — so the ENTRY is what declares the OFF
    // leg's kind (`MailDisableConfirm`'s `DisableMail`, an OfflineSafe
    // `fauna.state.mail` write, not a bridge call).
    crate::offline_gate::declare_wire_kind(&enabled_toggle, "fauna.account.state.put");
    top_group.add(&enabled_toggle);

    // mail-settings-unavailable-notice — on a box that cannot enable mail
    // (`snapshot.mail_unavailable_here`) it stands in for the toggle's enable
    // explanation; hidden otherwise (mail-settings.md § Layout & flow).
    let (unavailable_row, _unavailable_notice) = mua_field_row(
        "",
        crate::i18n::strings::mail_settings::UNAVAILABLE_NOTICE,
        ids::MAIL_SETTINGS_UNAVAILABLE_NOTICE,
    );
    unavailable_row.set_visible(false);
    top_group.add(&unavailable_row);

    // mail-settings-status-indicator — subtle status line. The marker label
    // carries the status text for the e2e driver; the row subtitle mirrors it.
    let status_marker = super::marker("mail-settings-status-indicator");
    let status_row = adw::ActionRow::builder()
        .title(common::STATUS)
        .subtitle(SM::STATUS_DISABLED)
        .build();
    status_row.add_suffix(&status_marker);
    top_group.add(&status_row);

    // error-message — page-level error label (Rule 2), hidden until set.
    let error_label = gtk::Label::builder().visible(false).build();
    set_test_id(&error_label, ids::ERROR_MESSAGE);
    let error_row = adw::ActionRow::builder().activatable(false).build();
    error_row.add_suffix(&error_label);
    top_group.add(&error_row);

    page.add(&top_group);

    // --- Pending-rotation banner (shown when snapshot.pending_rotation set) ---
    let banner_group = adw::PreferencesGroup::new();
    banner_group.set_visible(false);
    let banner_row = adw::ActionRow::builder()
        .title(SM::BANNER_TITLE)
        .subtitle(SM::BANNER_SUBTITLE)
        .build();
    banner_row.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
    banner_row.add_suffix(&super::value_marker(
        "mail-settings-pending-rotation-banner",
        SM::BANNER_TITLE,
    ));
    let resume_btn = gtk::Button::builder()
        .label(SM::RESUME)
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    set_test_id(
        &resume_btn,
        ids::MAIL_SETTINGS_PENDING_ROTATION_RESUME_BUTTON,
    );
    crate::offline_gate::declare_wire_kind(&resume_btn, "fauna.bridges.provision_wrapped_mls_blob");
    banner_row.add_suffix(&resume_btn);
    banner_group.add(&banner_row);
    page.add(&banner_group);

    // --- Credentials pointer group ---
    // The app-password rows (now `connected-apps-item*`) live on
    // Settings → Connected apps; this group keeps the one line that says so.
    // Visible when a mailbox exists.
    let credentials_group = adw::PreferencesGroup::builder()
        .title(SM::CREDENTIALS_TITLE)
        .build();
    let credentials_pointer = gtk::Label::builder()
        .label(MS::CREDENTIALS_ON_CONNECTED_APPS)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    credentials_group.add(&credentials_pointer);
    credentials_group.set_visible(false);
    credentials_pointer.set_visible(false);
    page.add(&credentials_group);

    // --- Manage group: add-credential + rotate-keys buttons ---
    let manage_group = adw::PreferencesGroup::new();
    manage_group.set_visible(false);

    // mail-settings-add-credential-button — visible when enabled.
    let add_credential_btn = gtk::Button::builder()
        .label(SM::ADD_CREDENTIAL)
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    set_test_id(
        &add_credential_btn,
        ids::MAIL_SETTINGS_ADD_CREDENTIAL_BUTTON,
    );
    // The button's reason line (mail off → names the enable toggle above),
    // painted by `crate::possible::paint`; hidden while the button is live.
    let credentials_reason = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .visible(false)
        .css_classes(["dim-label"])
        .build();
    let add_row = adw::ActionRow::builder().activatable(false).build();
    add_row.add_prefix(&credentials_reason);
    add_row.add_suffix(&add_credential_btn);
    manage_group.add(&add_row);

    // mail-settings-rotate-keys-button — visible when enabled + ≥1 credential.
    let rotate_keys_btn = gtk::Button::builder()
        .label(SM::ROTATE_KEYS)
        .valign(gtk::Align::Center)
        .css_classes(["destructive-action"])
        .build();
    set_test_id(&rotate_keys_btn, ids::MAIL_SETTINGS_ROTATE_KEYS_BUTTON);
    // mail-settings-keys-info — the (i) explainer beside the rotate-keys button:
    // what the keys protect, when to rotate (suspected compromise) vs revoke one
    // retired credential, and that already-received mail stays readable. The
    // shared copy (S.mail_settings.keys_info) is the rotate row's subtitle (the
    // user-visible rationale) and a 1px marker carries it for the e2e driver.
    let rotate_row = adw::ActionRow::builder()
        .activatable(false)
        .title(SM::KEYS_TITLE)
        .subtitle(MS::KEYS_INFO)
        .build();
    rotate_row.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
    rotate_row.add_suffix(&super::value_marker(
        "mail-settings-keys-info",
        MS::KEYS_INFO,
    ));
    rotate_row.add_suffix(&rotate_keys_btn);
    manage_group.add(&rotate_row);
    page.add(&manage_group);

    // --- Add-credential inline form (mail-add-credential; hidden) ---
    // An inline reveal rather than a modal — see the module docs. The form
    // reuses the page's `page-heading` and `error-message` (per ui-actual-
    // linux.yaml, those are not listed missing for the mail-add-credential
    // page; the inline form shares the page's generic ones).
    let form_group = adw::PreferencesGroup::builder()
        .title(SM::ADD_TITLE)
        .build();
    form_group.set_visible(false);

    let form_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    form_box.set_margin_top(8);
    form_box.set_margin_bottom(8);

    // The input section (name + kind + PLAIN fields + submit). Hidden once an
    // OAUTHBEARER token is shown (the form switches to the token reveal).
    let form_input_box = gtk::Box::new(gtk::Orientation::Vertical, 8);

    // mail-add-credential-name-input.
    let name_input = gtk::Entry::builder()
        .placeholder_text(SM::NAME_PLACEHOLDER)
        .build();
    set_test_id(&name_input, ids::MAIL_ADD_CREDENTIAL_NAME_INPUT);
    form_input_box.append(&name_input);

    // mail-add-credential-type-selector — credential-kind picker. A single
    // native gtk::CheckButton with one stable id (value-via-state, per
    // mail-settings.md § the singular selector decision): unchecked =
    // OAUTHBEARER (the recommended default per `mail-credentials.md` § KDF
    // choice), checked = PLAIN, which reveals the password fields. It is the
    // binary-checkbox form of the catalog's "pick-one" intent — a 2-element
    // radio group would split the single e2e id (`click` flips Bearer↔PLAIN)
    // for no clarity gain, and there is no web counterpart to match.
    let type_selector = gtk::CheckButton::with_label(SM::TYPE_SELECTOR);
    set_test_id(&type_selector, ids::MAIL_ADD_CREDENTIAL_TYPE_SELECTOR);
    form_input_box.append(&type_selector);

    // PLAIN-only fields: auto-generate toggle + password entry + show toggle +
    // strength readout + weak-password warning.
    let plain_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    plain_box.set_visible(false);

    // mail-add-credential-autogenerate-toggle — DEFAULT ON (mail-credentials.md
    // § Auto-generated bridge password). When on, the password input holds a
    // client-minted ~143-bit secret (generate_bridge_password()) and is
    // read-only (shown-once to copy into the MUA); turning it off enables manual
    // entry. The fill/read-only wiring lives in `apply_autogen_state`.
    let autogenerate_toggle = gtk::CheckButton::with_label(SM::AUTOGENERATE);
    autogenerate_toggle.set_active(true);
    set_test_id(
        &autogenerate_toggle,
        ids::MAIL_ADD_CREDENTIAL_AUTOGENERATE_TOGGLE,
    );
    plain_box.append(&autogenerate_toggle);

    let pw_hbox = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    // mail-add-credential-password-input.
    let password_input = gtk::Entry::builder()
        .placeholder_text(SM::PASSWORD_PLACEHOLDER)
        .visibility(false)
        .hexpand(true)
        .build();
    set_test_id(&password_input, ids::MAIL_ADD_CREDENTIAL_PASSWORD_INPUT);
    pw_hbox.append(&password_input);
    // mail-add-credential-password-show-toggle.
    let password_show_toggle = gtk::ToggleButton::builder().label(SM::SHOW).build();
    set_test_id(
        &password_show_toggle,
        ids::MAIL_ADD_CREDENTIAL_PASSWORD_SHOW_TOGGLE,
    );
    pw_hbox.append(&password_show_toggle);
    plain_box.append(&pw_hbox);

    // mail-add-credential-password-strength-meter — advisory text readout.
    let password_strength = gtk::Label::builder()
        .label("")
        .halign(gtk::Align::Start)
        .css_classes(["dim-label"])
        .visible(false)
        .build();
    set_test_id(
        &password_strength,
        ids::MAIL_ADD_CREDENTIAL_PASSWORD_STRENGTH_METER,
    );
    plain_box.append(&password_strength);

    // mail-add-credential-weak-password-warning — shown only when auto-generate
    // is OFF (manual entry weakens at-rest security: the password Argon2id-wraps
    // the MLS capability). Hidden by default (auto-generate defaults ON).
    // TODO(Feature C): gate additionally on an encrypted nest via
    // password_gen::warn_manual_password once MailSettingsSnapshot carries the
    // storage mode (today the page has no nest-encrypted signal; on the
    // encrypted dogfood deployments this manual-only warning is already correct).
    let weak_password_warning = gtk::Label::builder()
        .label(SM::WEAK_PASSWORD_WARNING)
        .wrap(true)
        .halign(gtk::Align::Start)
        .css_classes(["warning"])
        .visible(false)
        .build();
    set_test_id(
        &weak_password_warning,
        ids::MAIL_ADD_CREDENTIAL_WEAK_PASSWORD_WARNING,
    );
    plain_box.append(&weak_password_warning);
    form_input_box.append(&plain_box);

    // mail-add-credential-submit-button.
    let submit_btn = gtk::Button::builder()
        .label(SM::SUBMIT_ADD)
        .css_classes(["suggested-action"])
        .build();
    set_test_id(&submit_btn, ids::MAIL_ADD_CREDENTIAL_SUBMIT_BUTTON);
    // Both submit arms — first credential (Enable) and subsequent (Add) — end in
    // the same provisioning write, so the add-vs-enable mode this button does
    // not carry never changes the kind (mirrors tui's `MailAddCredentialSubmit`
    // ruling).
    crate::offline_gate::declare_wire_kind(&submit_btn, "fauna.bridges.provision_wrapped_mls_blob");
    form_input_box.append(&submit_btn);
    form_box.append(&form_input_box);

    // OAUTHBEARER one-time token reveal (shown after a successful submit).
    let token_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    token_box.set_visible(false);
    let token_warning = gtk::Label::builder()
        .label(SM::TOKEN_WARNING)
        .halign(gtk::Align::Start)
        .wrap(true)
        .css_classes(["dim-label"])
        .build();
    token_box.append(&token_warning);
    // mail-add-credential-token-display.
    let token_display = gtk::Label::builder()
        .label("")
        .selectable(true)
        .wrap(true)
        .halign(gtk::Align::Start)
        .css_classes(["monospace"])
        .build();
    set_test_id(&token_display, ids::MAIL_ADD_CREDENTIAL_TOKEN_DISPLAY);
    token_box.append(&token_display);
    // mail-add-credential-token-copy-button.
    let token_copy_btn = gtk::Button::builder().label(SM::COPY_TOKEN).build();
    set_test_id(&token_copy_btn, ids::MAIL_ADD_CREDENTIAL_TOKEN_COPY_BUTTON);
    token_box.append(&token_copy_btn);
    form_box.append(&token_box);

    // mail-add-credential-cancel-button.
    let cancel_btn = gtk::Button::builder().label(SM::CANCEL).build();
    set_test_id(&cancel_btn, ids::MAIL_ADD_CREDENTIAL_CANCEL_BUTTON);
    form_box.append(&cancel_btn);

    form_group.add(&form_box);
    page.add(&form_group);

    // --- Rotate-keys inline form (mail-rotate-keys-confirm; hidden) ---
    // Inline reveal (not a modal), same rationale as the add-credential form.
    // Opened by the rotate-keys button; confirm dispatches StartRotation with
    // the credentials the user checked as compromised.
    let rotate_form_group = adw::PreferencesGroup::builder()
        .title(SM::ROTATE_TITLE)
        .build();
    rotate_form_group.set_visible(false);
    let rotate_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    rotate_box.set_margin_top(8);
    rotate_box.set_margin_bottom(8);

    // mail-rotate-keys-warning-text — canned compromise/resumable warning.
    let rotate_warning = gtk::Label::builder()
        .label(SM::ROTATE_WARNING)
        .halign(gtk::Align::Start)
        .wrap(true)
        .build();
    set_test_id(&rotate_warning, ids::MAIL_ROTATE_KEYS_WARNING_TEXT);
    rotate_box.append(&rotate_warning);

    let rotate_exclude_caption = gtk::Label::builder()
        .label(SM::ROTATE_EXCLUDE_CAPTION)
        .halign(gtk::Align::Start)
        .css_classes(["dim-label"])
        .build();
    rotate_box.append(&rotate_exclude_caption);

    // mail-rotate-keys-exclude-list — container for one checkbox per credential,
    // rebuilt when the form opens (see open_rotate_form). The container carries
    // the ID; per-credential checkboxes have no separate ui.yaml ID.
    let rotate_exclude_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    set_test_id(&rotate_exclude_box, ids::MAIL_ROTATE_KEYS_EXCLUDE_LIST);
    rotate_box.append(&rotate_exclude_box);

    // mail-rotate-keys-progress-indicator — reflects status::RotationInProgress.
    let rotate_progress = gtk::Label::builder()
        .label("")
        .halign(gtk::Align::Start)
        .css_classes(["dim-label"])
        .build();
    set_test_id(&rotate_progress, ids::MAIL_ROTATE_KEYS_PROGRESS_INDICATOR);
    rotate_box.append(&rotate_progress);

    // mail-rotate-keys-confirm-button.
    let rotate_confirm_btn = gtk::Button::builder()
        .label(SM::ROTATE_CONFIRM)
        .css_classes(["destructive-action"])
        .build();
    set_test_id(&rotate_confirm_btn, ids::MAIL_ROTATE_KEYS_CONFIRM_BUTTON);
    crate::offline_gate::declare_wire_kind(
        &rotate_confirm_btn,
        "fauna.bridges.provision_wrapped_mls_blob",
    );
    rotate_box.append(&rotate_confirm_btn);

    // mail-rotate-keys-cancel-button.
    let rotate_cancel_btn = gtk::Button::builder().label(SM::CANCEL).build();
    set_test_id(&rotate_cancel_btn, ids::MAIL_ROTATE_KEYS_CANCEL_BUTTON);
    rotate_box.append(&rotate_cancel_btn);

    rotate_form_group.add(&rotate_box);
    page.add(&rotate_form_group);

    // --- MUA setup instructions group (read-only; visible when a mailbox exists) ---
    let mua_group = adw::PreferencesGroup::builder()
        // "&" escaped — AdwPreferencesGroup.title is Pango markup (see build_mail_page top).
        .title(glib::markup_escape_text(SM::MUA_TITLE).as_str())
        .description(SM::MUA_DESCRIPTION)
        .build();
    mua_group.set_header_suffix(Some(&super::marker("mail-settings-mua-instructions")));
    mua_group.set_visible(false);

    let (imap_host_row, mua_imap_host) = mua_field_row(
        SM::MUA_IMAP_HOST,
        "mail.[your-domain]",
        "mail-settings-mua-imap-host",
    );
    mua_group.add(&imap_host_row);
    let (imap_port_row, mua_imap_port) =
        mua_field_row(SM::MUA_IMAP_PORT, "993", "mail-settings-mua-imap-port");
    mua_group.add(&imap_port_row);
    let (smtp_host_row, mua_smtp_host) = mua_field_row(
        SM::MUA_SMTP_HOST,
        "mail.[your-domain]",
        "mail-settings-mua-smtp-host",
    );
    mua_group.add(&smtp_host_row);
    let (smtp_port_row, mua_smtp_port) =
        mua_field_row(SM::MUA_SMTP_PORT, "465", "mail-settings-mua-smtp-port");
    mua_group.add(&smtp_port_row);
    // CalDAV (calendar) connection detail — mail.<domain>:443 (caldav-server.md
    // § Network exposure). Gated on CalDAV being enabled, independent of email.
    let (caldav_host_row, mua_caldav_host) = mua_field_row(
        SM::MUA_CALDAV_HOST,
        "mail.[your-domain]",
        "mail-settings-mua-caldav-host",
    );
    mua_group.add(&caldav_host_row);
    let (caldav_port_row, mua_caldav_port) =
        mua_field_row(SM::MUA_CALDAV_PORT, "443", "mail-settings-mua-caldav-port");
    mua_group.add(&caldav_port_row);
    // WebDAV (files) connection detail — one full collection-root URL, not a
    // host/port pair (no SRV autodiscovery exists for WebDAV). Gated on
    // `serves_webdav_set` (this actor serves >=1 folder over WebDAV),
    // independent of email/CalDAV/CardDAV.
    let (webdav_url_row, mua_webdav_url) = mua_field_row(
        SM::MUA_WEBDAV_URL,
        "https://mail.[your-domain]/webdav/",
        "mail-settings-mua-webdav-url",
    );
    mua_group.add(&webdav_url_row);
    let (username_row, mua_username) = mua_field_row(
        SM::MUA_USERNAME,
        "[handle]+[credential-id]@[your-domain]",
        "mail-settings-mua-username-format",
    );
    mua_group.add(&username_row);
    let (auth_row, mua_auth) = mua_field_row(
        SM::MUA_AUTH,
        "OAUTHBEARER or PLAIN",
        "mail-settings-mua-auth-mechanism",
    );
    mua_group.add(&auth_row);
    page.add(&mua_group);

    // --- Local IMAP/CalDAV-serving toggle (visible when enabled) ---
    // mail-settings-serve-here-toggle — user-set, default on. Turning it off
    // tells *this* nest's MDA not to serve the user's mailbox over IMAP/CalDAV
    // (the private-home-behind-public-relay deployment). A native adw::SwitchRow,
    // actuated by the agent via set_active; its on/off is carried for the e2e
    // driver via the `state` attr in render(). See mail-settings.md
    // § Local IMAP/CalDAV-serving toggle.
    let serve_here_group = adw::PreferencesGroup::new();
    serve_here_group.set_visible(false);
    // i18n strings are plain text shared by all 7 apps and may contain bare
    // `&`/`<`/`>` (SERVE_HERE_LABEL has "mail & calendar"). AdwPreferencesRow
    // defaults `use-markup=true`, which would break Pango parsing of the title.
    // Disable markup *before* setting the title — applying the title through the
    // builder parses it as markup at `.build()` time and emits the Gtk-WARNING
    // before any later `set_use_markup(false)` could take effect. (Mirrors the
    // `set_use_markup(false)` prior art on plain labels across this area.) Never
    // escape in en.yaml; other apps render the same strings in non-markup
    // contexts where `&amp;` would show literally.
    let serve_here_toggle = adw::SwitchRow::builder().active(true).build();
    serve_here_toggle.set_use_markup(false);
    serve_here_toggle.set_title(MS::SERVE_HERE_LABEL);
    serve_here_toggle.set_subtitle(MS::SERVE_HERE_SUBTITLE);
    set_test_id(&serve_here_toggle, ids::MAIL_SETTINGS_SERVE_HERE_TOGGLE);
    crate::offline_gate::declare_wire_kind(
        &serve_here_toggle,
        "fauna.bridges.set_mail_serving_enabled",
    );
    serve_here_group.add(&serve_here_toggle);
    page.add(&serve_here_group);

    // --- Forwarding (visible while mail is enabled) ---
    // mail-settings-forward-all-to-input / -forward-per-hour-input: two
    // save-on-Enter entries (the Spam page's threshold shape — no save button).
    // The shared `forwarding` parsers check the draft first; a committed value
    // repaints from the nest's re-read, never the keystrokes.
    let forwarding_group = adw::PreferencesGroup::builder()
        .title(MS::FORWARDING_TITLE)
        .build();
    forwarding_group.set_visible(false);
    let forward_all_to_input = gtk::Entry::builder().valign(gtk::Align::Center).build();
    set_test_id(
        &forward_all_to_input,
        ids::MAIL_SETTINGS_FORWARD_ALL_TO_INPUT,
    );
    crate::offline_gate::declare_wire_kind(
        &forward_all_to_input,
        "fauna.bridges.set_forward_all_to",
    );
    let forward_all_to_row = adw::ActionRow::builder()
        .title(MS::FORWARD_ALL_TO_LABEL)
        .subtitle(MS::FORWARD_ALL_TO_SUBTITLE)
        .activatable(false)
        .build();
    forward_all_to_row.set_use_markup(false);
    forward_all_to_row.add_suffix(&forward_all_to_input);
    forwarding_group.add(&forward_all_to_row);
    let forward_per_hour_input = gtk::Entry::builder().valign(gtk::Align::Center).build();
    set_test_id(
        &forward_per_hour_input,
        ids::MAIL_SETTINGS_FORWARD_PER_HOUR_INPUT,
    );
    crate::offline_gate::declare_wire_kind(
        &forward_per_hour_input,
        "fauna.bridges.set_forward_per_hour",
    );
    let forward_per_hour_row = adw::ActionRow::builder()
        .title(MS::FORWARD_PER_HOUR_LABEL)
        .activatable(false)
        .build();
    forward_per_hour_row.set_use_markup(false);
    forward_per_hour_row.add_suffix(&forward_per_hour_input);
    forwarding_group.add(&forward_per_hour_row);
    page.add(&forwarding_group);

    // --- Receive / send switches, automatic reply, mailbox quota ---
    // Non-optimistic, the serve-here shape: each switch repaints from the
    // nest's re-read, and the `state` attr carries its on/off.
    let account_group = adw::PreferencesGroup::new();
    account_group.set_visible(false);
    let switch_row = |title: &str, subtitle: &str, id: &str, kind: &'static str| {
        let row = adw::SwitchRow::builder().build();
        row.set_use_markup(false);
        row.set_title(title);
        row.set_subtitle(subtitle);
        row.set_visible(false);
        set_test_id(&row, id);
        crate::offline_gate::declare_wire_kind(&row, kind);
        row
    };
    let receive_toggle = switch_row(
        MS::RECEIVE_LABEL,
        MS::RECEIVE_SUBTITLE,
        ids::MAIL_SETTINGS_RECEIVE_TOGGLE,
        "fauna.bridges.set_mail_switches",
    );
    let send_toggle = switch_row(
        MS::SEND_LABEL,
        MS::SEND_SUBTITLE,
        ids::MAIL_SETTINGS_SEND_TOGGLE,
        "fauna.bridges.set_mail_switches",
    );
    let scan_result_visible_toggle = switch_row(
        MS::SCAN_RESULT_VISIBLE_LABEL,
        MS::SCAN_RESULT_VISIBLE_SUBTITLE,
        ids::MAIL_SETTINGS_SCAN_RESULT_VISIBLE_TOGGLE,
        "fauna.bridges.set_mail_switches",
    );
    // The facade's binding leg is the filter-rule create (tui's declaration).
    let autorespond_toggle = switch_row(
        MS::AUTORESPOND_LABEL,
        MS::AUTORESPOND_SUBTITLE,
        ids::MAIL_SETTINGS_AUTORESPOND_TOGGLE,
        "fauna.email.filters.create",
    );
    account_group.add(&receive_toggle);
    account_group.add(&send_toggle);
    account_group.add(&scan_result_visible_toggle);
    // Shown from the start, blocked until its read lands (`paint_read_gated`).
    autorespond_toggle.set_visible(true);
    account_group.add(&autorespond_toggle);
    let autorespond_message_input = gtk::Entry::builder().valign(gtk::Align::Center).build();
    set_test_id(
        &autorespond_message_input,
        ids::MAIL_SETTINGS_AUTORESPOND_MESSAGE_INPUT,
    );
    crate::offline_gate::declare_wire_kind(
        &autorespond_message_input,
        "fauna.email.filters.create",
    );
    let autorespond_message_row = adw::ActionRow::builder()
        .title(MS::AUTORESPOND_MESSAGE_LABEL)
        .activatable(false)
        .build();
    autorespond_message_row.set_use_markup(false);
    autorespond_message_row.add_suffix(&autorespond_message_input);
    account_group.add(&autorespond_message_row);
    // Read-only readouts: a 1px marker carries the id, the row's subtitle the
    // painted text (the `mua_field_row` idiom).
    let (mailbox_quota_row, mailbox_quota) =
        mua_field_row("", "", ids::MAIL_SETTINGS_MAILBOX_QUOTA);
    mailbox_quota_row.set_visible(false);
    account_group.add(&mailbox_quota_row);
    let (submission_quota_row, submission_quota) =
        mua_field_row("", "", ids::MAIL_SETTINGS_SUBMISSION_QUOTA);
    submission_quota_row.set_visible(false);
    account_group.add(&submission_quota_row);
    let (over_quota_row, over_quota_notice) =
        mua_field_row("", "", ids::MAIL_SETTINGS_OVER_QUOTA_NOTICE);
    over_quota_row.set_visible(false);
    account_group.add(&over_quota_row);
    page.add(&account_group);

    // --- Wire the shared state machine ---
    let widgets = MailPageWidgets {
        enabled_toggle,
        unavailable_row,
        status_marker,
        status_row,
        error_label,
        banner_group,
        resume_btn,
        credentials: CredentialWidgets {
            group: credentials_group,
            pointer: credentials_pointer,
            manage_group,
            add_btn: add_credential_btn,
            reason: credentials_reason,
            rotate_row,
            mua_group,
            serve_here_group,
        },
        rotate_keys_btn,
        form_group,
        form_input_box,
        name_input,
        type_selector,
        plain_box,
        autogenerate_toggle,
        password_input,
        password_show_toggle,
        password_strength,
        weak_password_warning,
        token_box,
        token_display,
        token_copy_btn,
        submit_btn,
        cancel_btn,
        rotate_form_group,
        rotate_exclude_box,
        rotate_exclude_checks: Rc::new(RefCell::new(Vec::new())),
        rotate_progress,
        rotate_confirm_btn,
        rotate_cancel_btn,
        rotation_in_flight: Rc::new(Cell::new(None)),
        mua_imap_host_row: imap_host_row,
        mua_imap_host,
        mua_imap_port_row: imap_port_row,
        mua_imap_port,
        mua_smtp_host_row: smtp_host_row,
        mua_smtp_host,
        mua_smtp_port_row: smtp_port_row,
        mua_smtp_port,
        mua_caldav_host_row: caldav_host_row,
        mua_caldav_host,
        mua_caldav_port_row: caldav_port_row,
        mua_caldav_port,
        mua_webdav_url_row: webdav_url_row,
        mua_webdav_url,
        mua_username,
        mua_auth,
        serve_here_toggle,
        forwarding_group,
        forward_all_to_input,
        forward_per_hour_input,
        forward_per_hour_row,
        forward_ceiling: Rc::new(Cell::new(None)),
        account_group,
        receive_toggle,
        send_toggle,
        scan_result_visible_toggle,
        autorespond_toggle,
        autorespond_message_input,
        mailbox_quota_row,
        mailbox_quota,
        submission_quota_row,
        submission_quota,
        over_quota_row,
        over_quota_notice,
        switches: Rc::new(Cell::new(None)),
        autorespond_on: Rc::new(Cell::new(None)),
        forward_all_read: Rc::new(Cell::new(ReadState::Pending)),
        forward_per_hour_read: Rc::new(Cell::new(ReadState::Pending)),
        autorespond_read: Rc::new(Cell::new(ReadState::Pending)),
    };
    paint_add_submit(&widgets);
    // Nothing a read decides is live before it lands: the enable toggle waits
    // for the first hydrate, the forward-all and automatic-reply controls for
    // their own reads (`wire_unbuilt` repaints them with the unbuilt reason).
    crate::possible::paint(
        &widgets.enabled_toggle,
        None,
        MailSettingsSnapshot::default().enable_toggle_possibility(),
    );
    paint_read_gated(&widgets);
    wire_machine(&page, widgets);

    page
}

/// Build one read-only MUA-instructions row: a title, a subtitle holding the
/// value, and a 1px marker carrying the field's test ID. Returns the row and
/// the value marker label so the caller can update it from the snapshot.
fn mua_field_row(title: &str, value: &str, id: &str) -> (adw::ActionRow, gtk::Label) {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(value)
        .build();
    let value_marker = gtk::Label::new(Some(value));
    value_marker.set_use_markup(false);
    value_marker.set_height_request(1);
    value_marker.set_overflow(gtk::Overflow::Hidden);
    set_test_id(&value_marker, id);
    row.add_suffix(&value_marker);
    (row, value_marker)
}

/// Connect the page to the shared `MailSettingsMachine`, hydrate on mount, and
/// wire every interaction (toggle, add-credential form, revoke). No-op (page
/// stays at static placeholders) when no client is available — e.g. the unit
/// test, which has no registered client.
fn wire_machine(page: &adw::PreferencesPage, widgets: MailPageWidgets) {
    let client = match crate::settings::get_client() {
        Some(c) => c,
        None => return wire_unbuilt(&widgets),
    };
    let machine = match crate::mail_glue::build_mail_settings_machine(&client) {
        Ok(m) => Arc::new(m),
        Err(e) => {
            tracing::error!("mail-settings: build machine failed: {e}");
            return wire_unbuilt(&widgets);
        }
    };

    // The Connected apps roster lists this machine's app passwords.
    crate::settings::set_mail_machine(&machine);

    let ctx = Rc::new(MailPageCtx {
        machine,
        nest: client.nest_rpc().clone(),
        rt: client.runtime_handle(),
        guard: Rc::new(Cell::new(false)),
        form_mode: Cell::new(FormMode::Enable),
        w: widgets,
    });

    // Hydrate on mount: load the `fauna.state.mail` entries and render the snapshot.
    hydrate_and_render(&ctx);
    hydrate_account(&ctx);

    // The Forwarding entries commit on Enter.
    {
        let c = Rc::clone(&ctx);
        ctx.w
            .forward_all_to_input
            .clone()
            .connect_activate(move |_| commit_forward_all_to(&c));
        let c = Rc::clone(&ctx);
        ctx.w
            .forward_per_hour_input
            .clone()
            .connect_activate(move |_| commit_forward_per_hour(&c));
    }

    // The receive / send / scan-result switches: a genuine flip writes that one switch and
    // repaints both from the nest's re-read (guarded against `render_account`'s
    // own `set_active`).
    {
        let c = Rc::clone(&ctx);
        ctx.w
            .receive_toggle
            .clone()
            .connect_active_notify(move |btn| {
                if c.guard.get() || c.w.switches.get().is_none() {
                    return;
                }
                commit_switches(&c, Some(btn.is_active()), None);
            });
        let c = Rc::clone(&ctx);
        ctx.w.send_toggle.clone().connect_active_notify(move |btn| {
            if c.guard.get() || c.w.switches.get().is_none() {
                return;
            }
            commit_switches(&c, None, Some(btn.is_active()));
        });
        let c = Rc::clone(&ctx);
        ctx.w
            .scan_result_visible_toggle
            .clone()
            .connect_active_notify(move |btn| {
                if c.guard.get() || c.w.switches.get().is_none() {
                    return;
                }
                commit_scan_result_visible(&c, btn.is_active());
            });
    }

    // The automatic reply: off deletes the rule; on (the toggle, or Enter on
    // the message) is the shared draft check first.
    {
        let c = Rc::clone(&ctx);
        ctx.w
            .autorespond_toggle
            .clone()
            .connect_active_notify(move |btn| {
                if c.guard.get() {
                    return;
                }
                if crate::possible::refused_at_press(&autorespond_answer(&c.w), &c.w.error_label) {
                    paint_autorespond_toggle(&c);
                    return;
                }
                if btn.is_active() {
                    commit_autorespond_message(&c);
                } else {
                    commit_autorespond(&c, None);
                }
            });
        let c = Rc::clone(&ctx);
        ctx.w
            .autorespond_message_input
            .clone()
            .connect_activate(move |_| commit_autorespond_message(&c));
    }

    // The status line reads the machine's LIVE status, not the copy the last
    // dispatch returned: the machine moves to `Syncing` / `RotationInProgress`
    // the moment a dispatch starts, and the snapshot only lands when it
    // returns — so painting at return alone would never say "syncing" while a
    // change still runs (`mail-settings.md` § Status indicator). Tick the paint
    // for as long as the page lives.
    {
        let ctx = Rc::clone(&ctx);
        let alive = ctx.w.status_row.downgrade();
        glib::timeout_add_local(Duration::from_millis(250), move || {
            if alive.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            paint_live_status(&ctx);
            glib::ControlFlow::Continue
        });
    }

    // Re-hydrate whenever the page is shown (navigated to). The settings sub-stack
    // is built once at app launch (`build_settings_view`) and only swaps the
    // visible child on navigation, so a mail-state change made *after* build —
    // notably the background non-admin first-setup auto-mint
    // (the post-claim serving-enablement step's mail provision, which mints on a separate machine) — is
    // invisible to this page's build-time snapshot until it re-fetches. Without
    // this the auto-minted credential (and its one-time generated password,
    // mail-credentials.md § Auto-enable) never surfaces in the session that minted
    // it. Mirrors the `connect_map` refresh-on-show in `logs.rs`.
    {
        let ctx = Rc::clone(&ctx);
        page.connect_map(move |_| {
            hydrate_and_render(&ctx);
            hydrate_account(&ctx);
        });
    }

    // Re-hydrate when the post-succession aftermath's mail burn settles: it
    // marks every pre-succession credential revoked on the account's mail
    // custody, through a machine of its own, so a page already on screen would
    // keep painting them live until shown again
    // (`crate::settings::set_mail_burn_settled_handler`).
    {
        let ctx = Rc::clone(&ctx);
        crate::settings::set_mail_burn_settled_handler(Rc::new(move || hydrate_and_render(&ctx)));
    }

    // Re-hydrate at the account-store edge when the mount's read never
    // resolved: a store still assembling refused it not-ready, which would
    // leave the enable toggle and the rail's mail rows waiting until the page
    // is shown again (`crate::settings::account_store_ready`).
    {
        let ctx = Rc::clone(&ctx);
        crate::settings::set_mail_store_ready_handler(Rc::new(move || hydrate_and_render(&ctx)));
    }

    // Enable toggle: ON from disabled → open the form in Enable mode. OFF →
    // confirm via a destructive dialog, then `DisableMail` (mail-settings.md
    // § Disable mail: revoke every credential + clear the MSEK). The toggle is
    // snapped back ON immediately so it never shows a lying "off" before the
    // user confirms; the dialog is the real decision point. On confirm the
    // `DisableMail` re-render lands the toggle off; on cancel it stays on.
    {
        let ctx = Rc::clone(&ctx);
        let toggle = ctx.w.enabled_toggle.clone();
        toggle.connect_active_notify(move |btn| {
            if ctx.guard.get() {
                return; // Programmatic sync from render(); not a user action.
            }
            // The flip asks the answer the toggle paints from: before the
            // first hydrate (or on a box that cannot serve mail) it is
            // refused with its reason and the switch snaps back — the enable
            // form never opens on the never-read "off".
            let answer = ctx.machine.snapshot().enable_toggle_possibility();
            if crate::possible::refused_at_press(&answer, &ctx.w.error_label) {
                ctx.guard.set(true);
                btn.set_active(!btn.is_active());
                ctx.guard.set(false);
                return;
            }
            if btn.is_active() {
                open_form(&ctx, FormMode::Enable);
            } else {
                // Restore the on-state without re-firing this handler; the
                // dialog decides whether mail actually gets disabled.
                ctx.guard.set(true);
                btn.set_active(true);
                ctx.guard.set(false);
                open_disable_confirm(&ctx);
            }
        });
    }

    // Add-credential button → open the form in Add mode.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.credentials.add_btn.clone().connect_clicked(move |_| {
            open_form(&ctx, FormMode::Add);
        });
    }

    // Local IMAP/CalDAV-serving toggle → SetServingEnabled for this actor.
    // Guarded against the programmatic set_active in render() (same guard the
    // enabled-toggle uses); a genuine user flip dispatches the caller-scoped
    // set_mail_serving_enabled and re-renders from the resulting snapshot.
    {
        let ctx = Rc::clone(&ctx);
        let toggle = ctx.w.serve_here_toggle.clone();
        toggle.connect_active_notify(move |btn| {
            if ctx.guard.get() {
                return; // Programmatic sync from render(); not a user action.
            }
            dispatch_action(
                &ctx,
                MailSettingsAction::SetServingEnabled {
                    enabled: btn.is_active(),
                },
            );
        });
    }

    // Type selector → checked = PLAIN (reveal the password fields),
    // unchecked = OAUTHBEARER (hide them). Revealing PLAIN (re)applies the
    // auto-generate state so the password field is pre-filled with a generated
    // secret when the toggle is on (its default).
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.type_selector.clone().connect_toggled(move |btn| {
            ctx.w.plain_box.set_visible(btn.is_active());
            if btn.is_active() {
                apply_autogen_state(&ctx.w);
            }
            paint_add_submit(&ctx.w);
        });
    }

    // The submit paints from the shared draft answer as the password is typed
    // (or generated): `add_credential_submit_possibility`.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w
            .password_input
            .clone()
            .connect_changed(move |_| paint_add_submit(&ctx.w));
    }

    // Auto-generate toggle → on: mint + show a read-only generated secret; off:
    // clear + enable manual entry + show the weak-password warning.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.autogenerate_toggle.clone().connect_toggled(move |_| {
            apply_autogen_state(&ctx.w);
        });
    }

    // Password show/hide toggle.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w
            .password_show_toggle
            .clone()
            .connect_toggled(move |btn| {
                ctx.w.password_input.set_visibility(btn.is_active());
                btn.set_label(if btn.is_active() { SM::HIDE } else { SM::SHOW });
            });
    }

    // Password strength readout (advisory; never gates submission).
    {
        let strength = ctx.w.password_strength.clone();
        let autogenerate = ctx.w.autogenerate_toggle.clone();
        ctx.w.password_input.clone().connect_changed(move |entry| {
            // The meter reads a TYPED password only (ui.yaml: hidden while
            // auto-generate is on): a generated one is always strong and
            // never typed, so it shows no reading.
            let text = if autogenerate.is_active() {
                String::new()
            } else {
                fauna_client_mail_settings::password_gen::password_strength_label(&entry.text())
                    .map(|lt| lt.resolve(crate::i18n::strings::lookup))
                    .unwrap_or_default()
            };
            strength.set_visible(!text.is_empty());
            strength.set_text(&text);
        });
    }

    // Submit → EnableMail / AddCredential.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.submit_btn.clone().connect_clicked(move |_| {
            submit_form(&ctx);
        });
    }

    // Cancel → hide the form, re-render (snaps the toggle back if needed).
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.cancel_btn.clone().connect_clicked(move |_| {
            ctx.w.form_group.set_visible(false);
            hydrate_and_render(&ctx);
        });
    }

    // Token copy.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.token_copy_btn.clone().connect_clicked(move |btn| {
            let token = ctx.w.token_display.text().to_string();
            if !token.is_empty() {
                crate::clipboard::copy_text(&token);
                btn.set_label(SM::COPIED);
                let btn_weak = btn.downgrade();
                glib::timeout_add_local_once(Duration::from_secs(2), move || {
                    if let Some(b) = btn_weak.upgrade() {
                        b.set_label(SM::COPY_TOKEN);
                    }
                });
            }
        });
    }

    // Rotate-keys button → open the rotate-keys confirm form.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.rotate_keys_btn.clone().connect_clicked(move |_| {
            // The answer the button painted from, asked again; a refusal says
            // why on `error-message` (rules 6 and 7).
            let answer = rotate_answer(&ctx.w, &ctx.machine.snapshot());
            match crate::possible::reason_text(&answer) {
                Some(reason) => super::render_error_label(&ctx.w.error_label, Some(&reason)),
                None => open_rotate_form(&ctx),
            }
        });
    }

    // Rotate confirm → StartRotation with the checked (compromised) credentials.
    //
    // The form stays open, its controls disabled and its progress line painted,
    // until the rotation's own dispatch returns (`mail-settings.md` § Element
    // visibility: the progress indicator shows "during multi-step rotation").
    // Closing it on dispatch left nothing on screen while the rotation ran.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.rotate_confirm_btn.clone().connect_clicked(move |_| {
            // The confirm asks the same answer as the button that opened it; a
            // pending rotation is resumed from its banner, not confirmed again.
            let answer = rotate_answer(&ctx.w, &ctx.machine.snapshot());
            if let Some(reason) = crate::possible::reason_text(&answer) {
                super::render_error_label(&ctx.w.error_label, Some(&reason));
                return;
            }
            let excluded: Vec<String> = ctx
                .w
                .rotate_exclude_checks
                .borrow()
                .iter()
                .filter(|(_, cb)| cb.is_active())
                .map(|(id, _)| id.clone())
                .collect();
            let snap = ctx.machine.snapshot();
            ctx.w.rotation_in_flight.set(Some(
                fauna_client_mail_settings::state::rotation_rewrap_count(&snap, &excluded),
            ));
            paint_rotate_form(&ctx.w, &snap);
            paint_rotate_button(&ctx.w, &snap);
            let machine = Arc::clone(&ctx.machine);
            let ctx_render = Rc::clone(&ctx);
            spawn_with_snapshot(
                &ctx.rt,
                move || async move {
                    let _ = machine
                        .dispatch(MailSettingsAction::StartRotation {
                            excluded_credentials: excluded,
                        })
                        .await;
                    machine.snapshot()
                },
                move |snap| {
                    // Only the rotation's own return closes the form: a hydrate
                    // landing mid-rotation re-renders without closing it.
                    ctx_render.w.rotation_in_flight.set(None);
                    ctx_render.w.rotate_form_group.set_visible(false);
                    render(&ctx_render, &snap);
                },
            );
        });
    }

    // Rotate cancel → hide the form, re-render.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.rotate_cancel_btn.clone().connect_clicked(move |_| {
            ctx.w.rotate_form_group.set_visible(false);
            hydrate_and_render(&ctx);
        });
    }

    // Pending-rotation banner: Resume → ResumeRotation.
    {
        let ctx = Rc::clone(&ctx);
        ctx.w.resume_btn.clone().connect_clicked(move |_| {
            dispatch_action(&ctx, MailSettingsAction::ResumeRotation);
        });
    }
}

/// Open the rotate-keys confirm form, rebuilding the exclude-list checkboxes
/// from the current snapshot's credentials. Checking a box marks that
/// credential compromised → it is dropped from the rotation (loses access).
fn open_rotate_form(ctx: &Rc<MailPageCtx>) {
    let w = &ctx.w;
    if w.rotation_in_flight.get().is_some() {
        // The form is already open, holding the running rotation's progress.
        return;
    }
    // Rebuild the exclude checkbox list from the current credentials.
    {
        let mut checks = w.rotate_exclude_checks.borrow_mut();
        for (_, cb) in checks.drain(..) {
            w.rotate_exclude_box.remove(&cb);
        }
        for cred in ctx.machine.snapshot().credentials {
            let cb = gtk::CheckButton::with_label(&cred.display_name);
            // One id per password (flat-indexed in the credentials' order): the
            // element a test ticks to mark that password compromised.
            set_test_id(&cb, ids::MAIL_ROTATE_KEYS_EXCLUDE_ITEM);
            w.rotate_exclude_box.append(&cb);
            checks.push((cred.credential_id.clone(), cb));
        }
    }
    w.rotate_progress.set_text("");
    super::render_error_label(&w.error_label, None);
    w.rotate_form_group.set_visible(true);
}

/// Paint the rotate form's progress line and controls: the shared rotation
/// label while a rotation runs — this page's own, held open from confirm until
/// its dispatch returns, or one the snapshot reports — with confirm and cancel
/// disabled while this page's own rotation is in flight.
fn paint_rotate_form(w: &MailPageWidgets, snap: &MailSettingsSnapshot) {
    paint_rotate_controls(
        &w.rotate_progress,
        &w.rotate_confirm_btn,
        &w.rotate_cancel_btn,
        &snap.status,
        w.rotation_in_flight.get(),
    );
    // The confirm paints from the same answer as the rotate button.
    crate::possible::paint(&w.rotate_confirm_btn, None, rotate_answer(w, snap));
}

/// `mail-settings-rotate-keys-button`'s and the rotate confirm's answer: the
/// shared `MailSettingsSnapshot::rotate_keys_possibility`, in flight while
/// this page's own rotation runs or the snapshot reports one running
/// (`mail-settings.md` § Errors & edge cases, *The in-page predicates*).
fn rotate_answer(w: &MailPageWidgets, snap: &MailSettingsSnapshot) -> Possibility {
    let in_flight = w.rotation_in_flight.get().is_some()
        || matches!(snap.status, SettingsStatus::RotationInProgress { .. });
    snap.rotate_keys_possibility(in_flight)
}

/// Paint the rotate button from its answer, the reason on its tooltip; it is
/// shown only with at least one credential (its row rides the credential
/// section's answer).
fn paint_rotate_button(w: &MailPageWidgets, snap: &MailSettingsSnapshot) {
    crate::possible::paint(&w.rotate_keys_btn, None, rotate_answer(w, snap));
    w.rotate_keys_btn.set_visible(!snap.credentials.is_empty());
}

fn paint_rotate_controls(
    progress: &gtk::Label,
    confirm: &gtk::Button,
    cancel: &gtk::Button,
    status: &SettingsStatus,
    in_flight: Option<u64>,
) {
    progress.set_text(&rotate_progress_text(status, in_flight));
    confirm.set_sensitive(in_flight.is_none());
    cancel.set_sensitive(in_flight.is_none());
}

/// The `mail-rotate-keys-progress-indicator` text: the snapshot's own
/// `RotationInProgress` when it reports one; else, while this page's rotation
/// is in flight, the same label painted from the count it re-wraps (the page
/// holds the pre-rotation snapshot until the dispatch returns); else empty.
fn rotate_progress_text(status: &SettingsStatus, in_flight: Option<u64>) -> String {
    let status = match (status, in_flight) {
        (SettingsStatus::RotationInProgress { .. }, _) => status.clone(),
        (_, Some(credentials_remaining)) => SettingsStatus::RotationInProgress {
            credentials_remaining,
        },
        _ => return String::new(),
    };
    fauna_client_mail_settings::settings_status_label(status, true)
        .resolve(crate::i18n::strings::lookup)
}

/// Open the add-credential form in `mode`, resetting it to the input state
/// (OAUTHBEARER default; no token shown yet).
fn open_form(ctx: &Rc<MailPageCtx>, mode: FormMode) {
    ctx.form_mode.set(mode);
    let w = &ctx.w;
    w.name_input.set_text(if mode == FormMode::Enable {
        "Default"
    } else {
        ""
    });
    w.type_selector.set_active(false);
    // Auto-generate defaults ON; the actual fill happens when PLAIN is revealed
    // (the type-selector handler calls apply_autogen_state). Reset the field +
    // warning here for a clean form.
    w.autogenerate_toggle.set_active(true);
    w.password_input.set_text("");
    w.password_input.set_editable(true);
    w.password_show_toggle.set_active(false);
    paint_add_submit(w);
    w.password_strength.set_text("");
    w.weak_password_warning.set_visible(false);
    w.plain_box.set_visible(false);
    w.token_box.set_visible(false);
    w.token_display.set_text("");
    w.form_input_box.set_visible(true);
    w.submit_btn.set_label(if mode == FormMode::Enable {
        SM::SUBMIT_ENABLE
    } else {
        SM::SUBMIT_ADD
    });
    w.cancel_btn.set_label(SM::CANCEL);
    // Clear any stale page error.
    super::render_error_label(&w.error_label, None);
    w.form_group.set_visible(true);
}

/// The credential kind the form's type selector stands on.
fn form_kind(w: &MailPageWidgets) -> CredentialKind {
    if w.type_selector.is_active() {
        CredentialKind::Plain
    } else {
        CredentialKind::OAuthBearer
    }
}

/// `mail-add-credential-submit-button`'s answer: the shared
/// `add_credential_submit_possibility` over the form's kind and password
/// (blocked on an empty PLAIN password). The display name is optional — an
/// empty one is sent as "Default", a dispatch default, never a gate.
fn add_submit_answer(w: &MailPageWidgets) -> Possibility {
    fauna_client_mail_settings::add_credential_submit_possibility(
        form_kind(w),
        &w.password_input.text(),
    )
}

fn paint_add_submit(w: &MailPageWidgets) {
    crate::possible::paint(&w.submit_btn, None, add_submit_answer(w));
}

/// Read the form, build the action (minting a one-time token for OAUTHBEARER),
/// dispatch it, then render the result — revealing the token on an OAUTHBEARER
/// success, or closing the form on a PLAIN success.
fn submit_form(ctx: &Rc<MailPageCtx>) {
    let w = &ctx.w;
    // The press asks the answer the submit was painted from, and refuses with
    // its reason on `error-message`; the draft stays as typed.
    if crate::form_gate::refuse(&add_submit_answer(w), &w.error_label) {
        return;
    }
    let mode = ctx.form_mode.get();
    let mut display_name = w.name_input.text().trim().to_string();
    if display_name.is_empty() {
        display_name = "Default".to_string();
    }
    let kind = form_kind(w);

    // Build the secret + (OAUTHBEARER) the human-copyable token string.
    let (secret, token_to_show): (SecretBytes, Option<String>) = match kind {
        CredentialKind::OAuthBearer => {
            let token =
                String::from(fauna_client_mail_settings::password_gen::generate_bridge_token());
            (SecretBytes::from(token.clone().into_bytes()), Some(token))
        }
        CredentialKind::Plain => {
            let pw = w.password_input.text().to_string();
            (SecretBytes::from(pw.into_bytes()), None)
        }
    };

    let action = match mode {
        FormMode::Enable => MailSettingsAction::EnableMail {
            display_name,
            kind,
            secret,
        },
        FormMode::Add => MailSettingsAction::AddCredential {
            display_name,
            kind,
            secret,
        },
    };

    // Optimistic in-flight status.
    w.status_marker.set_text(SM::STATUS_SYNCING);
    w.status_row.set_subtitle(SM::STATUS_SYNCING);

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
            if snap.error.is_none() {
                match token_to_show {
                    // OAUTHBEARER success: reveal the one-time token; keep the
                    // form open so the user can copy it. Relabel cancel → Done.
                    Some(token) => {
                        ctx_render.w.token_display.set_text(&token);
                        ctx_render.w.form_input_box.set_visible(false);
                        ctx_render.w.token_box.set_visible(true);
                        ctx_render.w.cancel_btn.set_label(SM::DONE);
                    }
                    // PLAIN success: nothing to show once; close the form.
                    None => ctx_render.w.form_group.set_visible(false),
                }
            }
            // On error, render() already surfaced snap.error; leave the form
            // open for retry.
        },
    );
}

/// Run `machine.hydrate()` on the tokio runtime (retrying while the WS socket
/// comes up after login), then render the snapshot on the GTK main thread.
fn hydrate_and_render(ctx: &Rc<MailPageCtx>) {
    let machine = Arc::clone(&ctx.machine);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            // The WS-RPC connection comes up shortly after login, but the embedded
            // settings page can mount first — the first `config.load` then fails
            // with RpcDisconnected. Retry a few times so the page hydrates as soon
            // as the socket is ready.
            let _ = machine.hydrate().await;
            machine.snapshot()
        },
        move |snap| render(&ctx_render, &snap),
    );
}

/// One nest-confirmed read of the page's per-account mail settings — the
/// Forwarding pair, the receive / send switches, the automatic reply and the
/// quotas. Each part is `None` when the op did not touch it, so committing one
/// field never repaints another's uncommitted draft; the first failure any part
/// carries lands on `error-message`.
struct AccountRead {
    forward_all_to: Option<Result<Option<String>, String>>,
    forward_per_hour:
        Option<Result<fauna_protocol::bridge_routing::GetForwardPerHourReply, String>>,
    switches: Option<Result<fauna_protocol::bridge_routing::GetMailSwitchesReply, String>>,
    autorespond: Option<Result<fauna_client_email::AutoRespond, String>>,
    quotas: Option<Result<fauna_protocol::bridge_routing::GetMailQuotasReply, String>>,
}

impl AccountRead {
    /// A read that touched nothing — the base each single-part op fills in.
    fn none() -> Self {
        Self {
            forward_all_to: None,
            forward_per_hour: None,
            switches: None,
            autorespond: None,
            quotas: None,
        }
    }
}

/// Read every per-account value the page shows (replay-safe pure reads) and
/// paint them.
fn hydrate_account(ctx: &Rc<MailPageCtx>) {
    let nest = Arc::clone(&ctx.nest);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            let email = fauna_client_email::EmailClient::new(Arc::clone(&nest));
            let client = MailAccountClient::new(nest);
            AccountRead {
                forward_all_to: Some(client.get_forward_all_to().await.map_err(|e| e.to_string())),
                forward_per_hour: Some(
                    client
                        .get_forward_per_hour()
                        .await
                        .map_err(|e| e.to_string()),
                ),
                switches: Some(client.get_mail_switches().await.map_err(|e| e.to_string())),
                autorespond: Some(email.autorespond_get().await.map_err(|e| e.to_string())),
                quotas: Some(client.get_mail_quotas().await.map_err(|e| e.to_string())),
            }
        },
        move |read| render_account(&ctx_render, read),
    );
}

/// Commit the forward-all address. The shared parser decides first: a refused
/// draft names its reason on `error-message` and sends nothing (the nest would
/// refuse it for the same reason — one rule, priority #2). Blank clears; the
/// field repaints from the nest's re-read.
fn commit_forward_all_to(ctx: &Rc<MailPageCtx>) {
    if crate::possible::refused_at_press(&forward_all_answer(&ctx.w), &ctx.w.error_label) {
        return;
    }
    let value = match fauna_client_mail_settings::parse_forward_all_to_draft(
        &ctx.w.forward_all_to_input.text(),
    ) {
        Ok(value) => value,
        Err(reason) => {
            let text = reason.resolve(crate::i18n::strings::lookup);
            super::render_error_label(&ctx.w.error_label, Some(&text));
            return;
        }
    };
    let nest = Arc::clone(&ctx.nest);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            AccountRead {
                forward_all_to: Some(
                    MailAccountClient::new(nest)
                        .set_forward_all_to_and_reload(value)
                        .await
                        .map_err(|e| e.to_string()),
                ),
                ..AccountRead::none()
            }
        },
        move |read| render_account(&ctx_render, read),
    );
}

/// Commit the hourly limit, bounded by the ceiling the nest returned. No
/// ceiling yet = the read has not resolved: nothing to bound the value by, so
/// the commit refuses with the read's answer (still loading, or failed to
/// load) — never silent (rules 5 and 7).
fn commit_forward_per_hour(ctx: &Rc<MailPageCtx>) {
    let Some(ceiling) = ctx.w.forward_ceiling.get() else {
        let reason = crate::possible::reason_text(&forward_per_hour_answer(&ctx.w));
        super::render_error_label(&ctx.w.error_label, reason.as_deref());
        return;
    };
    let value = match fauna_client_mail_settings::parse_forward_per_hour_draft(
        &ctx.w.forward_per_hour_input.text(),
        ceiling,
    ) {
        Ok(value) => value,
        Err(reason) => {
            let text = reason.resolve(crate::i18n::strings::lookup);
            super::render_error_label(&ctx.w.error_label, Some(&text));
            return;
        }
    };
    let nest = Arc::clone(&ctx.nest);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            AccountRead {
                forward_per_hour: Some(
                    MailAccountClient::new(nest)
                        .set_forward_per_hour_and_reload(value)
                        .await
                        .map_err(|e| e.to_string()),
                ),
                ..AccountRead::none()
            }
        },
        move |read| render_account(&ctx_render, read),
    );
}

/// Write one receive / send switch (`None` keeps the other's stored value),
/// then re-read both so the toggles reflect the **persisted** values.
fn commit_switches(
    ctx: &Rc<MailPageCtx>,
    receive_enabled: Option<bool>,
    send_enabled: Option<bool>,
) {
    let nest = Arc::clone(&ctx.nest);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            AccountRead {
                switches: Some(
                    MailAccountClient::new(nest)
                        .set_mail_switches_and_reload(receive_enabled, send_enabled)
                        .await
                        .map_err(|e| e.to_string()),
                ),
                ..AccountRead::none()
            }
        },
        move |read| render_account(&ctx_render, read),
    );
}

/// Write the scan-result-row switch, then re-read all three switches.
fn commit_scan_result_visible(ctx: &Rc<MailPageCtx>, scan_result_visible: bool) {
    let nest = Arc::clone(&ctx.nest);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            AccountRead {
                switches: Some(
                    MailAccountClient::new(nest)
                        .set_scan_result_visible_and_reload(scan_result_visible)
                        .await
                        .map_err(|e| e.to_string()),
                ),
                ..AccountRead::none()
            }
        },
        move |read| render_account(&ctx_render, read),
    );
}

/// Turn the automatic reply on with `message` (or change it), or off when
/// `None`, through the shared facade; then re-read the setting.
fn commit_autorespond(ctx: &Rc<MailPageCtx>, message: Option<String>) {
    let nest = Arc::clone(&ctx.nest);
    let ctx_render = Rc::clone(ctx);
    spawn_with_snapshot(
        &ctx.rt,
        move || async move {
            let email = fauna_client_email::EmailClient::new(nest);
            let written = match &message {
                Some(message) => email.autorespond_set(message).await,
                None => email.autorespond_clear().await,
            };
            let autorespond = match written {
                Ok(()) => email.autorespond_get().await.map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            AccountRead {
                autorespond: Some(autorespond),
                ..AccountRead::none()
            }
        },
        move |read| render_account(&ctx_render, read),
    );
}

/// The message's Enter, or the toggle flipped on: the shared draft check
/// decides first, a refused (blank) draft names its reason on `error-message`
/// and sends nothing.
fn commit_autorespond_message(ctx: &Rc<MailPageCtx>) {
    if crate::possible::refused_at_press(&autorespond_answer(&ctx.w), &ctx.w.error_label) {
        paint_autorespond_toggle(ctx);
        return;
    }
    match fauna_client_mail_settings::parse_autorespond_message_draft(
        &ctx.w.autorespond_message_input.text(),
    ) {
        Ok(message) => commit_autorespond(ctx, Some(message)),
        Err(reason) => {
            let text = reason.resolve(crate::i18n::strings::lookup);
            super::render_error_label(&ctx.w.error_label, Some(&text));
            // The toggle may have been flipped on without a message: snap it back.
            paint_autorespond_toggle(ctx);
        }
    }
}

/// `mail-settings-forward-all-to-input` and its commit: decided by the
/// forward-all read (tui's `MailState::forward_all_answer`).
fn forward_all_answer(w: &MailPageWidgets) -> Possibility {
    Possibility::from_read(w.forward_all_read.get())
}

/// `mail-settings-forward-per-hour-input` and its commit: wait for the read
/// that brings the ceiling bounding the value (tui's
/// `MailState::forward_per_hour_answer`); the ceiling is only ever set from a
/// read.
fn forward_per_hour_answer(w: &MailPageWidgets) -> Possibility {
    if w.forward_ceiling.get().is_some() {
        return Possibility::Possible;
    }
    Possibility::from_read(w.forward_per_hour_read.get())
}

/// `mail-settings-autorespond-toggle`, the message input and its commit:
/// decided by the automatic-reply read; a held reply is only ever set from a
/// read (tui's `MailState::autorespond_answer`).
fn autorespond_answer(w: &MailPageWidgets) -> Possibility {
    if w.autorespond_on.get().is_some() {
        return Possibility::Possible;
    }
    Possibility::from_read(w.autorespond_read.get())
}

/// Paint the controls whose own read decides them through the possibility
/// seam; the reason rides each control's tooltip and `reason` attr.
fn paint_read_gated(w: &MailPageWidgets) {
    crate::possible::paint(&w.forward_all_to_input, None, forward_all_answer(w));
    crate::possible::paint(&w.forward_per_hour_input, None, forward_per_hour_answer(w));
    let autorespond = autorespond_answer(w);
    crate::possible::paint(&w.autorespond_toggle, None, autorespond.clone());
    crate::possible::paint(&w.autorespond_message_input, None, autorespond);
}

/// Repaint the automatic-reply toggle from the last confirmed read.
fn paint_autorespond_toggle(ctx: &Rc<MailPageCtx>) {
    let w = &ctx.w;
    let on = w.autorespond_on.get().unwrap_or(false);
    ctx.guard.set(true);
    w.autorespond_toggle.set_active(on);
    ctx.guard.set(false);
    set_test_attr(
        &w.autorespond_toggle,
        "state",
        if on { "on" } else { "off" },
    );
}

/// Paint a per-account read: each confirmed part repaints its own control (and
/// the limit's explainer, which names the ceiling); a failure lands on
/// `error-message`, a success clears it. The switches repaint from the stored
/// confirmed value even on failure, so a refused flip snaps back.
fn render_account(ctx: &Rc<MailPageCtx>, read: AccountRead) {
    let w = &ctx.w;
    let mut error = None;
    if let Some(part) = &read.forward_all_to {
        w.forward_all_read
            .set(w.forward_all_read.get().after(part.is_ok()));
    }
    if let Some(part) = &read.forward_per_hour {
        w.forward_per_hour_read
            .set(w.forward_per_hour_read.get().after(part.is_ok()));
    }
    if let Some(part) = &read.autorespond {
        w.autorespond_read
            .set(w.autorespond_read.get().after(part.is_ok()));
    }
    match read.forward_all_to {
        Some(Ok(address)) => w
            .forward_all_to_input
            .set_text(&address.unwrap_or_default()),
        Some(Err(msg)) => error = Some(msg),
        None => {}
    }
    match read.forward_per_hour {
        Some(Ok(reply)) => {
            w.forward_ceiling.set(Some(reply.forward_per_hour_ceiling));
            w.forward_per_hour_input
                .set_text(&reply.forward_per_hour.to_string());
            w.forward_per_hour_row.set_subtitle(
                &fauna_client_mail_settings::forward_per_hour_hint(reply.forward_per_hour_ceiling)
                    .resolve(crate::i18n::strings::lookup),
            );
        }
        Some(Err(msg)) => error = error.or(Some(msg)),
        None => {}
    }
    match read.switches {
        Some(Ok(reply)) => w.switches.set(Some((
            reply.receive_enabled,
            reply.send_enabled,
            reply.scan_result_visible,
        ))),
        Some(Err(msg)) => error = error.or(Some(msg)),
        None => {}
    }
    if let Some((receive, send, scan_visible)) = w.switches.get() {
        ctx.guard.set(true);
        w.receive_toggle.set_active(receive);
        w.send_toggle.set_active(send);
        w.scan_result_visible_toggle.set_active(scan_visible);
        ctx.guard.set(false);
        w.receive_toggle.set_visible(true);
        w.send_toggle.set_visible(true);
        w.scan_result_visible_toggle.set_visible(true);
        set_test_attr(
            &w.receive_toggle,
            "state",
            if receive { "on" } else { "off" },
        );
        set_test_attr(&w.send_toggle, "state", if send { "on" } else { "off" });
        set_test_attr(
            &w.scan_result_visible_toggle,
            "state",
            if scan_visible { "on" } else { "off" },
        );
    }
    match read.autorespond {
        Some(Ok(autorespond)) => {
            // An off reply has no body; keep the user's draft rather than
            // blanking it, so turning the reply back on sends the last words.
            if autorespond.enabled {
                w.autorespond_message_input.set_text(&autorespond.message);
            }
            w.autorespond_on.set(Some(autorespond.enabled));
        }
        Some(Err(msg)) => error = error.or(Some(msg)),
        None => {}
    }
    paint_read_gated(w);
    if w.autorespond_on.get().is_some() {
        paint_autorespond_toggle(ctx);
    }
    match read.quotas {
        Some(Ok(quotas)) => {
            // Two readouts from the one read (`imap-server.md` § Composition
            // with submission quota): the mailbox helper words the storage /
            // message pair only, the submission helper the daily allowance.
            let text =
                fauna_client_mail_settings::mail_quota_text(&quotas, crate::i18n::strings::lookup);
            w.mailbox_quota.set_text(&text);
            w.mailbox_quota_row.set_subtitle(&text);
            w.mailbox_quota_row.set_visible(true);
            let text = fauna_client_mail_settings::mail_submission_quota_text(
                &quotas,
                crate::i18n::strings::lookup,
            );
            w.submission_quota.set_text(&text);
            w.submission_quota_row.set_subtitle(&text);
            w.submission_quota_row.set_visible(true);
            match fauna_client_mail_settings::mail_over_quota_notice(&quotas) {
                Some(notice) => {
                    let text = notice.resolve(crate::i18n::strings::lookup);
                    w.over_quota_notice.set_text(&text);
                    w.over_quota_row.set_subtitle(&text);
                    w.over_quota_row.set_visible(true);
                }
                None => w.over_quota_row.set_visible(false),
            }
        }
        Some(Err(msg)) => error = error.or(Some(msg)),
        None => {}
    }
    super::render_error_label(&w.error_label, error.as_deref());
}

/// Render a `MailSettingsSnapshot` into the page widgets. Runs on the GTK main
/// thread. The `guard` suppresses the `toggled` re-fire from setting the toggle
/// programmatically.
fn render(ctx: &Rc<MailPageCtx>, snap: &MailSettingsSnapshot) {
    let w = &ctx.w;

    // The guard suppresses the credential-form re-fire (the SwitchRow's
    // active-notify handler) from this programmatic `set_active` — for both the
    // enabled toggle and the serving toggle.
    ctx.guard.set(true);
    w.enabled_toggle.set_active(snap.enabled);
    w.serve_here_toggle.set_active(snap.serving_enabled);
    ctx.guard.set(false);
    // Carry both toggles' on/off for the e2e driver via the `state` attr (the
    // uniform read idiom: driver.get_attr(id, "state")). The enabled toggle
    // needs its own explicit marker (not just the fallback live-active read
    // below) so the e2e harness's `ensure_mail_enabled` phase-1 gate reads
    // "on"/"off" consistently with apple/windows, instead of the unmarked
    // SwitchRow fallback's "true"/"false".
    //
    // On a box that cannot enable mail (the shared machine's
    // `mail_unavailable_here`, read — never re-derived) a mailbox that is off
    // reads `unavailable`, its toggle is insensitive and the notice stands in
    // for the enable subtitle. A mailbox already on keeps its live toggle so it
    // can still be turned off.
    let unavailable = !snap.enabled && snap.mail_unavailable_here;
    set_test_attr(
        &w.enabled_toggle,
        "state",
        match (snap.enabled, unavailable) {
            (true, _) => "on",
            (false, true) => "unavailable",
            (false, false) => "off",
        },
    );
    // The toggle's answer is the shared one: blocked *still loading* before
    // the first hydrate, then blocked by the unavailable notice for a turn-on
    // on a box that cannot serve mail.
    crate::possible::paint(&w.enabled_toggle, None, snap.enable_toggle_possibility());
    w.enabled_toggle
        .set_subtitle(if unavailable { "" } else { SM::ENABLE_SUBTITLE });
    w.unavailable_row.set_visible(unavailable);
    set_test_attr(
        &w.serve_here_toggle,
        "state",
        if snap.serving_enabled { "on" } else { "off" },
    );

    // The status-indicator decision (Idle-gated-on-enabled / Syncing /
    // RotationInProgress → which `settings.mail.status_*` key) lives in shared Rust
    // `fauna_client_mail_settings::settings_status_label` — the same source of truth
    // web/apple/android consume — so linux delegates instead of hand-rolling the
    // match (which had also hard-coded the English, bypassing i18n).
    // mail-settings.md § the status indicator.
    let status_text =
        fauna_client_mail_settings::settings_status_label(snap.status.clone(), snap.enabled)
            .resolve(crate::i18n::strings::lookup);
    w.status_marker.set_text(&status_text);
    w.status_row.set_subtitle(&status_text);

    // Pending-rotation banner: shown when a previous rotation left a sentinel.
    w.banner_group.set_visible(snap.pending_rotation.is_some());

    paint_rotate_form(w, snap);

    super::render_error_label(&w.error_label, snap.error.as_deref());

    // The shared credential-management section (the Connected apps pointer,
    // add/rotate, the MUA details, serve-here) is painted from ONE answer, the
    // shared `MailSettingsSnapshot::credential_management_possibility()` over
    // the `credential_management_reachable` field — read, never re-derived
    // (§ Credential-management reachability: email OR CalDAV OR CardDAV OR
    // serving >=1 folder over WebDAV, so a DAV-only deployment with email off
    // still obtains and manages its one shared bridge password; `ui/README.md`
    // § Offer only what is possible, rule 6). See [`paint_credential_section`].
    paint_credential_section(&w.credentials, snap.credential_management_possibility());

    // Rotate: visible with ≥1 credential, blocked with its reason while a
    // rotation is pending or running (`mail-settings.md` § Architectural
    // rules 5: no second rotation racing the first) — the banner's Resume is
    // the way on; the shared machine refuses a second StartRotation too.
    paint_rotate_button(w, snap);

    // Forwarding is a mail feature, so it shows while mail is enabled (not for
    // a CalDAV-only mailbox).
    w.forwarding_group.set_visible(snap.enabled);
    w.account_group.set_visible(snap.enabled);

    // MUA connection details render whenever a mailbox is provisioned (email OR
    // CalDAV OR CardDAV OR WebDAV). Within the one `mail-settings-mua-instructions`
    // group, the IMAP/SMTP host/port rows describe the *email* protocol → gated on
    // `enabled`; the CalDAV server-URL rows describe the *calendar* protocol →
    // gated on `caldav_enabled` (caldav-server.md § Network exposure —
    // `mail.<domain>:443`, served independent of email); the WebDAV URL row
    // describes the *files* protocol → gated on `serves_webdav_set` (a single
    // full collection-root URL, no host/port split — no SRV autodiscovery exists
    // for WebDAV). Username + AUTH are shared by all (one credential AUTHs
    // IMAP+SMTP+CalDAV+CardDAV+WebDAV), so they show whenever the group does.
    // Values are set unconditionally; per-row visibility decides what the user
    // sees, and the group itself rides the section's answer.
    w.mua_imap_host_row.set_visible(snap.enabled);
    w.mua_imap_port_row.set_visible(snap.enabled);
    w.mua_smtp_host_row.set_visible(snap.enabled);
    w.mua_smtp_port_row.set_visible(snap.enabled);
    w.mua_caldav_host_row.set_visible(snap.caldav_enabled);
    w.mua_caldav_port_row.set_visible(snap.caldav_enabled);
    w.mua_webdav_url_row.set_visible(snap.serves_webdav_set);
    w.mua_imap_host.set_text(&snap.mua.imap_host);
    w.mua_imap_port.set_text(&snap.mua.imap_port.to_string());
    w.mua_smtp_host.set_text(&snap.mua.smtp_host);
    w.mua_smtp_port.set_text(&snap.mua.smtp_port.to_string());
    w.mua_caldav_host.set_text(&snap.mua.caldav_host);
    w.mua_caldav_port
        .set_text(&snap.mua.caldav_port.to_string());
    w.mua_webdav_url.set_text(&snap.mua.webdav_url);
    w.mua_username.set_text(&snap.mua.username_format);
    w.mua_auth.set_text(&snap.mua.auth_mechanism);
}

/// The page with no machine (no client, or its build failed): every press
/// says so on `error-message` with the shared unbuilt reason (`ui/README.md`
/// § Offer only what is possible, rule 7: never silent). The enabled toggle
/// is flipped back, so it never shows a state no machine wrote.
fn wire_unbuilt(w: &MailPageWidgets) {
    // No machine: nothing about mail can succeed until it is rebuilt, so the
    // read-decided controls carry that reason rather than "still loading".
    let unbuilt = fauna_client_mail_settings::mail_usable_unbuilt();
    crate::possible::paint(&w.enabled_toggle, None, unbuilt.clone());
    crate::possible::paint(&w.forward_all_to_input, None, unbuilt.clone());
    crate::possible::paint(&w.forward_per_hour_input, None, unbuilt.clone());
    crate::possible::paint(&w.autorespond_toggle, None, unbuilt.clone());
    crate::possible::paint(&w.autorespond_message_input, None, unbuilt);
    super::mail_gate::wire_unbuilt(
        &w.error_label,
        &[
            &w.credentials.add_btn,
            &w.resume_btn,
            &w.rotate_keys_btn,
            &w.submit_btn,
            &w.rotate_confirm_btn,
        ],
    );
    let reverting = Rc::new(Cell::new(false));
    for toggle in [&w.enabled_toggle, &w.serve_here_toggle] {
        let error_label = w.error_label.clone();
        let reverting = Rc::clone(&reverting);
        toggle.connect_active_notify(move |row| {
            if reverting.get() {
                return;
            }
            reverting.set(true);
            row.set_active(!row.is_active());
            reverting.set(false);
            super::mail_gate::refuse_unbuilt(&error_label);
        });
    }
}

/// Paint the credential-management section from its one shared answer
/// (`MailSettingsSnapshot::credential_management_possibility()`; tui's
/// `mail_elements` is the reference):
///
/// - absent (a box that can never serve mail, nothing else reaching the
///   credential) → no section at all;
/// - blocked (mail off, or the first read not resolved) → the section title
///   and Add password stay visible, the button disabled with the reason
///   beside it (rule 2) — the rest of the section exists only once a
///   credential can;
/// - possible → the whole section.
///
/// The Add password button is painted through the seam
/// (`crate::possible::paint`), never by hand.
fn paint_credential_section(c: &CredentialWidgets, answer: fauna_core::possibility::Possibility) {
    let shown = answer.is_shown();
    let possible = answer.is_possible();
    c.group.set_visible(shown);
    c.pointer.set_visible(possible);
    c.manage_group.set_visible(shown);
    c.rotate_row.set_visible(possible);
    c.mua_group.set_visible(possible);
    c.serve_here_group.set_visible(possible);
    crate::possible::paint(&c.add_btn, Some(&c.reason), answer);
}

/// Paint the status line and the rotate button from the machine's live
/// snapshot (the 250 ms tick in [`wire_machine`]). Writes only on change, so an
/// idle page does not churn the accessibility tree.
fn paint_live_status(ctx: &Rc<MailPageCtx>) {
    let w = &ctx.w;
    let snap = ctx.machine.snapshot();
    let text = fauna_client_mail_settings::settings_status_label(snap.status.clone(), snap.enabled)
        .resolve(crate::i18n::strings::lookup);
    if w.status_marker.text() != text {
        w.status_marker.set_text(&text);
        w.status_row.set_subtitle(&text);
    }
    let answer = rotate_answer(w, &snap);
    let tip = crate::possible::reason_text(&answer);
    if w.rotate_keys_btn.is_sensitive() != answer.is_possible()
        || w.rotate_keys_btn.tooltip_text().map(|t| t.to_string()) != tip
    {
        paint_rotate_button(w, &snap);
    }
}

/// Present the destructive "Disable mail?" confirmation. Confirm dispatches
/// `DisableMail` (bulk-revoke every credential + clear the MSEK, per
/// `mail-settings.md` § Disable mail); cancel is a no-op (the caller already
/// restored the toggle to on). The confirm button carries
/// `mail-settings-disable-confirm-button`; the dialog carries
/// `mail-settings-disable-confirm` for e2e discovery/scoping. Mirrors the
/// established destructive-confirm dialog shape (account delete, folder
/// delete) so the agent drives it via `tag_response_button`.
fn open_disable_confirm(ctx: &Rc<MailPageCtx>) {
    // No wire kind here: the offline gate declares `fauna.account.state.put` on the
    // ENTRY toggle instead (see `build_enabled_row`) — the entry-declares half
    // of the convention `crate::confirm_dialog` documents.
    let anchor = ctx.w.enabled_toggle.clone();
    let ctx = Rc::clone(ctx);
    crate::confirm_dialog::present_confirm(
        &anchor,
        crate::confirm_dialog::ConfirmSpec::new(
            SM::DISABLE_TITLE,
            crate::confirm_dialog::ConfirmBody::Text(SM::DISABLE_WARNING),
            "disable",
            SM::DISABLE_CONFIRM,
            SM::CANCEL,
        )
        .with_dialog_id(ids::MAIL_SETTINGS_DISABLE_CONFIRM)
        .with_confirm_id(ids::MAIL_SETTINGS_DISABLE_CONFIRM_BUTTON),
        move || dispatch_action(&ctx, MailSettingsAction::DisableMail),
    );
}

/// Dispatch a fire-and-render action (revoke; later resume/rotate) on the
/// tokio runtime, then render the resulting snapshot.
fn dispatch_action(ctx: &Rc<MailPageCtx>, action: MailSettingsAction) {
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

/// Advisory PLAIN-password strength word. Never gates submission.
/// Apply the auto-generate toggle's current state to the PLAIN password field.
///
/// ON (the default): mint a fresh ~143-bit secret via the shared
/// `resolve_autogenerated_password` (the settled-edge mint-once decision — see
/// its doc comment), fill the (masked) field, and make it read-only —
/// shown-once for the user to copy into their MUA (mail-credentials.md
/// § Auto-generated bridge password). OFF: clear it, enable manual entry, and
/// reveal the weak-password warning. Called when the PLAIN fields are revealed
/// (type-selector) and whenever the toggle flips — both settled edges, never
/// at submit, so the field always holds the exact value stored.
fn apply_autogen_state(w: &MailPageWidgets) {
    let resolved = fauna_client_mail_settings::password_gen::resolve_autogenerated_password(
        fauna_client_mail_settings::state::CredentialKind::Plain,
        w.autogenerate_toggle.is_active(),
    );
    if let Some(pw) = resolved {
        w.password_input.set_text(pw.as_str());
        w.password_input.set_editable(false);
        w.password_input.set_visibility(false);
        w.password_show_toggle.set_active(false);
        w.password_strength.set_text("");
        w.password_strength.set_visible(false);
        w.weak_password_warning.set_visible(false);
    } else {
        w.password_input.set_text("");
        w.password_input.set_editable(true);
        // Today the page has no nest-encrypted signal; user content rests sealed
        // on every nest, so the manual-entry warning always applies.
        w.weak_password_warning.set_visible(
            fauna_client_mail_settings::password_gen::warn_manual_password(false, true),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testid::find_by_test_id;

    use crate::testid::widget_names;

    /// A confirmed rotation paints its progress line from the moment it is
    /// confirmed, while the page still holds the pre-rotation (`Idle`)
    /// snapshot, and the snapshot's own `RotationInProgress` wins when it has
    /// one; with neither, the line is empty. Before the form held open, the line
    /// was a hard-coded English string no rotation was ever on screen for.
    #[test]
    fn a_rotation_in_flight_paints_the_shared_progress_label() {
        let label = |n: u64| {
            fauna_client_mail_settings::settings_status_label(
                SettingsStatus::RotationInProgress {
                    credentials_remaining: n,
                },
                true,
            )
            .resolve(crate::i18n::strings::lookup)
        };
        assert!(!label(2).is_empty());
        assert_eq!(
            rotate_progress_text(&SettingsStatus::Idle, Some(2)),
            label(2)
        );
        assert_eq!(
            rotate_progress_text(
                &SettingsStatus::RotationInProgress {
                    credentials_remaining: 1
                },
                Some(2)
            ),
            label(1)
        );
        assert_eq!(rotate_progress_text(&SettingsStatus::Idle, None), "");
    }

    /// Confirm holds the rotate form open with both controls disabled while the
    /// rotation runs; its return re-enables them.
    #[test]
    fn a_rotation_in_flight_disables_the_rotate_form_controls() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let confirm = gtk::Button::new();
            let cancel = gtk::Button::new();
            let progress = gtk::Label::new(None);
            let in_flight = Cell::new(Some(3u64));
            paint_rotate_controls(
                &progress,
                &confirm,
                &cancel,
                &SettingsStatus::Idle,
                in_flight.get(),
            );
            assert!(!confirm.is_sensitive() && !cancel.is_sensitive());
            assert!(!progress.text().is_empty());
            in_flight.set(None);
            paint_rotate_controls(
                &progress,
                &confirm,
                &cancel,
                &SettingsStatus::Idle,
                in_flight.get(),
            );
            assert!(confirm.is_sensitive() && cancel.is_sensitive());
            assert_eq!(progress.text(), "");
        });
    }

    /// The Mail page exposes every static ui.yaml ID for the `mail-settings`
    /// page plus the `mail-add-credential` form IDs (Slice 3). The indexed
    /// credential rows are not on this page (they render on Connected apps as
    /// `connected-apps-item*`). The form fields live in the tree regardless of the form group's
    /// initial (hidden) visibility.
    #[test]
    fn mail_page_exposes_static_ui_yaml_ids() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let page = build_mail_page();
            let names = widget_names(&page);
            for id in [
                "page-heading",
                "mail-settings-enabled-toggle",
                "mail-settings-status-indicator",
                "mail-settings-pending-rotation-banner",
                "mail-settings-pending-rotation-resume-button",
                "error-message",
                "mail-settings-add-credential-button",
                "mail-settings-rotate-keys-button",
                "mail-settings-keys-info",
                "mail-settings-serve-here-toggle",
                "mail-settings-receive-toggle",
                "mail-settings-send-toggle",
                "mail-settings-scan-result-visible-toggle",
                "mail-settings-autorespond-toggle",
                "mail-settings-autorespond-message-input",
                "mail-settings-mailbox-quota",
                "mail-settings-submission-quota",
                "mail-settings-over-quota-notice",
                "mail-settings-mua-instructions",
                "mail-settings-mua-imap-host",
                "mail-settings-mua-imap-port",
                "mail-settings-mua-smtp-host",
                "mail-settings-mua-smtp-port",
                "mail-settings-mua-caldav-host",
                "mail-settings-mua-caldav-port",
                "mail-settings-mua-webdav-url",
                "mail-settings-mua-username-format",
                "mail-settings-mua-auth-mechanism",
                // mail-add-credential form (Slice 3).
                "mail-add-credential-name-input",
                "mail-add-credential-type-selector",
                "mail-add-credential-autogenerate-toggle",
                "mail-add-credential-password-input",
                "mail-add-credential-password-show-toggle",
                "mail-add-credential-password-strength-meter",
                "mail-add-credential-weak-password-warning",
                "mail-add-credential-token-display",
                "mail-add-credential-token-copy-button",
                "mail-add-credential-submit-button",
                "mail-add-credential-cancel-button",
                // mail-rotate-keys-confirm form (Slice 4).
                "mail-rotate-keys-warning-text",
                "mail-rotate-keys-exclude-list",
                "mail-rotate-keys-confirm-button",
                "mail-rotate-keys-cancel-button",
                "mail-rotate-keys-progress-indicator",
            ] {
                assert!(
                    names.iter().any(|n| n == id),
                    "missing widget id {id:?}; have {names:?}",
                );
            }
        });
    }

    /// Regression (startup-log hygiene): the serve-here SwitchRow title is the
    /// plain-text i18n string `SERVE_HERE_LABEL`, which contains a literal `&`
    /// ("Serve my mail & calendar over IMAP/CalDAV on this nest"). `AdwPreferencesRow`
    /// defaults `use-markup=true`, so without disabling markup the bare `&` breaks
    /// Pango parsing (`Gtk-WARNING: Failed to set text … from markup`) and the title
    /// fails to render. The page must disable markup on that row.
    #[test]
    fn serve_here_toggle_disables_markup() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let page = build_mail_page();
            let row = find_by_test_id(&page, "mail-settings-serve-here-toggle")
                .and_then(|w| w.downcast::<adw::SwitchRow>().ok())
                .expect("serve-here SwitchRow present in the mail page");
            assert!(
                !row.uses_markup(),
                "serve-here row must disable Pango markup: i18n strings are plain text \
             and may contain '&'/'<'/'>' which break markup parsing",
            );
        });
    }

    /// Every control a read decides is painted blocked with a reason before
    /// any read lands — never live on a guess (`mail-settings.md` § Errors &
    /// edge cases, *Controls wait for their reads*). With no client the page
    /// has no machine, so the reason is the unbuilt one.
    #[test]
    fn read_decided_controls_are_blocked_before_their_reads() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let page = build_mail_page();
            for id in [
                "mail-settings-enabled-toggle",
                "mail-settings-forward-all-to-input",
                "mail-settings-forward-per-hour-input",
                "mail-settings-autorespond-toggle",
                "mail-settings-autorespond-message-input",
            ] {
                let widget = crate::testid::find_by_test_id(&page, id)
                    .unwrap_or_else(|| panic!("{id} missing"));
                assert!(!widget.is_sensitive(), "{id} live before its read");
                let reason = crate::testid::test_attr_text(&widget, "reason").unwrap_or_default();
                assert!(!reason.is_empty(), "{id} blocked without a reason");
            }
        });
    }
}
