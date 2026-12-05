//! Observable snapshot + action surface for the `mail-settings` page.
//!
//! `MailSettingsSnapshot` is what the per-app UI renders;
//! `MailSettingsAction` is what user clicks dispatch. The state
//! machine is the only writer of the snapshot; the UI is read-only.

use fauna_core::localized::LocalizedText;
use fauna_core::possibility::Possibility;
use fauna_core::secret::SecretBytes;
use serde::{Deserialize, Serialize};

/// Record a producer-side error for a reactive `error-message` banner: log it
/// once at `warn` **and** store it for the next render. Every mail-settings
/// sub-machine surfaces failures by reactively painting `snapshot().error` on
/// each observer tick, so the per-app views can't log it (they'd re-log on
/// every repaint — observability.md § Log on the *event*, not the *paint*).
/// Funnelling every `error` write through here logs once, at the transition
/// that sets it, and — being shared Rust running under each app's installed
/// `fauna-log` subscriber — covers the banner on all seven apps at once
/// (priority #2). The message is the same user-facing string the banner shows,
/// so it is redaction-safe (already displayed); mirrors
/// `fauna_onboarding_machine::state::State::set_error`.
pub(crate) fn set_snapshot_error(error: &mut Option<String>, message: String) {
    tracing::warn!(target: "fauna_mail_settings", "{message}");
    *error = Some(message);
}

/// The dispatch tail every `dispatch(action)` method in this crate hand-copied
/// byte for byte: run the action match, and on a failure record it on the
/// shared `error-message` banner (via [`set_snapshot_error`]) and reset status
/// to idle. Each call site still clears the prior error and builds its own
/// action match beforehand — those genuinely vary per page (the client-side-only
/// short-circuit in `export`/`import`, the extra `last_import` clear in
/// `lists::MailListMembersMachine`) (round 201 of the shared-Rust lift
/// sweep).
#[macro_export]
macro_rules! dispatch_capturing_error {
    ($self:ident, $Status:ident, $match_expr:expr) => {{
        let result = $match_expr;
        if let Err(ref e) = result {
            let mut snap = $self.inner.lock().expect("snapshot mutex");
            $crate::state::set_snapshot_error(&mut snap.error, e.to_string());
            snap.status = $Status::Idle;
        }
        result
    }};
}

/// What the per-app UI renders. Mirrors the per-page IDs in
/// `tests/e2e-unified/ui.yaml` § `mail-settings`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MailSettingsSnapshot {
    /// True iff **email** (SMTP submission + IMAP) is enabled for this actor
    /// (`MailConfig::is_mail_enabled` — keys on the `mail_enabled` flag, **not**
    /// merely on `msek.is_some()`). A DAV-only actor holds the shared MSEK but
    /// reads `enabled: false` here.
    pub enabled: bool,
    /// True iff the **deployment** serves CalDAV — `fauna.setup.status`'s
    /// `caldav_enabled`, the nest's mail fallback applied, hydrated in the
    /// same read as [`Self::mail_unavailable_here`] (unread ⇒ `false`; ruled
    /// 2026-10-26, retiring the per-account flag — `mail-credentials.md`
    /// § Trigger taxonomy, *The calendar-only credential*). Independent of
    /// [`Self::enabled`]: one shared MSEK + `default` credential serves both
    /// (`caldav-server.md` § Authentication — "no separate CalDAV
    /// credential"). Gates the MUA block's CalDAV connection rows, and with
    /// [`Self::carddav_enabled`] the DAV arm of
    /// [`Self::credential_management_reachable`].
    pub caldav_enabled: bool,
    /// True iff the **deployment** serves CardDAV — `fauna.setup.status`'s
    /// `carddav_enabled`; the contacts sibling of [`Self::caldav_enabled`].
    pub carddav_enabled: bool,
    /// True iff this actor serves **≥1 folder over WebDAV** — the per-actor
    /// WebDAV state (`webdav-server.md` § Independent enablement pt 1 + §
    /// Implementation status: "per-actor serve state — a 'serves ≥1 set'
    /// signal"). Nest-sourced, folded from `fauna.folders.list`
    /// (`FolderSummary::webdav_enabled`, which the nest only ever sets on an
    /// owned folder), **not** part of the synced `MailConfig`.
    ///
    /// Deliberately **not** the deployment-wide `webdav_enabled` toggle that
    /// `WebdavPolicyMachine` / `admin-files-webdav-enabled-toggle` read: that
    /// flag defaults **ON** for a real-domain box ("harmless-on — nothing is
    /// served until a set is flagged"), so gating the credential section on it
    /// would render credential management for every actor on every box,
    /// including actors with no mailbox at all — exactly what the CalDAV-only
    /// gating exists to prevent. It is also `Admin`-only to read
    /// (`fauna.bridges.get_mail_config`), and this is a `User`-class page.
    ///
    /// Joins [`Self::credential_management_reachable`] and gates the MUA block's
    /// `mail-settings-mua-webdav-url` row: a WebDAV URL is only mountable once
    /// the actor actually serves a set (an unserved actor's collection root is
    /// empty), so the row appears with the first served set.
    pub serves_webdav_set: bool,
    /// The **credential-management reachability predicate**, computed once in
    /// shared Rust (priority #2/#4) instead of re-derived by each of the 7
    /// apps: `enabled || a live credential exists || serves_webdav_set ||
    /// ((caldav_enabled || carddav_enabled) && !deployment mail enabled)` —
    /// the live-credential arm because turning mail off keeps the
    /// credentials, and a credential the user holds stays revocable and
    /// rotatable; the DAV arm because on a deployment serving calendar or
    /// contacts without mail, Add credential is a bare account's only way to
    /// its first (`mail-settings.md` § Credential-management
    /// reachability). Drives the credential-management section (keys
    /// explainer, credentials list, add / reveal / rotate), the serve-here
    /// toggle, and the MUA-instructions block — every surface that exists
    /// because the actor has, or needs, the one shared MSEK + `default` bridge
    /// credential that AUTHs IMAP + SMTP + CalDAV + CardDAV + WebDAV.
    ///
    /// Named for `webdav-server.md` § Independent enablement pt 1
    /// ("Credential-management reachability predicate extends to
    /// `|| webdav_enabled`"); `mail-settings.md` § CalDAV-only mailbox calls the
    /// same predicate "mailbox provisioned". The per-protocol *connection-detail*
    /// rows inside the MUA block stay individually gated (IMAP/SMTP on
    /// [`Self::enabled`], CalDAV on [`Self::caldav_enabled`], WebDAV on
    /// [`Self::serves_webdav_set`]) — only the block itself rides this predicate.
    pub credential_management_reachable: bool,
    /// Whether *this* nest serves the user's mailbox over IMAP/CalDAV to
    /// external MUAs (the per-actor `actor_mail_serving` nest flag; default
    /// **on** / absent ⇒ on). User-set, caller-scoped — see
    /// `docs/goal/architecture/nest/deployment-home-with-public-relay.md`
    /// § MUA reach. Read from the nest on [`hydrate`], flipped by
    /// [`MailSettingsAction::SetServingEnabled`]. Orthogonal to `enabled`
    /// (which is the user's own mailbox/keys) — turning this off never gates
    /// the user's own in-client mail/Events reads, only where the *MDA*
    /// serves external IMAP/CalDAV clients.
    ///
    /// [`hydrate`]: crate::MailSettingsMachine::hydrate
    pub serving_enabled: bool,
    /// The box cannot enable mail — a public box whose deployment wired no
    /// content scanners (`ui/mail-settings.md` § Layout & flow). The toggle
    /// renders disabled (`state` reads `unavailable`) under
    /// `mail-settings-unavailable-notice`, and the machine refuses
    /// [`MailSettingsAction::EnableMail`] while it holds. Computed once, on
    /// [`hydrate`], from `fauna.setup.status` through
    /// `SetupStatusReply::mail_unavailable_here` — apps read the field, never
    /// re-derive it. Best-effort: a failed read leaves `false` and the nest's
    /// own refusal stands behind it.
    ///
    /// [`hydrate`]: crate::MailSettingsMachine::hydrate
    #[cfg_attr(feature = "uniffi", uniffi(default = false))]
    pub mail_unavailable_here: bool,
    /// The first [`hydrate`] has resolved: [`Self::enabled`] and
    /// [`Self::mail_unavailable_here`] are the nest's answer, not the
    /// never-read defaults. A failed hydrate leaves it `false` (its error rides
    /// [`Self::error`]). Folded by [`Self::mail_usable`] — `ui/README.md`
    /// § Offer only what is possible, rule 5: unknown is not possible.
    ///
    /// [`hydrate`]: crate::MailSettingsMachine::hydrate
    #[serde(default)]
    #[cfg_attr(feature = "uniffi", uniffi(default = false))]
    pub read: bool,
    /// One entry per `MailConfig::credentials`. Order matches
    /// `MailConfig::credentials` so the per-app UI can use
    /// `connected-apps-item[N]` indexing without
    /// re-sorting.
    pub credentials: Vec<MailCredentialSummary>,
    /// Set when a rotation is mid-flight (sentinel persisted in
    /// `MailConfig::pending_rotation`); drives the "resume?"
    /// banner the per-app UI surfaces.
    pub pending_rotation: Option<PendingRotationStatus>,
    /// Hostnames + ports + AUTH guidance the MUA-instructions
    /// component renders. Provided at construction by the per-app
    /// glue layer (the values come from the nest's deployment
    /// config).
    pub mua: MuaInstructions,
    /// Drives the `mail-settings-status-indicator` element.
    pub status: SettingsStatus,
    /// Drives the `error-message` element; cleared on the next
    /// successful dispatch.
    pub error: Option<String>,
}

/// The never-enabled shape — what [`MailSettingsMachine::new`] seeds before the
/// first `hydrate`, and the base every fixture should build on with
/// `..Default::default()`.
///
/// Hand-written rather than derived because two fields are **catalog-aligned,
/// not zero-valued**: `serving_enabled` defaults *on* (the nest's
/// `actor_mail_serving` default is on / absent ⇒ on), and [`MuaInstructions`]
/// carries the 993/465/443 implicit-TLS ports. A `derive(Default)` would
/// silently invert the serving default.
///
/// Exists so that a snapshot field added later doesn't collide across every
/// branch that hand-lists the struct: struct-update fixtures grow cleanly where
/// exhaustive ones conflict on the grown axis.
impl MailSettingsSnapshot {
    /// Whether mail is usable for this account **now** — the one predicate
    /// every mail sub-page (aliases, spam, export, import, lists, list members)
    /// and its settings rail row is gated on at its entry
    /// (`docs/goal/ui/mail-settings.md` § Errors & edge cases, the mail-usable
    /// gate; `ui/README.md` § Offer only what is possible, rules 2, 4 and 6).
    ///
    /// - this box can never enable mail ([`Self::mail_unavailable_here`]) →
    ///   [`Possibility::Absent`]: no step on this app makes it true;
    /// - the first read has not resolved ([`Self::read`]) → blocked, waiting
    ///   (rule 5);
    /// - mail is off ([`Self::enabled`]) → blocked, naming the one step that
    ///   unblocks it: the Mail & Calendar page's toggle (rule 3);
    /// - otherwise possible.
    ///
    /// The unavailable arm is checked first: a read that resolved with the box
    /// unable to serve mail must never offer the person a toggle that cannot
    /// succeed.
    pub fn mail_usable(&self) -> Possibility {
        if self.mail_unavailable_here {
            return Possibility::Absent;
        }
        if !self.read {
            return Possibility::blocked(LocalizedText::key("mail_settings.usable_reading"));
        }
        if !self.enabled {
            return Possibility::blocked(LocalizedText::key("mail_settings.usable_needs_mail_on"));
        }
        Possibility::Possible
    }

    /// `mail-settings-enabled-toggle`'s answer (`docs/goal/ui/mail-settings.md`
    /// § Errors & edge cases; `ui/README.md` § Offer only what is possible,
    /// rules 5 and 6): blocked "still loading" until the first read resolves
    /// — a pre-read "off" is the never-read default, and turning it on would
    /// open the enable form on a guess; then, mail off on a box that cannot
    /// enable it, blocked by the unavailable notice painted beside it; a
    /// mailbox already on keeps its toggle, so the person can turn it off.
    pub fn enable_toggle_possibility(&self) -> Possibility {
        if !self.read {
            return Possibility::from_read(fauna_core::possibility::ReadState::Pending);
        }
        if !self.enabled && self.mail_unavailable_here {
            return Possibility::blocked(LocalizedText::key("mail_settings.unavailable_notice"));
        }
        Possibility::Possible
    }

    /// `mail-settings-rotate-keys-button`'s answer (`mail-settings.md`
    /// § Architectural rules 5 — no second rotation racing the first): blocked
    /// with `mail_settings.rotate_pending` while a rotation waits to be
    /// resumed (the banner's Resume is the way on), and *still saving* while
    /// this app's own rotation is running (`in_flight`); possible otherwise.
    /// The rotate confirm asks it too.
    pub fn rotate_keys_possibility(&self, in_flight: bool) -> Possibility {
        if in_flight {
            return Possibility::blocked(LocalizedText::key("common.in_flight"));
        }
        if self.pending_rotation.is_some() {
            return Possibility::blocked(LocalizedText::key("mail_settings.rotate_pending"));
        }
        Possibility::Possible
    }

    /// Whether the credential-management section's affordances — add
    /// password, rotate keys, the serve-here toggle — can be offered **now**
    /// (`docs/goal/ui/mail-settings.md` § Credential-management reachability;
    /// `ui/README.md` § Offer only what is possible, rules 2, 5 and 6). The
    /// answer over [`Self::credential_management_reachable`], which stays the
    /// one disjunction every app reads:
    ///
    /// - reachable → possible;
    /// - this box can never serve mail ([`Self::mail_unavailable_here`]) and
    ///   nothing else reaches the credential → [`Possibility::Absent`];
    /// - the first read has not resolved → blocked, waiting (rule 5);
    /// - otherwise mail is off → blocked with
    ///   `mail_settings.credentials_need_mail_on`, naming the enable toggle on
    ///   the same page as the one step (rule 3).
    pub fn credential_management_possibility(&self) -> Possibility {
        if self.credential_management_reachable {
            return Possibility::Possible;
        }
        if self.mail_unavailable_here {
            return Possibility::Absent;
        }
        if !self.read {
            return Possibility::blocked(LocalizedText::key("mail_settings.usable_reading"));
        }
        Possibility::blocked(LocalizedText::key("mail_settings.credentials_need_mail_on"))
    }
}

/// [`MailSettingsSnapshot::enable_toggle_possibility`] over FFI (the
/// [`mail_settings_mail_usable`] shape): `mail-settings-enabled-toggle`'s
/// answer for the app families whose records carry no methods.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mail_settings_enable_toggle_possibility(snapshot: MailSettingsSnapshot) -> Possibility {
    snapshot.enable_toggle_possibility()
}

/// [`MailSettingsSnapshot::credential_management_possibility`] over FFI (the
/// [`mail_settings_mail_usable`] shape).
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mail_settings_credential_management_possibility(
    snapshot: MailSettingsSnapshot,
) -> Possibility {
    snapshot.credential_management_possibility()
}

/// [`MailSettingsSnapshot::rotate_keys_possibility`] over FFI (the
/// [`mail_settings_mail_usable`] shape): `mail-settings-rotate-keys-button`'s
/// and the rotate confirm's answer for the app families whose records carry
/// no methods; `in_flight` is this app's own rotation running.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mail_settings_rotate_keys_possibility(
    snapshot: MailSettingsSnapshot,
    in_flight: bool,
) -> Possibility {
    snapshot.rotate_keys_possibility(in_flight)
}

/// `mail-add-credential-submit-button`'s draft answer (`docs/goal/ui/README.md`
/// § Offer only what is possible, rules 4 and 6; `mail-credentials.md`): a
/// PLAIN credential is minted with exactly the password the form shows, so
/// an empty one is blocked with `settings.mail.password_required`; an
/// OAUTHBEARER credential's token is minted by the nest and needs no draft.
/// The display name is not part of the answer: it is optional
/// (`mail-credentials.md` § the credential row — "user-supplied"), and an
/// empty one derives the id `credential` (`derive_credential_id`), so no app
/// blocks the submit on it. The submit asks it first and refuses with the
/// same reason.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn add_credential_submit_possibility(kind: CredentialKind, password: &str) -> Possibility {
    if kind == CredentialKind::Plain && password.is_empty() {
        return Possibility::blocked(LocalizedText::key("settings.mail.password_required"));
    }
    Possibility::Possible
}

/// [`MailSettingsSnapshot::mail_usable`] over FFI: a UniFFI record carries no
/// methods, so the six app families read the predicate through this one
/// function (the [`settings_status_label`] shape).
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mail_settings_mail_usable(snapshot: MailSettingsSnapshot) -> Possibility {
    snapshot.mail_usable()
}

/// [`MailSettingsSnapshot::mail_usable`] for an app holding no mail machine at
/// all — its build failed (an undecodable secret), so nothing about mail can
/// succeed on this device until it is rebuilt. Blocked, never absent: signing
/// in again rebuilds the machine (`ui/README.md` § Offer only what is
/// possible, rule 7 — a build failure is never left as silent controls).
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mail_usable_unbuilt() -> Possibility {
    Possibility::blocked(LocalizedText::key("mail_settings.usable_unbuilt"))
}

/// [`MailSettingsSnapshot::mail_usable`] for an app that has not built its mail
/// machine YET — the build is under way (an app whose nest connection is
/// asynchronous, the apple apps' `APIClient.mailSettingsMachine()`), so nothing
/// has been read: the never-read default's answer, blocked while waiting
/// (`ui/README.md` § Offer only what is possible, rule 5). Exported so such an
/// app paints that answer instead of spelling the reason itself.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mail_usable_unread() -> Possibility {
    MailSettingsSnapshot::default().mail_usable()
}

impl Default for MailSettingsSnapshot {
    fn default() -> Self {
        Self {
            enabled: false,
            caldav_enabled: false,
            carddav_enabled: false,
            // Nest-sourced (`fauna.folders.list`); refreshed on the first
            // `hydrate`, like `serving_enabled`.
            serves_webdav_set: false,
            credential_management_reachable: false,
            // Default on / absent ⇒ on (the nest's `actor_mail_serving`
            // default). Refreshed from the nest on the first `hydrate`.
            serving_enabled: true,
            // Nest-sourced (`fauna.setup.status`); refreshed on the first
            // `hydrate`.
            mail_unavailable_here: false,
            read: false,
            credentials: Vec::new(),
            pending_rotation: None,
            mua: MuaInstructions::placeholder(),
            status: SettingsStatus::Idle,
            error: None,
        }
    }
}

/// One app-password row on the Connected apps roster. The
/// secret is never surfaced in the snapshot — only the mail custody
/// (sealed under BackupKey) holds it.
///
/// Named `MailCredentialSummary` (not `CredentialSummary`) because the
/// FFI surface already exposes `fauna_client_dns::CredentialSummary`,
/// and UniFFI requires library-wide unique idents.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MailCredentialSummary {
    pub credential_id: String,
    pub display_name: String,
    pub kind: CredentialKind,
    pub created_at: u64,
    /// The concrete MUA username for this credential with `{credential_id}`,
    /// `{domain}`, and the `default`→bare rule already resolved — only
    /// `{handle}` remains, substituted by the per-app renderer via
    /// [`resolve_mua_username`]. Built in shared Rust
    /// ([`MuaInstructions::username_for`]) so the per-credential row shows the
    /// exact `<handle>+<credential_id>@<domain>` (or bare `<handle>@<domain>`
    /// for `default`) a MUA must use — the user no longer has to infer it from
    /// the generic template (`mail-credentials.md` § Implementation status —
    /// the username-display gap).
    pub mua_username: String,
    /// **The row lost access and was kept on purpose** — the succession burn's
    /// *Compromised — access revoked* state (`mail-credentials.md` § Rotation
    /// and recovery → *Succession*). Every app renders such a row as dead: its
    /// password no longer exists anywhere, and the MUA username beside it now
    /// authenticates nothing. The row is there so the user knows what to set up
    /// again; the existing per-row revoke gesture removes it when they are done.
    pub revoked: bool,
}

/// UI-facing mirror of `fauna_core::data::MailCredentialKind`. Kept
/// separate so the state crate can evolve UI shape without changing
/// the at-rest schema (and vice versa).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CredentialKind {
    Plain,
    OAuthBearer,
}

impl CredentialKind {
    /// The UI kind of a stored credential, or `None` for a kind this build
    /// does not name ([`fauna_core::data::MailCredentialKind::Other`]) — a
    /// credential this build can neither wrap under nor offer, which is why
    /// this is not a `From`: every caller decides what refusing means for it.
    pub fn of_stored(k: &fauna_core::data::MailCredentialKind) -> Option<Self> {
        match k {
            fauna_core::data::MailCredentialKind::Plain => Some(Self::Plain),
            fauna_core::data::MailCredentialKind::OAuthBearer => Some(Self::OAuthBearer),
            fauna_core::data::MailCredentialKind::Other(_) => None,
        }
    }
}

impl From<CredentialKind> for fauna_core::data::MailCredentialKind {
    fn from(k: CredentialKind) -> Self {
        match k {
            CredentialKind::Plain => Self::Plain,
            CredentialKind::OAuthBearer => Self::OAuthBearer,
        }
    }
}

/// Canonical label for a [`CredentialKind`], returned as [`LocalizedText`] so
/// each app resolves it through its own i18n runtime (mirrors
/// [`alias_kind_badge`](crate::alias_kind_badge) /
/// [`member_status_label`](crate::member_status_label) /
/// [`bridge_display_name`](crate::bridge_display_name)). Lifts the identical
/// two-arm map that linux/web/windows/apple/android each hard-coded for the
/// `connected-apps-item-type` badge — the last un-lifted mail-settings
/// enum→label map, now one source of truth (priority #1/#2/#4). The keys are the
/// pre-existing `settings.mail.kind_*` strings every app already resolved
/// (web and linux had hard-coded the English values, bypassing i18n — adopting
/// this routes them through the shared catalog too).
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn credential_kind_badge(kind: CredentialKind) -> LocalizedText {
    match kind {
        CredentialKind::Plain => LocalizedText::key("settings.mail.kind_password"),
        CredentialKind::OAuthBearer => LocalizedText::key("settings.mail.kind_bearer"),
    }
}

/// Canonical label for the `mail-settings-status-indicator` — the `SettingsStatus`
/// (plus whether mail is `enabled`) mapped to a [`LocalizedText`] each app
/// resolves through its own i18n runtime. Lifts the identical four-arm decision
/// every app hand-rolled (linux was the reference, web mirrored it in
/// `MailSettingsSection.svelte` `statusLabel`, apple in FaunaKit
/// `mailStatusText(enabled:status:)`, android in `MailSettingsScreen.kt`) onto one
/// source of truth (priority #2/#4) — the same shape as [`credential_kind_badge`].
///
/// The `Idle` arm is **gated on `enabled`**: a disabled (or pre-hydrate, `enabled
/// == false`) mailbox reads `status_disabled`, never `status_enabled` — so the
/// indicator is a real cross-app "mail enabled" signal (the exact wording the
/// e2e `wait_for_enabled_status` probe reads). See
/// `docs/goal/ui/mail-settings.md` § the status indicator (`ln`).
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn settings_status_label(status: SettingsStatus, enabled: bool) -> LocalizedText {
    match status {
        SettingsStatus::Syncing => LocalizedText::key("settings.mail.status_syncing"),
        SettingsStatus::RotationInProgress {
            credentials_remaining,
        } => LocalizedText::key_arg(
            "settings.mail.status_rotation",
            "count",
            credentials_remaining.to_string(),
        ),
        SettingsStatus::Idle if enabled => LocalizedText::key("settings.mail.status_enabled"),
        SettingsStatus::Idle => LocalizedText::key("settings.mail.status_disabled"),
    }
}

/// How many credentials a rotation confirmed now re-wraps: the live rows of
/// `snapshot` not in `excluded_credentials` (a revoked row has no secret left to
/// re-wrap). The count `start_rotation` reports first, known at confirm — so an
/// app can paint the rotate form's progress line
/// (`RotationInProgress { credentials_remaining }` through
/// [`settings_status_label`]) while it holds the form open for the rotation,
/// before the machine's own snapshot reaches the page
/// (`docs/goal/ui/mail-settings.md` § Element visibility). Exported over UniFFI
/// so the native apps consume this one rule instead of re-deriving it.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn rotation_rewrap_count(
    snapshot: &MailSettingsSnapshot,
    excluded_credentials: &[String],
) -> u64 {
    snapshot
        .credentials
        .iter()
        .filter(|c| !c.revoked && !excluded_credentials.contains(&c.credential_id))
        .count() as u64
}

/// Values for the `mail-settings-mua-instructions` component. Ports
/// default to 993 / 465 (implicit TLS) per
/// `docs/goal/behavior/mail-credentials.md` § MUA setup conventions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MuaInstructions {
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    /// CalDAV server host + port the user's **calendar** app connects to:
    /// `mail.<domain>` / `443` (`caldav-server.md` § Network exposure — CalDAV is
    /// served at `mail.<domain>:443` via SNI passthrough, the same host as IMAP).
    /// CalDAV rides the one MDA bridge and AUTHs under the **same** `(actor,
    /// default)` credential as IMAP/SMTP (`caldav-server.md` § Authentication —
    /// "no separate CalDAV credential"), so these are connection-detail lines, not
    /// a second credential. Rendered as the
    /// `mail-settings-mua-caldav-host`/`-port` rows of `mail-settings-mua-instructions`
    /// whenever `caldav_enabled` — independent of email being on, so a CalDAV-only
    /// deployment still shows its calendar server URL (the IMAP/SMTP lines stay
    /// gated on `enabled`, as they describe the *email* protocol).
    pub caldav_host: String,
    pub caldav_port: u16,
    /// The WebDAV **collection-root URL** a file manager mounts —
    /// `https://mail.<domain>/webdav/` on a registrable-domain box, or
    /// `https://<locator>:<caldav_port>/webdav/` on a local-target box (the same
    /// any-locator carve-out the CalDAV host/port take; WebDAV rides the same MDA
    /// DAV listener). Rendered as the `mail-settings-mua-webdav-url` row of
    /// `mail-settings-mua-instructions` whenever
    /// [`MailSettingsSnapshot::serves_webdav_set`].
    ///
    /// A **full URL**, not a host/port pair, because — unlike CalDAV/CardDAV —
    /// no SRV autodiscovery exists for WebDAV, so this line is the primary setup
    /// surface the user copies (`mail-settings.md` § WebDAV files; the apex
    /// `/.well-known/webdav` 301s here, `webdav-server.md` slice 5). Built in
    /// shared Rust so all 7 apps copy an identical, correct URL (priority #2).
    pub webdav_url: String,
    /// The deployment's mail domain (the bare host of the node URL), used to
    /// build each credential's concrete MUA username. Empty until
    /// [`MuaInstructions::for_node_url`] derives it.
    pub domain: String,
    /// Format string with `{handle}`, `{credential_id}`, `{domain}`
    /// placeholders. Retained as the generic template the
    /// `mail-settings-mua-instructions` block can show; the **concrete**
    /// per-credential username (with `{credential_id}`/`{domain}` resolved and
    /// the `default`→bare rule applied) is [`MailCredentialSummary::mua_username`]
    /// — only `{handle}` is left for the per-app renderer to substitute via
    /// [`resolve_mua_username`]. For the credential_id `"default"`, the
    /// `+<credential_id>` segment is omitted per the spec § MUA-username
    /// convention.
    pub username_format: String,
    pub auth_mechanism: String,
}

/// How the nest serves its one DAV listener (CalDAV, CardDAV and WebDAV),
/// as `fauna.bridges.get_caldav_port` reports it — the input to
/// [`MuaInstructions::apply_dav_listener`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DavListener {
    /// The effective admin-set listener port (`GetCaldavPortReply.port`).
    pub port: u16,
    /// `GetCaldavPortReply.direct_listener`: `Some(true)` bound directly on
    /// the box's own interface, `Some(false)` behind the SNI router, `None`
    /// undeclared (older nest, or no operator hatch).
    pub direct: Option<bool>,
}

impl MuaInstructions {
    /// Default placeholder text. Real values come from
    /// [`MuaInstructions::for_node_url`] at machine construction (the per-app
    /// glue passes the deployment's node URL).
    pub fn placeholder() -> Self {
        Self {
            imap_host: String::new(),
            imap_port: 993,
            smtp_host: String::new(),
            smtp_port: 465,
            caldav_host: String::new(),
            caldav_port: 443,
            webdav_url: String::new(),
            domain: String::new(),
            username_format: "{handle}+{credential_id}@{domain}".into(),
            auth_mechanism: "OAUTHBEARER (recommended) or PLAIN over TLS".into(),
        }
    }

    /// The `/webdav/` collection-root URL for a deployment reached at `host`,
    /// whose MDA DAV listener is on `dav_port`. Registrable domain → the
    /// router-fronted canonical `https://mail.<host>/webdav/` (443 implicit).
    /// Local target (bare IP / `localhost` / `.local`) → the bare locator with
    /// the direct-bound port, matching the CalDAV any-locator carve-out
    /// (`caldav-server.md` § Network exposure — Any-locator serving).
    fn webdav_url_for(host: &str, dav_port: u16) -> String {
        if !fauna_core::resolve::is_public_dns_name(host) {
            format!("https://{host}:{dav_port}/webdav/")
        } else {
            format!("https://mail.{host}/webdav/")
        }
    }

    /// Build the MUA connection-detail block from the deployment's node URL.
    /// Shared across every app (priority #2/#4) so the spec constants live
    /// once — the per-app glue calls this at `MailSettingsMachine`
    /// construction instead of hand-rolling the values.
    ///
    /// Conventions per `docs/goal/behavior/mail-credentials.md` § MUA setup +
    /// `docs/goal/behavior/caldav-server.md` § Network exposure:
    /// IMAP/SMTP host `mail.<domain>`, ports 993 / 465 (implicit TLS); CalDAV host
    /// `mail.<domain>`, port 443 (the same bridge host, fronted by the SNI router);
    /// username `<handle>+<credential_id>@<domain>` (the `+<id>` is dropped for the
    /// `default` credential — the per-app renderer applies that), AUTH
    /// OAUTHBEARER or PLAIN over TLS.
    ///
    /// **Any-locator host (Change B′ host-half).** On a **local-target** nest —
    /// reached by a bare IP / `localhost` / `.local` name, classified by the
    /// shared `fauna_core::resolve::is_public_dns_name` returning false (the
    /// `domains-and-tls-bootstrap.md` § local-target carve-out) — there is no
    /// registrable DNS name, so `mail.<host>` is nonsense that breaks mail +
    /// CalDAV host routing. The MDA serves IMAP/CalDAV on the **bare locator
    /// itself** (the self-signed floor cert, TOFU-accepted by the MUA;
    /// `caldav-server.md` § Network exposure — Any-locator serving), so the
    /// reported host is the bare locator with **no `mail.` prefix**. A
    /// registrable domain keeps the canonical `mail.<domain>`.
    ///
    /// **Change B′ port-half — the CalDAV port (`caldav-server.md` § Network
    /// exposure — admin-settable CalDAV port).** The reachable CalDAV port
    /// depends on the deployment shape, the same `is_public_dns_name` split as
    /// the host above:
    /// - a **registrable-domain** box is fronted by the SNI router at the public
    ///   `443` (the admin `caldav_port` singleton governs only the no-router
    ///   direct listener, so it is *not* the reachable port) → `443`;
    /// - a **local-target** box (bare IP / `localhost` / `.local`, incl. a
    ///   desktop-native nest) has no router and the MDA binds the admin-set port
    ///   directly → the admin `caldav_port` (default
    ///   [`DEFAULT_CALDAV_PORT`](fauna_protocol::bridge_routing::DEFAULT_CALDAV_PORT)
    ///   = 8443).
    ///
    /// This builds the **pre-hydrate default** from the node URL alone; the
    /// nest's real DAV listener is threaded in once the [`MailSettingsMachine`]
    /// hydrates and calls [`MuaInstructions::apply_dav_listener`] with what
    /// `fauna.bridges.get_caldav_port` reports — the admin-set port and whether
    /// the listener is direct — which overrides the local-target port, and the
    /// registrable `mail.<domain>:443` too when the nest declares its listener
    /// direct (a home box with a domain). IMAP/SMTP keep their direct `993`/`465` (not admin-settable).
    /// The mail `<domain>` is the node-URL host as a stand-in for the real claimed
    /// `add_local_domain` value.
    pub fn for_node_url(node_url: &str) -> Self {
        let (host, _port) = fauna_core::resolve::parse_node_address(node_url);
        let is_public_name = fauna_core::resolve::is_public_dns_name(&host);
        let mail_host = if is_public_name {
            format!("mail.{host}")
        } else {
            host.clone()
        };
        // Pre-hydrate default — overridden for a local-target box by
        // `apply_dav_listener` on the first hydrate. A registrable
        // domain stays on the router-fronted public 443.
        let caldav_port = if is_public_name {
            443
        } else {
            fauna_protocol::bridge_routing::DEFAULT_CALDAV_PORT
        };
        Self {
            imap_host: mail_host.clone(),
            imap_port: 993,
            smtp_host: mail_host.clone(),
            smtp_port: 465,
            caldav_host: mail_host,
            caldav_port,
            // WebDAV shares the MDA DAV listener with CalDAV, so it takes the
            // same port; recomputed by `apply_dav_listener` on hydrate.
            webdav_url: Self::webdav_url_for(&host, caldav_port),
            domain: host,
            username_format: "{handle}+{credential_id}@{domain}".into(),
            auth_mechanism: "OAUTHBEARER (recommended) or PLAIN over TLS".into(),
        }
    }

    /// Apply the nest-reported DAV listener ([`DavListener`], read by the
    /// [`MailSettingsMachine`] via `fauna.bridges.get_caldav_port` on hydrate):
    /// the CalDAV host/port and the WebDAV URL follow how the box **serves**
    /// its one DAV listener, not the shape of its name (`caldav-server.md`
    /// § Network exposure — Any-locator serving).
    ///
    /// - **Direct** — the MDA binds the admin-set port on the box's own
    ///   interface with no SNI router in front: a home box whose bundle names
    ///   its LAN interface (domain or not), a desktop nest, any local-target
    ///   locator (bare IP / `localhost` / `.local`, where `mail.<ip>` names
    ///   nothing). The member reaches it at the address they reach the nest at
    ///   (the node-URL host, no `mail.` prefix) on the synced port.
    /// - **Router-fronted** — a registrable name the nest declared
    ///   `direct_listener = false`, or did not declare at all (an older nest,
    ///   or one with no operator hatch): `mail.<domain>` on the public `443`,
    ///   where the admin port is inert.
    ///
    /// A `0` port is never reachable, so it is ignored (the nest never reports
    /// 0 — its read returns the persisted port or `DEFAULT_CALDAV_PORT` — but a
    /// future/buggy peer must not blank the display). The WebDAV URL rides the
    /// same DAV listener, so it is rebuilt here too.
    pub fn apply_dav_listener(&mut self, listener: DavListener) {
        let local_target = !fauna_core::resolve::is_public_dns_name(&self.domain);
        let direct = local_target || listener.direct == Some(true);
        if !direct || listener.port == 0 {
            return;
        }
        self.caldav_host = self.domain.clone();
        self.caldav_port = listener.port;
        self.webdav_url = format!("https://{}:{}/webdav/", self.domain, listener.port);
    }

    /// Carry the DAV connection lines (CalDAV host/port, WebDAV URL) over from
    /// `prior` — the nest-sourced values a config-driven re-snapshot must not
    /// reset to the for-node-URL default between hydrates.
    pub(crate) fn carry_dav_lines_from(&mut self, prior: &MuaInstructions) {
        self.caldav_host = prior.caldav_host.clone();
        self.caldav_port = prior.caldav_port;
        self.webdav_url = prior.webdav_url.clone();
    }

    /// The concrete MUA username for a credential, with `{credential_id}` and
    /// `{domain}` resolved and the `default`→bare rule applied — only `{handle}`
    /// remains, which the per-app renderer substitutes via
    /// [`resolve_mua_username`] with the logged-in handle. For the `default`
    /// credential the `+<credential_id>` segment is dropped, yielding
    /// `{handle}@<domain>`; any other credential yields
    /// `{handle}+<credential_id>@<domain>` (RFC 5233 sub-addressing, per
    /// `docs/goal/behavior/mail-credentials.md` § MUA setup conventions). The
    /// bug-prone parts (the suffix, the default-bare rule, the domain) live here
    /// in shared Rust so every app renders an identical, correct username
    /// (priority #2) — closing the gap where each app inferred it from the
    /// generic template and a user could pick the wrong (bare) form.
    pub fn username_for(&self, credential_id: &str) -> String {
        if credential_id == "default" {
            format!("{{handle}}@{}", self.domain)
        } else {
            format!("{{handle}}+{credential_id}@{}", self.domain)
        }
    }
}

/// Substitute the logged-in `handle` into a [`MailCredentialSummary::mua_username`]
/// template (which carries `{handle}` as its only remaining placeholder),
/// yielding the exact `local@domain` a third-party MUA configures. Shared so
/// every app performs the identical substitution rather than hand-rolling a
/// `replace` that could diverge (priority #2): linux calls it directly; native
/// apps via the `resolve_mua_username` UniFFI export
/// (`fauna-ffi/src/mail_admin.rs`); web via the `resolveMuaUsername` wasm twin
/// (`fauna-wasm/src/mail_admin.rs`).
pub fn resolve_mua_username(mua_username: &str, handle: &str) -> String {
    mua_username.replace("{handle}", handle)
}

/// Drives `mail-settings-status-indicator`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SettingsStatus {
    /// Nothing in flight.
    Idle,
    /// A background re-snapshot or token refresh is in progress.
    Syncing,
    /// A rotation is in flight; the number of credentials still to
    /// re-wrap is shown so the per-app UI can render progress.
    /// `u64` (not `usize`) — UniFFI has no `usize`.
    RotationInProgress { credentials_remaining: u64 },
}

/// Surfaced when `MailConfig::pending_rotation` is `Some(_)` at
/// load time — the per-app UI uses this to render the "Resume?"
/// banner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PendingRotationStatus {
    pub credentials_remaining: Vec<String>,
}

/// Every user-driven write the state machine accepts. The per-app
/// UI builds one of these from a button click and calls
/// `MailSettingsMachine::dispatch(action)`.
///
/// Secret-bearing variants carry their bytes in [`SecretBytes`]
/// (zeroized on drop, redacted `Debug`); the action is consumed by the
/// dispatch path, so the per-app glue layer constructs a fresh
/// action per dispatch. `SecretBytes` is also what lets the action be a
/// `uniffi::Enum` (its UniFFI custom-type marshals as `Vec<u8>` on the
/// FFI boundary) while keeping the uniform `dispatch(action)` model on
/// all 7 apps.
///
/// `Deserialize` backs the wasm `from_js` decode of a dispatched action;
/// the secret marshals as a byte array on that path and as a `Vec<u8>`
/// custom-type on the UniFFI path. Not `Serialize` — an action carrying
/// a plaintext secret is never serialized back out.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MailSettingsAction {
    /// First credential on a never-enabled actor; mints all three
    /// initial blobs (snapshot, wrapped-MSEK, submission-token).
    EnableMail {
        display_name: String,
        kind: CredentialKind,
        secret: SecretBytes,
    },
    /// New credential on an already-mail-enabled actor; mints the
    /// per-credential wrapped-MSEK + submission-token (no new
    /// snapshot).
    AddCredential {
        display_name: String,
        kind: CredentialKind,
        secret: SecretBytes,
    },
    /// Retire one credential (soft revoke per § Soft revoke); calls
    /// `revoke_wrapped_mls_blob` + `revoke_wrapped_submission_token`.
    /// MSEK is unchanged; other credentials keep working.
    RevokeCredential { credential_id: String },
    /// Disable mail entirely: bulk soft-revoke **every** credential (one
    /// `RevokeCredential` per row) and clear the MSEK +
    /// credentials list, returning the snapshot to `enabled: false`. Per
    /// `docs/goal/ui/mail-settings.md` § Disable mail. Deliberately does **not**
    /// touch the Admin-scoped, deployment-wide `set_mail_enabled` flag: that
    /// boots/tears the box-level s6 mail subsystem shared by every mailbox, so
    /// one user disabling their own mail must not turn mail off for everyone.
    DisableMail,
    /// Hard revoke — generate a fresh MSEK and re-wrap under every
    /// surviving credential. Resumable per § Rotation and recovery.
    /// `excluded_credentials` names credentials the user flagged as
    /// compromised; they are dropped before the rotation runs.
    StartRotation { excluded_credentials: Vec<String> },
    /// Re-enter the rotation flow from the persisted sentinel.
    /// Surfaced as the "Resume?" banner action.
    ResumeRotation,
    /// Flip whether *this* nest serves the user's mailbox over IMAP/CalDAV to
    /// external MUAs (the per-actor `actor_mail_serving` nest flag). User-set,
    /// caller-scoped — fires `fauna.bridges.set_mail_serving_enabled` for the
    /// authenticated actor only (no "set another user's flag" path; the admin
    /// view is read-only by design). Default **on**. See
    /// `docs/goal/architecture/nest/deployment-home-with-public-relay.md`
    /// § MUA reach.
    SetServingEnabled { enabled: bool },
    /// Provision the user's **existing** mailbox onto the nest *this* machine is
    /// connected to, reusing the fleet MSEK (`MailConfig::msek`, and the default
    /// credential) instead of minting a fresh MSEK. The home-with-public-relay
    /// path: after the user links their private home box to the public relay box,
    /// the client provisions the home box's read credential + recipient pubkey +
    /// MLS snapshot from the **same** MSEK the public box already holds, so mail
    /// the relay seals to the recipient key is decryptable by the home box's MDA
    /// (`docs/goal/architecture/nest/deployment-home-with-public-relay.md`
    /// § Inbound mail; `mail-credentials.md` § MSEK lifecycle — one MSEK per actor
    /// across every *box* the user owns, not just every app). **No submission
    /// token** — the home box runs no MTA (§ Outbound mail); it gets only the
    /// read credential. Idempotent atomic-replace, so re-running it (e.g. on the
    /// primary, or a retry) overwrites rather than duplicates. Errors if mail
    /// isn't enabled yet (no MSEK to reuse). The peer-bound machine the client
    /// builds for this carries the **primary's** config store (the MSEK source),
    /// not the peer nest's own (empty) mail custody.
    ProvisionRelayMailbox,
}

// [`SecretBytes`]'s UniFFI custom-type marshalling (as `bytes`/`Vec<u8>`) is
// registered once, blanket, in `fauna-core` (`fauna_core::secret`, behind
// `feature = "uniffi"`), so the secret-bearing `MailSettingsAction` variants
// here — and any other crate's `uniffi` types carrying a `SecretBytes` — share
// one registration. This crate's `uniffi` feature forwards `fauna-core/uniffi`.

#[cfg(test)]
mod tests {
    use super::*;

    fn reason_key(p: &Possibility) -> Option<&str> {
        p.reason().map(|r| r.key.as_str())
    }

    #[test]
    fn mail_usable_is_unknown_until_the_first_read() {
        // The never-read default reads "mail off" — it must not be offered as
        // if the nest had said so, nor enabled on a guess (rule 5).
        let snap = MailSettingsSnapshot::default();
        assert_eq!(
            reason_key(&snap.mail_usable()),
            Some("mail_settings.usable_reading")
        );
        let on_but_unread = MailSettingsSnapshot {
            enabled: true,
            ..Default::default()
        };
        assert!(!on_but_unread.mail_usable().is_possible());
    }

    /// Rotate keys says why it waits: a pending rotation to resume, or this
    /// app's own rotation running.
    #[test]
    fn rotate_keys_names_what_it_waits_for() {
        let mut snap = MailSettingsSnapshot::default();
        assert!(snap.rotate_keys_possibility(false).is_possible());
        assert_eq!(
            reason_key(&snap.rotate_keys_possibility(true)),
            Some("common.in_flight")
        );
        snap.pending_rotation = Some(PendingRotationStatus {
            credentials_remaining: vec!["default".into()],
        });
        assert_eq!(
            reason_key(&snap.rotate_keys_possibility(false)),
            Some("mail_settings.rotate_pending")
        );
        // The FFI face answers the same as the method it fronts.
        assert_eq!(
            reason_key(&mail_settings_rotate_keys_possibility(snap, false)),
            Some("mail_settings.rotate_pending")
        );
    }

    /// The enable toggle waits for the first read, then is blocked by the
    /// unavailable notice only for a turn-on on a box that cannot serve mail.
    #[test]
    fn the_enable_toggle_waits_for_its_read() {
        assert_eq!(
            reason_key(&mail_settings_enable_toggle_possibility(
                MailSettingsSnapshot::default()
            )),
            Some("common.still_loading")
        );
        let unread = MailSettingsSnapshot::default();
        assert_eq!(
            reason_key(&unread.enable_toggle_possibility()),
            Some("common.still_loading")
        );
        let read_off = MailSettingsSnapshot {
            read: true,
            ..Default::default()
        };
        assert!(read_off.enable_toggle_possibility().is_possible());
        let unavailable = MailSettingsSnapshot {
            read: true,
            mail_unavailable_here: true,
            ..Default::default()
        };
        assert_eq!(
            reason_key(&unavailable.enable_toggle_possibility()),
            Some("mail_settings.unavailable_notice")
        );
        let on_unavailable = MailSettingsSnapshot {
            read: true,
            enabled: true,
            mail_unavailable_here: true,
            ..Default::default()
        };
        assert!(on_unavailable.enable_toggle_possibility().is_possible());
    }

    #[test]
    fn mail_usable_names_the_toggle_when_mail_is_off() {
        let snap = MailSettingsSnapshot {
            read: true,
            ..Default::default()
        };
        assert_eq!(
            reason_key(&snap.mail_usable()),
            Some("mail_settings.usable_needs_mail_on")
        );
    }

    #[test]
    fn mail_usable_is_possible_once_read_and_on() {
        let snap = MailSettingsSnapshot {
            read: true,
            enabled: true,
            ..Default::default()
        };
        assert_eq!(snap.mail_usable(), Possibility::Possible);
        assert_eq!(mail_settings_mail_usable(snap), Possibility::Possible);
    }

    #[test]
    fn mail_usable_is_absent_on_a_box_that_can_never_serve_mail() {
        // Read or not, on or not: no step on this app makes it true.
        for (read, enabled) in [(false, false), (true, false), (true, true)] {
            let snap = MailSettingsSnapshot {
                read,
                enabled,
                mail_unavailable_here: true,
                ..Default::default()
            };
            assert_eq!(snap.mail_usable(), Possibility::Absent);
        }
    }

    /// The credential section's one answer (§ Credential-management
    /// reachability): possible when the shared disjunction holds, whatever
    /// else; absent on a box that can never serve mail; waiting before the
    /// first read; else blocked naming the enable toggle.
    #[test]
    fn credential_management_answers_from_the_shared_reachability() {
        let reachable = MailSettingsSnapshot {
            credential_management_reachable: true,
            mail_unavailable_here: true,
            ..Default::default()
        };
        assert_eq!(
            mail_settings_credential_management_possibility(reachable),
            Possibility::Possible
        );
        let never = MailSettingsSnapshot {
            read: true,
            mail_unavailable_here: true,
            ..Default::default()
        };
        assert_eq!(
            never.credential_management_possibility(),
            Possibility::Absent
        );
        assert_eq!(
            reason_key(&MailSettingsSnapshot::default().credential_management_possibility()),
            Some("mail_settings.usable_reading")
        );
        let off = MailSettingsSnapshot {
            read: true,
            ..Default::default()
        };
        assert_eq!(
            reason_key(&off.credential_management_possibility()),
            Some("mail_settings.credentials_need_mail_on")
        );
    }

    #[test]
    fn a_machine_not_built_yet_reads_as_unread() {
        assert_eq!(
            mail_usable_unread(),
            MailSettingsSnapshot::default().mail_usable()
        );
        assert_eq!(
            reason_key(&mail_usable_unread()),
            Some("mail_settings.usable_reading")
        );
    }

    #[test]
    fn an_unbuilt_machine_is_blocked_with_its_reason_never_absent() {
        assert_eq!(
            reason_key(&mail_usable_unbuilt()),
            Some("mail_settings.usable_unbuilt")
        );
    }

    /// A listener the nest did not declare (an older nest, or no hatch): the
    /// host-name split decides.
    fn undeclared(port: u16) -> DavListener {
        DavListener { port, direct: None }
    }

    /// The three serving shapes: a home box with a domain (direct), a cloud
    /// domain box (router-fronted), a bare-IP box — `caldav-server.md`
    /// § Network exposure — Any-locator serving.
    #[test]
    fn dav_lines_follow_the_declared_listener_not_the_host_name() {
        // Home box with a domain: its bundle names the LAN interface, so the
        // one DAV listener is the box's own address at the admin port.
        let mut home = MuaInstructions::for_node_url("https://home.example.com");
        home.apply_dav_listener(DavListener {
            port: 9443,
            direct: Some(true),
        });
        assert_eq!(home.caldav_host, "home.example.com");
        assert_eq!(home.caldav_port, 9443);
        assert_eq!(home.webdav_url, "https://home.example.com:9443/webdav/");
        // The IMAP/SMTP lines are not the DAV listener's and stay as they were.
        assert_eq!(home.imap_host, "mail.home.example.com");

        // Cloud domain box: router-fronted, the admin port is inert.
        let mut cloud = MuaInstructions::for_node_url("https://example.com");
        cloud.apply_dav_listener(DavListener {
            port: 9443,
            direct: Some(false),
        });
        assert_eq!(cloud.caldav_host, "mail.example.com");
        assert_eq!(cloud.caldav_port, 443);
        assert_eq!(cloud.webdav_url, "https://mail.example.com/webdav/");

        // Bare-IP box: direct whatever is declared — `mail.<ip>` names nothing.
        for direct in [None, Some(true), Some(false)] {
            let mut ip = MuaInstructions::for_node_url("https://192.168.1.50");
            ip.apply_dav_listener(DavListener { port: 9443, direct });
            assert_eq!(ip.caldav_host, "192.168.1.50", "{direct:?}");
            assert_eq!(ip.caldav_port, 9443, "{direct:?}");
            assert_eq!(
                ip.webdav_url, "https://192.168.1.50:9443/webdav/",
                "{direct:?}"
            );
        }

        // A direct listener reporting port 0 never blanks the display.
        let mut zero = MuaInstructions::for_node_url("https://home.example.com");
        let before = zero.clone();
        zero.apply_dav_listener(DavListener {
            port: 0,
            direct: Some(true),
        });
        assert_eq!(zero, before);
    }

    #[test]
    fn username_for_drops_suffix_for_default_else_subaddresses() {
        let mua = MuaInstructions::for_node_url("https://example.net:8443");
        // The `default` credential uses the bare `<handle>@<domain>` form …
        assert_eq!(mua.username_for("default"), "{handle}@example.net");
        // … every other credential carries the RFC 5233 `+<credential_id>`.
        assert_eq!(mua.username_for("iphone"), "{handle}+iphone@example.net");
        assert_eq!(
            mua.username_for("apple-mail"),
            "{handle}+apple-mail@example.net"
        );
    }

    #[test]
    fn webdav_url_is_the_router_fronted_collection_root_for_a_real_domain() {
        // `webdav-server.md` slice 5: the apex `/.well-known/webdav` 301s to the
        // collection root at `mail.<domain>` — 443 implicit, no port in the URL.
        let mua = MuaInstructions::for_node_url("https://example.net:8443");
        assert_eq!(mua.webdav_url, "https://mail.example.net/webdav/");
        // A registrable domain is router-fronted, so the admin's direct-listener
        // port never rewrites the URL (same carve-out as `caldav_port`).
        let mut mua = mua;
        mua.apply_dav_listener(undeclared(9443));
        assert_eq!(mua.webdav_url, "https://mail.example.net/webdav/");
    }

    #[test]
    fn webdav_url_takes_the_bare_locator_and_dav_port_on_a_local_target() {
        // Any-locator carve-out: no registrable name ⇒ no `mail.` prefix, and the
        // MDA binds the DAV listener directly, so the reachable port is in the URL.
        let mut mua = MuaInstructions::for_node_url("https://127.0.0.1:8443");
        assert_eq!(
            mua.webdav_url,
            format!(
                "https://127.0.0.1:{}/webdav/",
                fauna_protocol::bridge_routing::DEFAULT_CALDAV_PORT
            )
        );
        // WebDAV rides the same DAV listener as CalDAV, so the admin-set port
        // rewrites the URL too — it must not go stale against `caldav_port`.
        mua.apply_dav_listener(undeclared(9443));
        assert_eq!(mua.caldav_port, 9443);
        assert_eq!(mua.webdav_url, "https://127.0.0.1:9443/webdav/");
        // A `0` port is never reachable and must not blank the display.
        mua.apply_dav_listener(undeclared(0));
        assert_eq!(mua.webdav_url, "https://127.0.0.1:9443/webdav/");
    }

    #[test]
    fn resolve_mua_username_substitutes_handle() {
        // The renderer turns the snapshot template into the exact MUA login.
        assert_eq!(
            resolve_mua_username("{handle}+iphone@example.net", "test"),
            "test+iphone@example.net"
        );
        assert_eq!(
            resolve_mua_username("{handle}@example.net", "alice"),
            "alice@example.net"
        );
    }

    #[test]
    fn credential_kind_badge_maps_every_variant() {
        // Pins the two-arm CredentialKind → i18n-key map every app renders for
        // the `connected-apps-item-type` badge (lifted from the
        // hand-rolled per-app maps — priority #1/#2/#4). The keys are the same
        // `settings.mail.kind_*` strings linux/windows/apple/android already used.
        for (kind, key) in [
            (CredentialKind::Plain, "settings.mail.kind_password"),
            (CredentialKind::OAuthBearer, "settings.mail.kind_bearer"),
        ] {
            assert_eq!(credential_kind_badge(kind).key, key, "{kind:?}");
        }
    }

    #[test]
    fn settings_status_label_maps_every_state() {
        // Pins the four-arm SettingsStatus(+enabled) → i18n-key decision every
        // app hand-rolled for the `mail-settings-status-indicator` (lifted to
        // one source of truth — priority #2/#4). The `Idle` arm is gated on
        // `enabled` so a disabled mailbox never reads "up to date".
        assert_eq!(
            settings_status_label(SettingsStatus::Syncing, true).key,
            "settings.mail.status_syncing"
        );
        assert_eq!(
            settings_status_label(SettingsStatus::Idle, true).key,
            "settings.mail.status_enabled"
        );
        // Disabled (and pre-hydrate, enabled == false) → "Mail is disabled".
        assert_eq!(
            settings_status_label(SettingsStatus::Idle, false).key,
            "settings.mail.status_disabled"
        );
        let rotating = settings_status_label(
            SettingsStatus::RotationInProgress {
                credentials_remaining: 3,
            },
            true,
        );
        assert_eq!(rotating.key, "settings.mail.status_rotation");
        assert_eq!(rotating.args.get("count").map(String::as_str), Some("3"));
    }

    #[test]
    fn mua_instructions_match_doc_conventions() {
        let mua = MuaInstructions::for_node_url("https://nest.example.com:8443");
        assert_eq!(mua.imap_host, "mail.nest.example.com");
        assert_eq!(mua.smtp_host, "mail.nest.example.com");
        assert_eq!(mua.imap_port, 993);
        assert_eq!(mua.smtp_port, 465);
        // CalDAV shares the bridge host on :443 (caldav-server.md § Network exposure).
        assert_eq!(mua.caldav_host, "mail.nest.example.com");
        assert_eq!(mua.caldav_port, 443);
        assert_eq!(mua.username_format, "{handle}+{credential_id}@{domain}");
        assert!(mua.auth_mechanism.contains("OAUTHBEARER"));
    }

    #[test]
    fn mua_instructions_local_target_uses_bare_host() {
        // A bare-IP / localhost / `.local` nest has no registrable DNS name, so
        // `mail.<locator>` is nonsense that breaks mail + CalDAV host routing
        // (`domains-and-tls-bootstrap.md` § local-target carve-out). The MDA
        // serves IMAP/CalDAV on the bare locator itself (the self-signed floor
        // cert, TOFU-accepted by the MUA). This is the host-half of Change B′
        // (`caldav-server.md` § Network exposure — Any-locator serving).
        for url in [
            "https://192.168.1.50:8443",
            "https://10.1.8.51",
            "http://localhost:3000",
            "https://pi.local",
        ] {
            let mua = MuaInstructions::for_node_url(url);
            let bare = fauna_core::resolve::parse_node_address(url).0;
            assert_eq!(mua.imap_host, bare, "imap host for {url}");
            assert_eq!(mua.smtp_host, bare, "smtp host for {url}");
            assert_eq!(mua.caldav_host, bare, "caldav host for {url}");
            assert!(
                !mua.imap_host.starts_with("mail."),
                "{url} must not get a `mail.` prefix"
            );
            assert_eq!(mua.domain, bare, "domain for {url}");
            // IMAP stays canonical (993, not admin-settable). CalDAV's pre-hydrate
            // default on a local-target box is now `DEFAULT_CALDAV_PORT` (the MDA
            // binds the admin port directly, no router) — `apply_dav_listener`
            // then threads in the real synced port on hydrate (Change B′ port-half).
            assert_eq!(mua.imap_port, 993);
            assert_eq!(
                mua.caldav_port,
                fauna_protocol::bridge_routing::DEFAULT_CALDAV_PORT,
                "local-target pre-hydrate CalDAV port = DEFAULT_CALDAV_PORT for {url}"
            );
        }
    }

    #[test]
    fn mua_instructions_port_hidden_ipv6_loopback_is_a_local_target() {
        // A port-*hidden* bracketed IPv6 node URL used to reach
        // `is_public_dns_name` as the mangled fragment `"[:"`, which classifies
        // as a registrable public name — so the block a user pastes into their
        // MUA advertised host `mail.[:` on the router-fronted `443` instead of
        // the bare locator on the direct MDA port. Both halves of Change B′
        // (host and port) failed together, and every value here is user-visible.
        let mua = MuaInstructions::for_node_url("https://[::1]");
        assert_eq!(mua.imap_host, "[::1]");
        assert_eq!(mua.smtp_host, "[::1]");
        assert_eq!(mua.caldav_host, "[::1]");
        assert_eq!(mua.domain, "[::1]");
        assert!(!mua.imap_host.starts_with("mail."));
        assert_eq!(mua.imap_port, 993);
        assert_eq!(
            mua.caldav_port,
            fauna_protocol::bridge_routing::DEFAULT_CALDAV_PORT
        );
        assert_eq!(
            mua.webdav_url,
            format!(
                "https://[::1]:{}/webdav/",
                fauna_protocol::bridge_routing::DEFAULT_CALDAV_PORT
            )
        );

        // The synced admin port must still override on hydrate — the
        // local-target branch of `apply_dav_listener` is keyed on the same
        // classification, so a mangled domain silently disabled it too.
        let mut mua = mua;
        mua.apply_dav_listener(undeclared(9443));
        assert_eq!(mua.caldav_port, 9443);
        assert_eq!(mua.webdav_url, "https://[::1]:9443/webdav/");
    }

    #[test]
    fn mua_instructions_use_the_host_not_the_userinfo() {
        // `mail.user` is not a hostname anyone can reach.
        let mua = MuaInstructions::for_node_url("https://user:pass@nest.example.com");
        assert_eq!(mua.imap_host, "mail.nest.example.com");
        assert_eq!(mua.domain, "nest.example.com");
        assert_eq!(mua.caldav_port, 443);
    }

    #[test]
    fn undeclared_listener_overrides_local_target_only() {
        // Local-target box: the synced admin port IS the reachable port (MDA binds
        // it directly, no SNI router) → override the pre-hydrate default.
        let mut local = MuaInstructions::for_node_url("https://192.168.1.50:8443");
        assert_eq!(
            local.caldav_port,
            fauna_protocol::bridge_routing::DEFAULT_CALDAV_PORT
        );
        local.apply_dav_listener(undeclared(9000));
        assert_eq!(local.caldav_port, 9000, "local-target takes the admin port");

        // Registrable-domain box: CalDAV is router-fronted at the public 443; the
        // admin singleton governs only the no-router direct listener, so it is NOT
        // the reachable port → keep 443 regardless of what the nest reports.
        let mut domain = MuaInstructions::for_node_url("https://nest.example.com:8443");
        assert_eq!(domain.caldav_port, 443);
        domain.apply_dav_listener(undeclared(9000));
        assert_eq!(
            domain.caldav_port, 443,
            "registrable domain stays on the router-fronted public 443"
        );

        // A 0 port is never reachable — ignored even on a local-target box.
        let mut local2 = MuaInstructions::for_node_url("https://10.1.8.51");
        let before = local2.caldav_port;
        local2.apply_dav_listener(undeclared(0));
        assert_eq!(local2.caldav_port, before, "port 0 is ignored");
    }

    #[test]
    fn rotation_rewraps_the_live_credentials_not_excluded() {
        let cred = |id: &str, revoked: bool| MailCredentialSummary {
            credential_id: id.into(),
            display_name: id.into(),
            kind: CredentialKind::Plain,
            created_at: 0,
            mua_username: String::new(),
            revoked,
        };
        let snapshot = MailSettingsSnapshot {
            credentials: vec![
                cred("default", false),
                cred("phone", false),
                cred("old", true),
            ],
            ..Default::default()
        };
        assert_eq!(
            rotation_rewrap_count(&snapshot, &[]),
            2,
            "a revoked row is not re-wrapped"
        );
        assert_eq!(rotation_rewrap_count(&snapshot, &["phone".into()]), 1);
        assert_eq!(
            rotation_rewrap_count(&MailSettingsSnapshot::default(), &[]),
            0
        );
    }

    #[test]
    fn add_credential_submit_needs_a_plain_password_only() {
        assert_eq!(
            add_credential_submit_possibility(CredentialKind::Plain, ""),
            Possibility::blocked(LocalizedText::key("settings.mail.password_required"))
        );
        assert!(add_credential_submit_possibility(CredentialKind::Plain, "pw").is_possible());
        assert!(add_credential_submit_possibility(CredentialKind::OAuthBearer, "").is_possible());
    }
}
