use adw::prelude::*;
use fauna_ui_ids as ids;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub use fauna_client_capabilities::custody_hosting::AdminHostingSnapshot;
use fauna_client_dns::{DnsSnapshot, RecordVerdict, VerifyStatus};
use fauna_client_mail_settings::bridge_approval::{
    ApprovedBridgeView, BridgeApprovalSnapshot, BridgeConfirm, PendingBridgeView,
};
use fauna_client_mail_settings::local_domains::LocalDomainsSnapshot;
use fauna_core::possibility::Possibility;

use fauna_log::LogEntry;

use crate::client::FaunaClient;
use crate::i18n::resolve_key as resolve_i18n;
use crate::i18n::strings::{admin, common};
use crate::logs_view;

/// The custody-hosting registry's row key: `(host_actor_id, grant_id)`. A
/// remove-confirm names exactly this pair, never a painted index.
type CustodyHostingRowKey = (String, Vec<u8>);

/// Widget handles for admin sub-pages that need dynamic updates.
pub struct AdminHandles {
    /// Whether `fauna.admin.users.list` has answered — what the Users page's
    /// reconnect re-read asks (`crate::admin_reread`).
    pub users_read: Rc<std::cell::Cell<bool>>,
    /// `admin-nav-back` — the shell-header "leave admin" button (admin.md
    /// § Navigation model). Click handler is wired in `app.rs` (it owns the
    /// main stack + sidebar needed to switch back to the non-admin app).
    pub nav_back: gtk::Button,
    /// The sub-stack the rail switches. `app.rs` seats it on [`CANONICAL_ENTRY`]
    /// whenever the content stack *enters* this shell — the canonical-entry rule
    /// (`docs/goal/ui/README.md` § Navigation model): sub-page position is shell
    /// state, not session state, so it never survives leaving the shell.
    pub sub_stack: gtk::Stack,
    // --- Dashboard sub-page: the shared snapshot's cards + its page error ---
    pub dashboard_stats_group: adw::PreferencesGroup,
    /// The card rows currently in the group, so a re-read removes exactly them
    /// (the group's first child is its header, not a row).
    pub dashboard_card_rows: Rc<RefCell<Vec<adw::ActionRow>>>,
    pub dashboard_error: gtk::Label,
    // --- Users hub (`admin-users`, five sections — admin.md § Users) ---
    // Section "Users": the user list + per-row tier picker.
    pub users_list_box: gtk::ListBox,
    pub users_page_count: gtk::Label,
    /// Current `users.list` offset (admin.md § Users — pagination). The prev/next
    /// buttons mutate this and refetch; refetch-after-action (evict / tier change)
    /// re-reads it so the user stays on the same page.
    pub users_offset: Rc<std::cell::Cell<i64>>,
    /// Last-seen unpaginated user total (`AdminUsersListReply.total`); bounds the
    /// next-page button (disabled when `offset + page >= total`).
    pub users_total: Rc<std::cell::Cell<i64>>,
    /// Prev/next page buttons — kept so `update_users_page` can reflect the
    /// shared `users_page_step_possibility` (the click handlers ask it again).
    pub users_prev_page: gtk::Button,
    pub users_next_page: gtk::Button,
    /// Page-position indicator (`admin-users-pagination`) — a `gtk::Label` (a
    /// bare `gtk::Box` doesn't surface its id to AT-SPI, so the container id
    /// rides this label, the same idiom as the section anchors). Updated to the
    /// "Page X of Y" position in `update_users_page`.
    pub users_pagination: gtk::Label,
    // Section "Invite": mint-a-code form + codes list + copy button.
    pub invite_codes_list: gtk::ListBox,
    /// Admit-section guardian picker (`admin-users-admit-guardian-select`): the
    /// guardian the directly admitted account is supervised by, default "None".
    /// Repopulated alongside the mint-form picker (`refresh_guardian_pickers`).
    pub admit_guardian_select: GuardianSelect,
    /// Mint-form guardian picker (`admin-users-invite-guardian-select`): the
    /// guardian the redeemed account is supervised by, default "None"
    /// (`family-safety.md` § App surface → Admission surfaces). Repopulated on
    /// every `AdminUsersLoaded` (`refresh_guardian_pickers`).
    pub invite_guardian_select: GuardianSelect,
    /// Copy the freshly minted token (`admin-users-invite-code-copy-btn`).
    pub invite_copy_btn: gtk::Button,
    /// The last minted token (what the copy button copies; also surfaced as the
    /// copy button's tooltip/label so a headless e2e can read it).
    pub minted_code: Rc<RefCell<String>>,
    // Section "Pending requests": folded-in invite-request rows.
    pub invite_requests_list: gtk::ListBox,
    /// Section 6 "Pending admin actions" (`admin.md` § Pending admin actions): the
    /// standing co-admin approve / veto surface, repainted by
    /// [`update_admin_pending_actions`].
    pub pending_actions: super::admin_pending_actions::PendingActionsSection,
    /// The last `fauna.admin.invite_requests.list` reply. Cached so the pending
    /// rows can be re-rendered when the **users** list lands out of order — each
    /// row's `invite-request-row-guardian-select` draws its options from
    /// `picker_users`, and the two fetches race (`refresh_guardian_pickers`).
    pub last_invite_requests:
        Rc<RefCell<Option<fauna_client_admin::admin::AdminInviteRequestsListReply>>>,
    /// Defined tier names (`fauna.admin.tiers.list`); every tier picker on the
    /// page cycles through these. Seeded with the nest defaults so the pickers
    /// work before `AdminTiersLoaded` lands; overwritten on arrival.
    pub tier_names: Rc<RefCell<Vec<String>>>,
    /// The admit and invite controls' tier gate, repainted when the tier
    /// names arrive ([`update_tiers`]).
    pub tier_gate: Rc<TierGate>,
    /// The admin take-over's armed confirm (`admin-users-take-over-confirm-*`,
    /// `family-safety.md` § App surface → *Admin take-over*): which ward is
    /// armed, and the rendered rows' take-over widgets it toggles.
    pub users_take_over: Rc<TakeOverArm>,
    /// The hub's dedicated `admin-users-action-error` label (admin.md § Errors —
    /// Users-section action failures route here, NOT the app-wide `error-message`
    /// banner). Set by `app.rs`'s `ActionResult::Failed` routing via
    /// `set_users_action_error` for every `is_users_hub_context`; cleared on the
    /// hub's success re-renders (`update_users_page` / `update_invite_codes` /
    /// `update_invite_requests`).
    pub users_action_error: gtk::Label,
    // Section "Registration": the nest's registration posture + the orthogonal
    // free-tier ceiling (admin.md § 2 Users → Section 2 — Registration). A
    // `None`/unparseable `fauna.setup.status` mode renders the section read-only
    // (`registration_readonly_label` shown, `registration_editable_box` hidden) —
    // public-mode.md § Registration Modes + Implementation status today.
    pub registration_readonly_label: gtk::Label,
    pub registration_editable_box: gtk::Box,
    /// The mode `DropDown` — model = the three wire values
    /// (`REGISTRATION_MODE_WIRE_VALUES`), rendered with a custom
    /// `SignalListItemFactory` showing the localized label
    /// (`build_registration_mode_dropdown`).
    pub registration_mode_select: gtk::DropDown,
    pub registration_max_free_users_input: gtk::Entry,
    /// `admin-users-registration-age-verification-toggle` — the DRAFT of the
    /// "accept only signups carrying app age verification" require-knob
    /// (`family-safety.md` § App surface → *Age-band surfaces*), seeded from
    /// `fauna.setup.status` and saved by the section's one save button.
    pub registration_age_verification_toggle: gtk::Switch,
    /// The knob's persisted value as last read from `fauna.setup.status` — the
    /// save sends `fauna.admin.set_age_verification_required` only when the
    /// draft differs from it.
    pub registration_age_verification_persisted: Rc<std::cell::Cell<bool>>,
    // --- Settings sub-page (`admin-settings`, nav label "Tiers") — tier
    // *definitions* only (admin.md § 3 / § Admin IA redesign). Storage-mode +
    // Factory Reset moved to the Nest page below.
    /// Tier-definition rows (`admin-settings-tier-item`, indexed), rendered from
    /// `fauna.admin.tiers.list` (admin.md § 3 — policy, distinct from admission).
    pub settings_tiers_list: gtk::ListBox,
    /// The add-a-tier form's inputs (`admin-settings-tier-add-name-input` +
    /// the five `admin-settings-tier-cap-*` entries scoped under
    /// `admin-settings-tier-add-section`); cleared on `AdminTierAdded`.
    pub tier_add_form: TierAddForm,
    /// Membership designation rows (`admin-settings-membership-item`, indexed;
    /// monetization.md § Pillar 4) — a link editor between the admin's own
    /// subscription tiers and this page's quota tiers, one row per subscription
    /// tier the admin owns. Rendered from BOTH `own_membership_tier_names`
    /// (the row set) and `last_membership_tiers` (which rows are designated) —
    /// the two fetches race, so both handlers re-render (mirrors
    /// `refresh_guardian_pickers`'s race tolerance).
    pub membership_tiers_list: gtk::ListBox,
    /// The admin's own subscription tier names (`fauna.subscriptions.tiers.list`)
    /// — the row set for the membership section. Empty is the normal
    /// out-of-the-box state (no subscription tiers minted yet).
    pub own_membership_tier_names: Rc<RefCell<Vec<String>>>,
    /// The last `fauna.admin.membership_tiers.list` reply — which of the rows
    /// above already carry a designation, and what it links to. `None` until
    /// the first fetch lands (renders every row as undesignated in the
    /// meantime, corrected on arrival — never a stale false-empty claim held
    /// past the first real read).
    pub last_membership_tiers:
        Rc<RefCell<Option<fauna_client_admin::admin::AdminMembershipTiersListReply>>>,
    // --- Nest sub-page (`admin-nest`) — nest-wide settings (admin.md § N Nest):
    // the admin pairing toggle + the Factory Reset danger zone. The
    // per-page-services redesign (admin.md § Admin IA redesign, 2026-06-04)
    // removed the standalone Services page: the vestigial `bridge` + residue
    // `algorithm` toggles were dropped, mail on/off is the Mail page's
    // `admin-mail-enabled-toggle`, and the dns master switch already lives on
    // `admin-dns` (`admin-dns-manage-all-toggle`). `pairing` is the one live
    // homeless flag and lands here. The read-only storage-mode indicator
    // (`nest-mode-indicator`) is retired with the storage-mode question itself
    // (storage-modes.md § no-modes — every nest is sealed from first boot).
    /// `admin-service-pairing-toggle` + its `-status` badge — the admin
    /// nest-level pairing-policy knob (`fauna.admin.services.update` name
    /// "pairing", default-on; gates `fauna.pair.add`). Reflective: `update_services`
    /// syncs it from `AdminServicesListReply.services.pairing`, so it carries a
    /// guard against the programmatic `set_active`.
    pub svc_pairing_toggle: gtk::Switch,
    pub svc_pairing_status: gtk::Label,
    pub svc_pairing_guard: Rc<std::cell::Cell<bool>>,
    /// `admin-nest-serving-port-input` — the admin-set client-facing API serving
    /// port entry (seeded from `fauna.setup.status` reply `serving_port` by
    /// `set_nest_serving_port`; the save button drives `fauna.admin.set_serving_port`).
    pub serving_port_entry: gtk::Entry,
    /// The read-only hint label — `set_nest_serving_port` desensitizes the
    /// entry and reveals the hint when `fauna.setup.status` reports
    /// `fronted_by_router` (router-fronted nest); the save button
    /// (`admin-nest-serving-port-save-button`) is painted by [`NestDraftGates`].
    pub serving_port_hint: gtk::Label,
    /// Declared region (`admin-nest-region-*`, `fauna.admin.region.{get,set}`)
    /// — the deployment's legal situs, the region tier's one human choice
    /// (region-blocking.md § Region determination; dynamic-features.md § The
    /// region tier). Every rendering decision is the shared
    /// `fauna_client_admin::admin_region_view` fold (tui's `admin/nest.rs`,
    /// the reference leg) — `set_nest_region` paints exactly what it hands
    /// back and this file decides nothing about the plane. ⚠ DECLARED, NEVER
    /// DETECTED (ratified 2026-08-11): no detect/prefill affordance here.
    pub region_status: gtk::Label,
    /// `admin-nest-region-authority` — present only while a region is
    /// declared (`set_nest_region` toggles visibility from the fold).
    pub region_authority: gtk::Label,
    /// `admin-nest-region-staleness` — the "rules already received stay in
    /// force" warning, present only when the nest reports the channel
    /// unreached.
    pub region_staleness: gtk::Label,
    /// `admin-nest-region-input` — the draft region code; mirrors the
    /// declaration (`set_nest_region`), so a withdrawal empties it rather
    /// than leaving the withdrawn code looking declared.
    pub region_entry: gtk::Entry,
    /// `admin-nest-region-withdraw-button` — shown only while `can_withdraw`
    /// (a region is declared); sends `fauna.admin.region.set` with the region
    /// absent, which also retires the previous region's feature-policy
    /// document nest-side.
    pub region_withdraw: gtk::Button,
    /// The serving-port and region saves' draft gates ([`NestDraftGates`]),
    /// repainted on every keystroke and on every read that seeds them.
    pub nest_drafts: NestDraftGates,
    /// Web-app origin (`admin-nest-web-app-origin-*`,
    /// `fauna.admin.web_app_origin.{get,set}`) — every sentence, the
    /// `can_set` verdict and whether the section and its central radio exist
    /// are the shared `admin_web_app_origin_view` fold;
    /// `set_nest_web_app_origin` paints exactly what it hands back.
    pub web_origin: WebOriginWidgets,
    /// The view the section was last painted from — a radio toggle re-asks
    /// the save's answer over it with the new draft.
    pub web_origin_view: Rc<RefCell<Option<fauna_client_admin::AdminWebAppOriginView>>>,
    /// Update channel (`admin-nest-update-channel-*`,
    /// `fauna.admin.update_channel.{get,set}`) — the radios and their
    /// descriptions in `UpdateChannel::ALL` order (stable, test, dev); every
    /// sentence and the `can_set` verdict are the shared
    /// `admin_update_channel_view` fold, painted by `set_nest_update_channel`.
    pub update_channel_radios: [gtk::CheckButton; 3],
    pub update_channel_descs: [gtk::Label; 3],
    pub update_channel_status: gtk::Label,
    pub update_channel_save: gtk::Button,
    /// Host-OS-maintenance widgets (`installers/vps.md` § Host OS Maintenance § 4),
    /// hydrated by `set_nest_os_maintenance` from `fauna.setup.status` `os_*`:
    /// the always-present localized status line (`nest-os-maintenance-status`,
    /// shared `os_maintenance_status_label`), the pending-updates count badge
    /// (`nest-os-updates-count`, shown only when `os_security_updates_pending > 0`),
    /// and the "restart now" button (`nest-os-restart-now-button`, shown only when
    /// `os_reboot_pending`; drives `fauna.admin.request_host_restart`).
    pub os_maintenance_status: gtk::Label,
    pub os_updates_count: gtk::Label,
    pub os_restart_now_button: gtk::Button,
    // --- Bridges-pending sub-page ---
    /// Pending-bridge approval cards (`admin-bridges-pending-card`, indexed).
    pub pending_bridges_list: gtk::ListBox,
    /// Approved-bridge roster cards (`admin-bridges-approved-card`, indexed) —
    /// the rotate-service-user-key surface below the pending cards.
    pub approved_bridges_list: gtk::ListBox,
    /// The bridges-pending page's `error-message` label — shows
    /// `BridgeApprovalSnapshot.error` when a fetch/approve/reject/rotate fails.
    pub pending_bridges_error: gtk::Label,
    /// The two section headings and empty placeholders, painted from where
    /// the list read stands ([`BridgesReadGate`]).
    pub bridges_read_gate: BridgesReadGate,
    // --- DNS sub-page (`admin-dns`) — the unified domain-management surface ---
    /// Per-domain DNS sections (`admin-dns-domain`, indexed) + the soft-deleted
    /// `admin-dns-removed-domain` rows. Rebuilt on every snapshot update.
    pub dns_records_list: gtk::ListBox,
    /// The DNS page's `error-message` label — shows `LocalDomainsSnapshot.error`
    /// (CRUD feedback) or `DnsSnapshot.error` (list/verify) when a fetch fails.
    pub dns_records_error: gtk::Label,
    /// Held DNS-provider credentials (`admin-dns-credentials-list`, holding
    /// indexed `admin-dns-credential-item` rows). Rebuilt from
    /// `DnsSnapshot.credentials` on every snapshot update (the managed-mode
    /// "Fauna controls DNS" credential store; client-held, never on the nest).
    pub dns_credentials_list: gtk::Box,
    /// Deployment "Fauna controls all domains" master switch
    /// (`admin-dns-manage-all-toggle`). Its active state is reflective —
    /// `render_admin_dns` syncs it to "every active domain is effectively
    /// managed" — so we sync it through `dns_manage_all_guard`.
    pub dns_manage_all_toggle: gtk::ToggleButton,
    /// Guards the reflective `set_active` on `dns_manage_all_toggle`: set true
    /// around the programmatic sync so its `toggled` handler skips dispatching
    /// `dns_set_all_managed` (only genuine user clicks dispatch).
    pub dns_manage_all_guard: Rc<std::cell::Cell<bool>>,
    /// Primary-domain-rename UX on `admin-dns` (mail-primary-domain-rename.md
    /// § UX surface): the deployment-wide in-flight banner + the start-a-rename
    /// wizard sheet, both page-level singletons built once. `render_admin_dns`
    /// repopulates the sheet's target picker + rebuilds the banner each render.
    pub dns_rename: RenameUi,
    /// The add-domain form's irreversibility warning
    /// (`admin-dns-add-domain-primary-warning`) — visible only while the form is open AND
    /// `dns_adding_first_domain` says so (`deployment-home-with-public-relay.md`
    /// § MUA reach). `render_admin_dns` keeps the cell current; the reveal click
    /// in `build_add_domain_form` reads it to decide visibility at open time.
    pub dns_add_domain_warning: gtk::Label,
    pub dns_add_domain_form: gtk::Box,
    pub dns_adding_first_domain: Rc<std::cell::Cell<bool>>,
    /// The `admin-dns` forms' submits, the page refusal and the empty-state
    /// placeholder ([`DnsPageUi`]), painted from the shared answers on every
    /// render and closed by [`close_dns_form`] only once a save succeeded.
    pub dns_page_ui: DnsPageUi,
    /// Latest local-domains snapshot (active + soft-deleted + `is_primary`),
    /// from `fauna.bridges.list_local_domains`. The admin-dns page renders the
    /// domain list + CRUD from this; records are overlaid from `last_dns` by
    /// domain name. Cached so either snapshot's arrival re-renders the merge.
    pub last_local_domains: Rc<RefCell<Option<LocalDomainsSnapshot>>>,
    /// Latest DNS record matrix (`fauna.dns.list_records` + verify verdicts),
    /// overlaid onto the active domains by name.
    pub last_dns: Rc<RefCell<Option<DnsSnapshot>>>,
    /// Every account on the nest (`fauna_client_admin::users_list_all`) — the
    /// option source of every admin actor picker on these pages: the `admin-dns`
    /// per-domain catch-all + role-address pickers and both guardian pickers
    /// (`admin.md` § 2 → *Which accounts a picker offers*), never the Users page
    /// on screen. Arrives with `AdminUsersLoaded`, whose handler re-renders
    /// admin-dns and refills the guardian pickers so they populate regardless of
    /// order. (A designated actor missing from it is still shown selected — see
    /// `build_domain_section`.)
    pub picker_users: Rc<RefCell<Option<Vec<fauna_client_admin::AdminUser>>>>,
    // --- Aliases (`admin-aliases`) — external forwarders (admin.md § 4) ---
    /// The forwarder rows list (`admin-aliases-forwarder-list`). Rebuilt on every
    /// `AdminForwardersLoaded` from `ForwardersSnapshot.forwarders`.
    pub forwarders_list: gtk::ListBox,
    /// The add-form domain picker (`admin-aliases-forwarder-add-domain-select`),
    /// repopulated from `ForwardersSnapshot.local_domains` so a forwarder can
    /// only target a hosted domain.
    pub forwarder_add_domain: gtk::DropDown,
    /// The page's dedicated `admin-aliases-action-error` label (admin.md
    /// § Errors). Carries `ForwardersSnapshot.error`.
    pub forwarders_action_error: gtk::Label,
    /// The forwarder add form's gate, repainted on every forwarders read.
    pub forwarder_form: ForwarderForm,
    // --- Logs (`admin-logs`) — the nest's fauna-log ring over WS-RPC
    // (observability.md § Surfaces). ---
    /// Render state for the admin Logs page; `update_admin_logs` refreshes its
    /// source (the fetched nest ring) + re-renders at the active filter.
    pub admin_logs_ctx: Rc<AdminLogsCtx>,
    /// The Logs page's `error-message` label — shows a `fauna.admin.logs` fetch
    /// failure.
    pub admin_logs_error: gtk::Label,
    /// The admin audit log section below the log lines (`admin-audit-section`);
    /// `update_admin_audit` folds each read into it.
    pub admin_audit_ctx: Rc<AdminAuditCtx>,
    // --- Deployment identity (`admin-nest-seed-rotate-*`) — the deployment-seed
    // rotation ceremony (`box-recovery.md` § Deployment-seed rotation) ---
    /// The inline confirm surface's container, revealed only while armed
    /// (`seed_rotate_confirm` is `Some`) — holds the roster rows, the withhold
    /// reason, and the confirm/cancel buttons. Rebuilt on every render rather
    /// than diffed: the roster is 1-3 rows, tops.
    pub seed_rotate_confirm_box: gtk::Box,
    /// Roster-row container (`admin-nest-seed-rotate-roster-item`, indexed)
    /// — cleared and rebuilt from `SeedRotateConfirmState::Ready`'s inheritors
    /// on every render; empty (no rows) in `Loading`/`Failed`, per the ordering
    /// rule (`box-recovery.md`) — an empty list beside a live confirm would
    /// read as "nobody inherits".
    pub seed_rotate_roster_box: gtk::Box,
    /// `admin-nest-seed-rotate-roster-reason` — why the confirm is withheld
    /// (loading / read failed / empty roster); hidden when there is none.
    pub seed_rotate_reason: gtk::Label,
    /// `admin-nest-seed-rotate-confirm-button` — destructive; disabled until
    /// the roster resolves with `can_confirm`.
    pub seed_rotate_confirm_button: gtk::Button,
    /// `admin-nest-seed-rotate-status` — the ceremony's own verdict, present
    /// only once one has been attempted. Not `error-message`: the outcome that
    /// matters most (`predecessor_marked: false`) is a *success with a
    /// caveat*, which an error line would misreport.
    pub seed_rotate_status: gtk::Label,
    /// The armed confirm's current state — `None` while un-armed. Mirrors
    /// tui's `AdminState::seed_rotate_confirm`: captured at arm time and never
    /// re-derived while armed (the bridges rotate-confirm discipline — a
    /// roster that shifted between arming and confirming must not silently
    /// change what the admin already read). Consumed (`take()`) by the confirm
    /// click before dispatch — disarm-before-dispatch, so a double click
    /// cannot chain a second rotation onto the first.
    pub seed_rotate_confirm: Rc<RefCell<Option<SeedRotateConfirmState>>>,
    // --- Outside-app sign-in keys (`admin-nest-oauth-*`) — the nest-held
    // OAuth issuer key set and its refresh-token secret
    // (`authorization-server.md` § The issuer → *Two rotation arms*). Every
    // sentence is a shared `fauna_client_admin` fold; this page paints and
    // wires. Mirrors tui's `admin/nest.rs` `oauth_elements` (the reference
    // leg). ---
    /// The section's state + widgets — `app.rs` hands it the entry/refresh
    /// read (`set_oauth_keys`) and each control's verdict + re-read
    /// (`set_oauth_done`).
    pub oauth: Rc<OauthSectionCtx>,
    // --- Legal takedown (`admin-nest-takedown-*`) — the legal-compulsion
    // console (`moderation.md` § Legal takedown → Invocation surface, ruled
    // 2026-08-16). Every gating/wording decision is the
    // shared `fauna_client_moderation::takedown` fold; this page paints and
    // wires. Mirrors tui's `admin/nest.rs` (the reference leg). ---
    /// `admin-nest-takedown-status` — the dispatch's own verdict, present only
    /// once an attempt has been made.
    pub takedown_status: gtk::Label,
    /// The admin-nest page's `error-message` label — where a refused factory
    /// reset says why (`nest/common.md` § Client-state recoverability: a reset
    /// whose claim code cannot be kept is refused, and the app says so), beside
    /// the page's own serving-port and region validation lines.
    pub nest_error: gtk::Label,
    // --- Custody-hosting registry (`admin-custody-hosting`) — the nest-wide
    // held-for-others registry (account-data-plane.md § Two-sided bounds, reference: `apps/fauna-tui/src/admin/custody_hosting.rs`). ---
    /// `admin-custody-hosting-row` cards (indexed), rebuilt on every
    /// `AdminCustodyHostingLoaded` from `AdminHostingSnapshot.rows`
    /// (already ordered by the shared `admin_hosting_rows` fold — heaviest
    /// hold first — never re-sorted per app).
    pub custody_hosting_list: gtk::ListBox,
    /// `admin-custody-hosting-count` / `admin-custody-hosting-empty` — the
    /// pre-hydrate/populated/empty header, painted by
    /// [`update_custody_hosting`] alongside the list.
    pub custody_hosting_header: gtk::Label,
    /// The page's `error-message` label — carries
    /// `AdminHostingSnapshot.error` (a failed list or remove).
    pub custody_hosting_error: gtk::Label,
    /// The last remove's outcome sentence (not an error — `removed: false` on
    /// a row someone else already dropped is an honest no-op).
    pub custody_hosting_status: gtk::Label,
    /// The armed remove-confirm's `(host_actor_id, grant_id)` pair — `None`
    /// while un-armed. Mirrors tui's `AdminState::custody_hosting_confirm`:
    /// the confirm names ONE row, so arming a second row must retarget it
    /// rather than stack, and a landed read always disarms (the rows may have
    /// re-ordered).
    pub custody_hosting_confirm: Rc<RefCell<Option<CustodyHostingRowKey>>>,
    /// The last landed read, cached so the confirm arm/disarm/remove buttons
    /// can repaint the list without a network round trip.
    pub custody_hosting_last: Rc<RefCell<Option<AdminHostingSnapshot>>>,
}

/// The deployment-identity rotation confirm's roster-read state — mirrors
/// tui's `admin::SeedRotateConfirm` (`apps/fauna-tui/src/admin/mod.rs`).
/// Three states, deliberately distinguished: `Loading` and `Failed` paint NO
/// roster rows — an empty list beside a live confirm button would read as
/// "nobody inherits", the one thing this surface must never say
/// (`box-recovery.md` § Deployment-seed rotation → Ordering rule).
#[derive(Debug, Clone)]
pub enum SeedRotateConfirmState {
    Loading,
    Failed(String),
    Ready(Box<fauna_client_admin::SeedRotationConfirmView>),
}

/// The outside-app sign-in key set's read — one owner in `fauna-client-admin`
/// (tui shares it), re-exported so every `views::admin::OauthKeysRead` path
/// stays valid.
pub use fauna_client_admin::OauthKeysRead;

/// The armed forced-rotation confirm (`admin-nest-oauth-confirm-*`): which arm,
/// and its cost as folded when it was armed — mirrors tui's `ArmedOauthForced`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmedOauthForced {
    pub arm: fauna_client_admin::IssuerForcedArm,
    pub view: fauna_client_admin::IssuerForcedConfirmView,
}

/// The whole `admin-nest-oauth-*` section's state — tui's
/// `AdminState::{oauth_confirm, oauth_status, oauth_in_flight}` plus the nest
/// snapshot's `oauth` leg, held in one GTK-free value so the four gestures'
/// guards are unit-testable without a display. The click handlers
/// (`wire_oauth_section`) drive it and [`render_oauth`] paints it; nothing
/// here words a sentence — the shared `fauna_client_admin` folds do.
#[derive(Debug, Default)]
struct OauthSectionState {
    /// The key set's read (`admin-nest-oauth-key-item` / `-key-reason`).
    /// Its own result, never the page's: a failed read must not blank pairing,
    /// the serving port, the region or the seed rotation beside it.
    keys: OauthKeysRead,
    /// The armed forced confirm, `None` while un-armed. Captured at arm time
    /// and never re-folded while armed (the seed-rotate discipline): a key-set
    /// re-read landing between arming and confirming must not change the
    /// number of keys the admin already read would stop verifying.
    confirm: Option<ArmedOauthForced>,
    /// The verdict line (`admin-nest-oauth-status`), `None` until a control
    /// was used. Its own element, never `error-message`: every success here has
    /// consequences worth words (which key signs, which died).
    status: Option<String>,
    /// Whether a control's call is in flight. All three kinds mint on the nest
    /// and are replay-forbidden, so the controls desensitize while one runs — a
    /// second press would chain a second rotation onto the first (the ordinary
    /// arm has no confirm to disarm).
    in_flight: bool,
}

impl OauthSectionState {
    /// The key set, once it has answered — the one precondition all three
    /// controls share (tui's `oauth_keys`): [`render_oauth`] paints them
    /// disabled otherwise, and the gestures below refuse on the same test, so a
    /// driver-forced press cannot act on a set nobody has read.
    fn answered(&self) -> Option<&fauna_client_admin::IssuerKeyView> {
        match &self.keys {
            OauthKeysRead::Ready(view) => Some(view),
            _ => None,
        }
    }

    /// Whether the three controls are live: the set has answered and no call
    /// is in flight. Disabled, never hidden, otherwise.
    fn controls_live(&self) -> bool {
        self.answered().is_some() && !self.in_flight
    }

    /// `admin-nest-oauth-rotate-button` (tui's `Action::RotateIssuerKey`) —
    /// `true` when the ordinary rotation should dispatch.
    fn press_rotate(&mut self) -> bool {
        // The button renders disabled until the set has answered and while a
        // call is in flight; a driver-forced press honours the same two guards
        // rather than chain a second rotation.
        if !self.controls_live() {
            return false;
        }
        // A forced confirm armed beside it named a key count this rotation is
        // about to change — disarm it rather than let it state a stale cost.
        self.confirm = None;
        self.in_flight = true;
        self.status = Some(admin::nest_page::OAUTH_WORKING.to_string());
        true
    }

    /// `admin-nest-oauth-force-rotate-button` / `-secret-force-rotate-button`
    /// (tui's `Action::OpenOauthForcedConfirm`) — arm `arm`'s confirm,
    /// dispatching nothing. Its cost is folded NOW from the set the admin can
    /// see, and arming the other arm replaces it: one is armed at a time.
    fn arm(&mut self, arm: fauna_client_admin::IssuerForcedArm) {
        // Same two guards as the ordinary arm: the confirm names what it
        // drops, so it cannot be armed before the set has answered.
        if self.in_flight {
            return;
        }
        let Some(view) = self.answered() else {
            return;
        };
        let confirm = fauna_client_admin::issuer_forced_confirm_view(arm, view);
        self.status = None;
        self.confirm = Some(ArmedOauthForced { arm, view: confirm });
    }

    /// `admin-nest-oauth-cancel-button` (tui's `Action::CancelOauthForced`) —
    /// disarm, touching nothing.
    fn cancel(&mut self) {
        self.confirm = None;
    }

    /// `admin-nest-oauth-confirm-button` (tui's `Action::ConfirmOauthForced`)
    /// — the arm to dispatch, if any. Disarms FIRST: a double press must not
    /// dispatch a second forced rotation, which would drop the very key the
    /// first minted.
    fn press_confirm(&mut self) -> Option<fauna_client_admin::IssuerForcedArm> {
        let armed = self.confirm.take()?;
        if self.in_flight {
            // Dispatch nothing, and keep what the admin can see.
            self.confirm = Some(armed);
            return None;
        }
        self.in_flight = true;
        self.status = Some(admin::nest_page::OAUTH_WORKING.to_string());
        Some(armed.arm)
    }

    /// A key-set read landed on its own (the page's entry/refresh read). It
    /// replaces only the read: an armed confirm keeps the cost it captured, and
    /// an in-flight call keeps its guard.
    fn keys_loaded(&mut self, keys: OauthKeysRead) {
        self.keys = keys;
    }

    /// A control's call finished: its verdict and the key set re-read after
    /// it, landed together so the list and the sentence arrive in one paint
    /// (tui's `Outcome::OauthDone`).
    fn done(&mut self, status: String, keys: OauthKeysRead) {
        self.in_flight = false;
        self.status = Some(status);
        self.keys = keys;
    }
}

/// The `admin-nest-oauth-*` section's widgets, built once by
/// [`build_oauth_section`] and repainted whole by [`render_oauth`].
struct OauthWidgets {
    /// Key-row container (`admin-nest-oauth-key-item`, indexed) — cleared
    /// and rebuilt on every paint, one label per served key from an answered
    /// read (signer first, the nest's own order); empty otherwise.
    keys_box: gtk::Box,
    /// `admin-nest-oauth-key-reason` — why no rows are painted (the read is in
    /// flight, or failed); hidden once the set has answered.
    key_reason: gtk::Label,
    /// The ordinary arm's cost, stated beside its button because it has no
    /// confirm (untagged — the shared `issuer_key_rotate_cost`); shown only
    /// once the set has answered.
    rotate_cost: gtk::Label,
    /// `admin-nest-oauth-rotate-button` — dispatches `fauna.oauth.rotate_issuer_key`.
    rotate_button: gtk::Button,
    /// `admin-nest-oauth-force-rotate-button` — arms the forced key arm.
    force_rotate_button: gtk::Button,
    /// `admin-nest-oauth-secret-force-rotate-button` — arms the secret arm.
    secret_force_rotate_button: gtk::Button,
    /// The armed confirm's container, visible only while a forced arm is armed.
    confirm_box: gtk::Box,
    /// `admin-nest-oauth-confirm-summary` — the CAPTURED fold's cost.
    confirm_summary: gtk::Label,
    /// `admin-nest-oauth-confirm-button` — its label names the arm; declared
    /// with the armed arm's kind (`wire_oauth_section` re-declares on arm).
    confirm_button: gtk::Button,
    /// `admin-nest-oauth-cancel-button` — disarms, touching nothing.
    cancel_button: gtk::Button,
    /// `admin-nest-oauth-status` — visible only once a control was used.
    status: gtk::Label,
}

/// The `admin-nest-oauth-*` section's state and widgets in one context, so the
/// click handlers, the `DataMessage::{OauthKeysLoaded, OauthDone}` handlers and
/// the countdown tick all repaint through [`render_oauth`].
pub struct OauthSectionCtx {
    state: RefCell<OauthSectionState>,
    widgets: OauthWidgets,
}

/// Build a hidden per-page `error-message` label (cross-app rule #2: every
/// page carries one). Each admin mail sub-page owns its own instance so it
/// reflects only *its* snapshot's error, independent of sibling fetches — the
/// same per-page convention as the shipped `settings/mail.rs` page. The driver
/// filters by visibility, so a hidden label on a hidden stack page never leaks
/// into a sibling page's counts.
fn build_error_label() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_visible(false);
    label.set_wrap(true);
    label.add_css_class("error");
    crate::testid::set_test_id(&label, ids::ERROR_MESSAGE);
    label
}

/// Show `label` with `error`'s text, or hide it when there is no (non-empty)
/// error. The uniform error-surfacing primitive for the admin mail sub-pages
/// (mirrors `settings/mail.rs`): the page renders its snapshot's `error` onto
/// its `error-message` element on every update.
pub fn render_page_error(label: &gtk::Label, error: Option<&str>) {
    match error {
        Some(msg) if !msg.is_empty() => {
            label.set_text(msg);
            label.set_visible(true);
        }
        _ => {
            label.set_text("");
            label.set_visible(false);
        }
    }
}

/// True for the WS-RPC `context`s of every action on the consolidated
/// `admin-users` hub — the five sections (Pending requests / Registration /
/// Admit / Invite / Users) all route their failures through the dedicated
/// `admin-users-action-error` element rather than the app-wide `error-message`
/// banner (admin.md § Errors & edge cases — "Users (all sections):
/// `admin-users-action-error`"). The
/// `fauna.admin.{users,invite_codes,invite_requests,admins}.*` families cover
/// tier change / evict / cancel-evict, invite create+delete+list, request
/// approve+deny+list, and the roster's grant+revoke;
/// `fauna.admin.set_registration_mode` and
/// `fauna.admin.set_age_verification_required` cover the Registration
/// section's single save (flat kind names, not `fauna.admin.*.` namespace
/// families, hence the exact-match arms). Pure so `app.rs`'s
/// `ActionResult::Failed` routing is unit-testable without a nest.
pub fn is_users_hub_context(context: &str) -> bool {
    context.starts_with("fauna.admin.users.")
        || context.starts_with("fauna.admin.invite_codes.")
        || context.starts_with("fauna.admin.invite_requests.")
        || context.starts_with("fauna.admin.admins.")
        || context.starts_with("fauna.admin.pending_actions.")
        || context == "fauna.admin.set_registration_mode"
        || context == "fauna.admin.set_age_verification_required"
        // The admin take-over's one sender (`FaunaClient::take_over_guardianship`);
        // the Family page settles its own transfer inline, never through here.
        || context == "fauna.family.transfer"
}

/// Render an `error` onto the Users hub's `admin-users-action-error` label
/// (`None`/empty hides it). The `app.rs` routing calls this for every
/// `is_users_hub_context` failure; the hub's success re-renders clear it.
pub fn set_users_action_error(handles: &AdminHandles, error: Option<&str>) {
    render_page_error(&handles.users_action_error, error);
}

/// Carry a switch's state on the `on`/`off` marker the cross-app toggle read
/// asserts (`get_attr(id, "state")`; an unmarked `Switch` reads `true`/`false`).
/// The marker wins over the live state, so it is re-marked on every flip.
fn mark_switch_state(sw: &gtk::Switch) {
    crate::testid::set_test_attr(sw, "state", if sw.is_active() { "on" } else { "off" });
}

/// Build the admin shell as a vertical **sidebar-swap**: returns
/// `(content, admin_sidebar, handles)`. `content` is the admin sub-stack (the
/// page area, the main content-stack's "admin" child); `admin_sidebar` is a
/// vertical rail (`admin-nav-back` on top + a `gtk::StackSidebar` driving that
/// sub-stack) that `app.rs` swaps into the main split-view sidebar slot while
/// the admin view is showing (admin.md § Navigation model). Replaces the former
/// centered horizontal `StackSwitcher`, whose summed-tab width forced the whole
/// window wide. The sub-stack stays a direct child of `content` so the test
/// agent's admin sub-page walker (`main.rs`) still finds it.
/// The sub-page this shell is entered on — the first rail entry, the Dashboard.
/// `app.rs` seats the sub-stack here on every nav edge into the shell, per the
/// canonical-entry rule (`docs/goal/ui/README.md` § Navigation model). Named
/// rather than inlined so the rule's two implementation sites (here and the
/// Settings twin) are greppable from the doc.
pub const CANONICAL_ENTRY: &str = "dashboard";

pub fn build_admin_view(client: &Rc<FaunaClient>) -> (gtk::Box, gtk::Box, AdminHandles) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let stack = gtk::Stack::new();
    // Each sub-page asks only its own size (the Settings twin's reason).
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);

    // `admin-nav-back` — the uniform "leave admin" affordance (admin.md
    // § Navigation model). Sits at the top of the admin sidebar rail so it is
    // present on every admin sub-page; clicking it exits the shell back to the
    // non-admin app. The exit target is wired in `app.rs` (it sets the content
    // stack to "status"; the sidebar swaps back off that stack's visible-child
    // notify). Rendered icon + label so it reads as a row in the vertical rail.
    let nav_back_content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    nav_back_content.append(&gtk::Image::from_icon_name("go-previous-symbolic"));
    nav_back_content.append(&gtk::Label::new(Some(admin::EXIT)));
    let nav_back = gtk::Button::builder().child(&nav_back_content).build();
    nav_back.set_widget_name("admin-nav-back");
    nav_back.set_tooltip_text(Some(admin::EXIT));
    nav_back.add_css_class("flat");
    nav_back.set_halign(gtk::Align::Fill);
    nav_back.set_margin_top(8);
    nav_back.set_margin_start(8);
    nav_back.set_margin_end(8);
    nav_back.set_margin_bottom(8);

    // --- Dashboard sub-page ---
    let (dashboard_page, dashboard_handles) = build_dashboard_page(client);
    stack.add_titled(&dashboard_page, Some("dashboard"), admin::dashboard::TITLE);

    // --- Users hub sub-page (`admin-users`): the consolidated five-section
    // user-administration surface — Pending requests / Registration / Admit /
    // Invite / Users (admin.md § Users). Folds in the former standalone invite-requests
    // page and the settings invite-code section. ---
    let hub = build_users_hub(client);
    stack.add_titled(&hub.page, Some("users"), admin::users_page::TITLE);

    // --- Settings sub-page (nav label "Tiers"): tier *definitions* only. The
    // invite-code section moved to the Users hub's Invite section (2026-05-29);
    // storage-mode + Factory Reset moved to the Nest page (admin.md § Admin IA
    // redesign). Child name stays `settings` (historical `admin-settings-` IDs). ---
    let (settings_page, settings_tiers_list, membership_tiers_list, tier_add_form) =
        build_settings_page(client);
    stack.add_titled(
        &settings_page,
        Some("settings"),
        admin::settings_page::TITLE,
    );

    // --- Nest sub-page (`admin-nest`: nest-wide settings — admin.md § N Nest):
    // the admin pairing toggle (moved off the removed Services page) + the
    // Factory Reset danger zone (moved off Settings). Replaces the old
    // standalone Services page (the vestigial bridge/algorithm toggles were
    // dropped; dns lives on `admin-dns`). Child name `admin-nest` is the
    // nav-by-id target. ---
    let nest = build_nest_page(client);
    stack.add_titled(&nest.page, Some("admin-nest"), admin::nest_page::TITLE);

    // --- Mail sub-page (`admin-mail`: the flat admin-tier mail-*policy* form —
    // mail-enable + spam/inbound-perimeter + auth-enforcement knobs, admin.md
    // § 6 Mail). A dumb renderer of the shared `MailPolicyMachine`
    // (`fauna_client_mail_settings::admin_policy`); it self-wires from the
    // registered client (like the user mail-settings pages). Child name
    // `admin-mail` is the nav-by-id target. ---
    let admin_mail_page = crate::settings::admin_mail::build_admin_mail_page();
    stack.add_titled(
        &admin_mail_page,
        Some("admin-mail"),
        admin::mail_page::TITLE,
    );

    // --- Mail reports sub-page (`admin-mail-reports`: the DMARC aggregate
    // reports peer mail servers send this nest — dmarc-reporting.md § Admin pane
    // summary surface). A dumb renderer of the shared `DmarcReportsMachine`;
    // self-wires from the registered client and re-reads each time it is shown.
    // Child name `admin-mail-reports` is the nav-by-id target. ---
    let admin_mail_reports_page =
        crate::settings::admin_mail_reports::build_admin_mail_reports_page();
    stack.add_titled(
        &admin_mail_reports_page,
        Some("admin-mail-reports"),
        admin::mail_reports_page::TITLE,
    );

    // --- Calendar sub-page (`admin-calendar`: the deployment-wide CalDAV-enable
    // toggle, admin.md § 8 Calendar — the sibling of `admin-mail`'s mail-enable
    // toggle). A dumb renderer of the shared `CaldavPolicyMachine`
    // (`fauna_client_mail_settings::caldav_policy`); self-wires from the
    // registered client like the mail page. Child name `admin-calendar` is the
    // nav-by-id target. ---
    let admin_calendar_page = crate::settings::admin_calendar::build_admin_calendar_page();
    stack.add_titled(
        &admin_calendar_page,
        Some("admin-calendar"),
        admin::calendar_page::TITLE,
    );

    // --- Contacts sub-page (`admin-contacts`: the deployment-wide CardDAV-enable
    // toggle, admin.md § Contacts — the contacts sibling of `admin-calendar`).
    // A dumb renderer of the shared `CarddavPolicyMachine`
    // (`fauna_client_mail_settings::carddav_policy`); self-wires from the
    // registered client like the calendar page. Child name `admin-contacts` is
    // the nav-by-id target. ---
    let admin_contacts_page = crate::settings::admin_contacts::build_admin_contacts_page();
    stack.add_titled(
        &admin_contacts_page,
        Some("admin-contacts"),
        admin::contacts_page::TITLE,
    );

    // --- Files sub-page (`admin-files`: the deployment-wide WebDAV-enable
    // toggle, admin.md § Files — the files sibling of `admin-contacts`).
    // A dumb renderer of the shared `WebdavPolicyMachine`
    // (`fauna_client_mail_settings::webdav_policy`); self-wires from the
    // registered client like the contacts page. Child name `admin-files` is
    // the nav-by-id target. ---
    let admin_files_page = crate::settings::admin_files::build_admin_files_page();
    stack.add_titled(
        &admin_files_page,
        Some("admin-files"),
        admin::files_page::TITLE,
    );

    // --- Web sub-page (`admin-web`: the nest-wide apex-actor designation,
    // web-content-hosting.md § Admin apex hosting). Self-wires from the
    // registered client like the mail pages. Child name `admin-web` is the
    // nav-by-id target. ---
    let admin_web_page = crate::settings::admin_web::build_admin_web_page();
    stack.add_titled(&admin_web_page, Some("admin-web"), admin::web_page::TITLE);

    // --- Bridges-pending sub-page (I3 Phase H: admin approves enrolled mail
    // bridges; child name `admin-bridges-pending` is the nav-by-id target). ---
    let (
        bridges_pending_page,
        pending_bridges_list,
        approved_bridges_list,
        pending_bridges_error,
        bridges_read_gate,
    ) = build_bridges_pending_page();
    stack.add_titled(
        &bridges_pending_page,
        Some("admin-bridges-pending"),
        admin::bridges_pending::TITLE,
    );
    {
        // A visit re-reads the two lists, as the DNS page below does: the
        // sub-page outlives its first visit, so a list read that failed while
        // the nest was away would otherwise leave both sections saying *failed
        // to load* for good (admin.md § Errors & edge cases, *Controls wait for
        // their read*, Bridges).
        let client = Rc::clone(client);
        pending_bridges_list.connect_map(move |_| client.fetch_pending_bridges());
    }

    // --- DNS sub-page (unified DNS-management + domain-management page; child
    // name `admin-dns` is the nav-by-id target). The per-domain record matrix +
    // live red/green verdicts (dns-management.md § Manual + live verification),
    // PLUS domain add/remove/restore + the primary badge (decided 2026-05-25:
    // one domains surface; the settings "Email domains" section is removed).
    // Managed-mode controls are client-held: the manage-all master switch + the
    // held DNS-provider credential block drive the shared DnsManagementMachine
    // (`client-holds-provider-keys-not-nest`). ---
    // The page's two reads, shared with the forms built below so each submit
    // repaints from the same snapshots `render_admin_dns` paints the rows from.
    let last_local_domains: Rc<RefCell<Option<LocalDomainsSnapshot>>> = Rc::new(RefCell::new(None));
    let last_dns: Rc<RefCell<Option<DnsSnapshot>>> = Rc::new(RefCell::new(None));
    let (
        dns_page,
        dns_records_list,
        dns_records_error,
        dns_credentials_list,
        dns_manage_all_toggle,
        dns_manage_all_guard,
        dns_rename,
        dns_add_domain_warning,
        dns_add_domain_form,
        dns_adding_first_domain,
        dns_page_ui,
    ) = build_dns_page(client, &last_local_domains, &last_dns);
    stack.add_titled(&dns_page, Some("admin-dns"), admin::dns::TITLE);
    {
        // `render_admin_dns` leaves the rows alone while the page is off screen,
        // so a visit re-reads: the reply re-renders them from every cached fetch.
        let client = Rc::clone(client);
        dns_records_list.connect_map(move |_| client.fetch_local_domains());
    }

    // --- Aliases sub-page (`admin-aliases`): the admin-tier alias surface —
    // external forwarders (Kind 7) + (deferred) catch-all designation
    // (admin.md § 4). Child name `admin-aliases` is the nav-by-id target. ---
    let aliases = build_admin_aliases_page(client, &stack);
    stack.add_titled(
        &aliases.page,
        Some("admin-aliases"),
        // Nav label = `admin.aliases` ("Aliases"), the uniform cross-app nav
        // name (web +layout, apple AdminPage); the in-page heading keeps the
        // descriptive `aliases_page::TITLE` ("External Forwarders").
        admin::ALIASES,
    );

    // --- Custody-hosting sub-page (`admin-custody-hosting`): the nest-wide
    // held-for-others registry (account-data-plane.md § Two-sided bounds). No linux rail slot to follow — tui is the lead
    // app for this page — so it slots beside the other nest-wide registries,
    // before Logs, exactly where tui put it. Child name `admin-custody-hosting`
    // is the nav-by-id target; deliberately absent from ui.yaml's
    // `navigation.admin_pages` (reached the same way `admin-bridges-pending`
    // is, not through the canonical admin nav set). ---
    let (
        custody_hosting_page,
        custody_hosting_list,
        custody_hosting_header,
        custody_hosting_error,
        custody_hosting_status,
    ) = build_custody_hosting_page();
    stack.add_titled(
        &custody_hosting_page,
        Some("admin-custody-hosting"),
        admin::custody_hosting::TITLE,
    );

    // --- Logs sub-page (`admin-logs`): the nest's `fauna-log` ring fetched over
    // `fauna.admin.logs`, rendered with the same widget as the client's own
    // Settings → Logs page (observability.md § Surfaces). Child name `admin-logs`
    // is the nav-by-id target. ---
    let admin_logs = build_admin_logs_page(client);
    stack.add_titled(
        &admin_logs.page,
        Some("admin-logs"),
        admin::logs_page::TITLE,
    );

    // Entering `admin-logs` fetches the nest's ring and re-reads the audit
    // section — once per entry, as tui's page does (`admin/logs.rs`): what the
    // nest and its helpers logged since the admin last looked is what the page
    // is for. The ring used to be fetched only at admin login, so a page
    // entered later showed a snapshot from before the lines it was opened to
    // read.
    {
        let client = Rc::clone(client);
        stack.connect_visible_child_name_notify(move |s| {
            match s.visible_child_name().as_deref() {
                Some("admin-logs") => {
                    client.fetch_admin_logs();
                    client.fetch_admin_audit(None);
                }
                // The custody-hosting registry, likewise once per entry: a
                // member's ask deposited after the admin signed in is exactly
                // the row the page is opened to see, and a login-time read
                // never held it.
                Some("admin-custody-hosting") => client.fetch_custody_hosting(),
                _ => {}
            }
        });
    }

    content.append(&stack);
    stack.set_vexpand(true);

    // Left-align every page's content column (libadwaita centers it by default,
    // which leaves wide empty gutters on a maximized window). Mirrors the
    // settings shell.
    crate::views::layout::left_align_clamped_pages(&content);

    // The admin sidebar rail — `app.rs` swaps this into the split-view sidebar
    // slot while the admin view shows. `admin-nav-back` on top, then a vertical
    // icon+label nav list driving the same sub-stack: the vertical replacement
    // for the old horizontal StackSwitcher, so the admin nav no longer adds
    // horizontal width. Built via the shared `build_nav_rail` helper — the same
    // rail shape the settings shell uses (admin.md / settings.md § Navigation
    // model). (sub-stack child name, label, symbolic icon) per admin page, in
    // rail order; names + labels mirror the `add_titled` calls above.
    // (child name, label, icon, indent). The admin rail is flat — no nesting —
    // so every entry passes `false`.
    let admin_nav: [(&'static str, &'static str, &'static str, bool); 15] = [
        (
            "dashboard",
            admin::dashboard::TITLE,
            "view-grid-symbolic",
            false,
        ),
        (
            "users",
            admin::users_page::TITLE,
            "system-users-symbolic",
            false,
        ),
        (
            "settings",
            admin::settings_page::TITLE,
            "emblem-system-symbolic",
            false,
        ),
        (
            "admin-nest",
            admin::nest_page::TITLE,
            "applications-system-symbolic",
            false,
        ),
        (
            "admin-mail",
            admin::mail_page::TITLE,
            "mail-unread-symbolic",
            false,
        ),
        (
            "admin-mail-reports",
            admin::mail_reports_page::TITLE,
            "mail-send-receive-symbolic",
            false,
        ),
        (
            "admin-calendar",
            admin::calendar_page::TITLE,
            "x-office-calendar-symbolic",
            false,
        ),
        (
            "admin-contacts",
            admin::contacts_page::TITLE,
            "x-office-address-book-symbolic",
            false,
        ),
        (
            "admin-files",
            admin::files_page::TITLE,
            "folder-symbolic",
            false,
        ),
        (
            "admin-web",
            admin::web_page::TITLE,
            "network-server-symbolic",
            false,
        ),
        (
            "admin-bridges-pending",
            admin::bridges_pending::TITLE,
            "network-workgroup-symbolic",
            false,
        ),
        (
            "admin-dns",
            admin::dns::TITLE,
            "network-server-symbolic",
            false,
        ),
        (
            "admin-aliases",
            admin::ALIASES,
            "mail-forward-symbolic",
            false,
        ),
        (
            "admin-custody-hosting",
            admin::custody_hosting::TITLE,
            "network-server-symbolic",
            false,
        ),
        (
            "admin-logs",
            admin::logs_page::TITLE,
            "utilities-system-monitor-symbolic",
            false,
        ),
    ];
    // Row ids are `admin-nav-row[<page key>]`; three child names differ from
    // their ui.yaml page keys, the rest are their own keys.
    let admin_sidebar = crate::views::nav_rail::build_nav_rail(
        &nav_back,
        &admin_nav,
        &stack,
        ids::ADMIN_NAV_ROW,
        |child| {
            Some(crate::views::nav_rail::RailRowId::PageKey(match child {
                "dashboard" => "admin-dashboard",
                "users" => "admin-users",
                "settings" => "admin-settings",
                other => admin_nav.iter().map(|e| e.0).find(|n| *n == other)?,
            }))
        },
    );

    // Every entry to the Users, Settings and Aliases pages reads them again
    // (`admin.md` § Errors & edge cases, *Controls wait for their read*): the
    // shell edge (`refresh_admin_shell`) reads them only when the shell itself
    // is entered, never on a switch between its pages.
    let users_read = Rc::new(std::cell::Cell::new(false));
    {
        let reread: Rc<dyn Fn()> = {
            let client = Rc::clone(client);
            let offset = Rc::clone(&hub.users_offset);
            Rc::new(move || {
                client.fetch_admin_users_page(offset.get());
                client.fetch_admin_invite_codes();
                client.fetch_admin_invite_requests();
                client.fetch_admin_pending_actions();
                client.fetch_registration_mode();
            })
        };
        let on_map = Rc::clone(&reread);
        hub.page.connect_map(move |_| on_map());
        let read = Rc::clone(&users_read);
        crate::admin_reread::register_widget(
            "users",
            &hub.page,
            move || read.get(),
            move || reread(),
        );
    }
    {
        let reread: Rc<dyn Fn()> = {
            let client = Rc::clone(client);
            Rc::new(move || {
                client.fetch_admin_tiers();
                client.fetch_admin_membership_tiers();
                client.fetch_own_membership_tier_names();
            })
        };
        let on_map = Rc::clone(&reread);
        settings_page.connect_map(move |_| on_map());
        let read = Rc::clone(&tier_add_form.read);
        crate::admin_reread::register_widget(
            "settings",
            &settings_page,
            move || read.get(),
            move || reread(),
        );
    }
    {
        let client_map = Rc::clone(client);
        aliases
            .page
            .connect_map(move |_| client_map.fetch_forwarders());
        let read = Rc::clone(&aliases.forwarder_form.read);
        let client = Rc::clone(client);
        crate::admin_reread::register_widget(
            "admin-aliases",
            &aliases.page,
            move || crate::admin_reread::resolved(read.get()),
            move || client.fetch_forwarders(),
        );
    }
    {
        let read = Rc::clone(&bridges_read_gate.read);
        let client = Rc::clone(client);
        crate::admin_reread::register_widget(
            "admin-bridges-pending",
            &bridges_pending_page,
            move || crate::admin_reread::resolved(read.get()),
            move || client.fetch_pending_bridges(),
        );
    }

    let handles = AdminHandles {
        users_read,
        nav_back,
        sub_stack: stack.clone(),
        dashboard_stats_group: dashboard_handles.stats_group,
        dashboard_card_rows: Rc::new(RefCell::new(Vec::new())),
        dashboard_error: dashboard_handles.error,
        users_list_box: hub.users_list_box,
        users_page_count: hub.users_page_count,
        users_offset: hub.users_offset,
        users_total: hub.users_total,
        users_prev_page: hub.users_prev_page,
        users_next_page: hub.users_next_page,
        users_pagination: hub.users_pagination,
        invite_codes_list: hub.invite_codes_list,
        admit_guardian_select: hub.admit_guardian_select,
        invite_guardian_select: hub.invite_guardian_select,
        invite_copy_btn: hub.invite_copy_btn,
        minted_code: hub.minted_code,
        invite_requests_list: hub.invite_requests_list,
        pending_actions: hub.pending_actions,
        last_invite_requests: Rc::new(RefCell::new(None)),
        users_take_over: Rc::new(TakeOverArm::default()),
        tier_names: hub.tier_names,
        tier_gate: hub.tier_gate,
        users_action_error: hub.users_action_error,
        registration_readonly_label: hub.registration_readonly_label,
        registration_editable_box: hub.registration_editable_box,
        registration_mode_select: hub.registration_mode_select,
        registration_max_free_users_input: hub.registration_max_free_users_input,
        registration_age_verification_toggle: hub.registration_age_verification_toggle,
        registration_age_verification_persisted: hub.registration_age_verification_persisted,
        settings_tiers_list,
        tier_add_form,
        membership_tiers_list,
        own_membership_tier_names: Rc::new(RefCell::new(Vec::new())),
        last_membership_tiers: Rc::new(RefCell::new(None)),
        svc_pairing_toggle: nest.pairing_toggle,
        svc_pairing_status: nest.pairing_status,
        svc_pairing_guard: nest.pairing_guard,
        serving_port_entry: nest.serving_port_entry,
        serving_port_hint: nest.serving_port_hint,
        region_status: nest.region_status,
        region_authority: nest.region_authority,
        region_staleness: nest.region_staleness,
        region_entry: nest.region_entry,
        region_withdraw: nest.region_withdraw,
        nest_drafts: nest.drafts,
        web_origin: nest.web_origin,
        web_origin_view: nest.web_origin_view,
        update_channel_radios: nest.update_channel_radios,
        update_channel_descs: nest.update_channel_descs,
        update_channel_status: nest.update_channel_status,
        update_channel_save: nest.update_channel_save,
        os_maintenance_status: nest.os_maintenance_status,
        os_updates_count: nest.os_updates_count,
        os_restart_now_button: nest.os_restart_now_button,
        seed_rotate_confirm_box: nest.seed_rotate_confirm_box,
        seed_rotate_roster_box: nest.seed_rotate_roster_box,
        seed_rotate_reason: nest.seed_rotate_reason,
        seed_rotate_confirm_button: nest.seed_rotate_confirm_button,
        seed_rotate_status: nest.seed_rotate_status,
        seed_rotate_confirm: nest.seed_rotate_confirm,
        oauth: nest.oauth,
        takedown_status: nest.takedown_status,
        nest_error: nest.error_label,
        custody_hosting_list,
        custody_hosting_header,
        custody_hosting_error,
        custody_hosting_status,
        custody_hosting_confirm: Rc::new(RefCell::new(None)),
        custody_hosting_last: Rc::new(RefCell::new(None)),
        pending_bridges_list,
        approved_bridges_list,
        pending_bridges_error,
        bridges_read_gate,
        dns_records_list,
        dns_records_error,
        dns_credentials_list,
        dns_manage_all_toggle,
        dns_manage_all_guard,
        dns_rename,
        dns_add_domain_warning,
        dns_add_domain_form,
        dns_adding_first_domain,
        dns_page_ui,
        last_local_domains,
        last_dns,
        picker_users: Rc::new(RefCell::new(None)),
        forwarders_list: aliases.forwarders_list,
        forwarder_add_domain: aliases.forwarder_add_domain,
        forwarders_action_error: aliases.forwarders_action_error,
        forwarder_form: aliases.forwarder_form,
        admin_logs_ctx: admin_logs.ctx,
        admin_logs_error: admin_logs.error_label,
        admin_audit_ctx: admin_logs.audit,
    };

    (content, admin_sidebar, handles)
}

// ---------------------------------------------------------------------------
// Users hub (`admin-users`) — five sections: Pending requests / Registration /
// Admit / Invite / Users (admin.md § Users). Built once in `build_users_hub`; the section bodies
// (lists, mint form) are updated from typed `Admin*` replies via the
// `update_*` functions further down.
// ---------------------------------------------------------------------------

/// Nest-seeded default tiers (`db/migrations.rs` SEED_TIERS). The tier pickers
/// cycle through these until the `fauna.admin.tiers.list` reply arrives
/// (`AdminTiersLoaded` then overwrites `tier_names`); the tier is the
/// quota (admin.md § Users — there is no separate per-user quota control).
const DEFAULT_TIERS: &[&str] = &["free", "personal", "community"];

/// Users-section page size for `fauna.admin.users.list` (admin.md § Users —
/// pagination math is `limit`/`offset`). Matches the nest default (50,
/// `admin_ws_handlers::list_handler`), so the no-limit initial fetch and an
/// explicit-limit paged fetch return the same first page.
pub const USERS_PAGE_SIZE: i64 = 50;

/// Handles for the consolidated `admin-users` hub, threaded into `AdminHandles`.
struct UsersHubHandles {
    page: gtk::Box,
    users_list_box: gtk::ListBox,
    users_page_count: gtk::Label,
    users_offset: Rc<std::cell::Cell<i64>>,
    users_total: Rc<std::cell::Cell<i64>>,
    users_prev_page: gtk::Button,
    users_next_page: gtk::Button,
    users_pagination: gtk::Label,
    invite_codes_list: gtk::ListBox,
    admit_guardian_select: GuardianSelect,
    invite_guardian_select: GuardianSelect,
    invite_copy_btn: gtk::Button,
    minted_code: Rc<RefCell<String>>,
    invite_requests_list: gtk::ListBox,
    pending_actions: super::admin_pending_actions::PendingActionsSection,
    tier_names: Rc<RefCell<Vec<String>>>,
    tier_gate: Rc<TierGate>,
    users_action_error: gtk::Label,
    registration_readonly_label: gtk::Label,
    registration_editable_box: gtk::Box,
    registration_mode_select: gtk::DropDown,
    registration_max_free_users_input: gtk::Entry,
    registration_age_verification_toggle: gtk::Switch,
    registration_age_verification_persisted: Rc<std::cell::Cell<bool>>,
}

/// A **guardian picker** — the two admission surfaces of the family-safety
/// client surface (`family-safety.md` § App surface → Admission surfaces):
/// `admin-users-invite-guardian-select` (mint form) and
/// `invite-request-row-guardian-select` (per pending-request row). Both default
/// to "None" (an ordinary, unsupervised admission).
///
/// A `gtk::DropDown` over a `gtk::StringList` whose **display labels** are what
/// `driver.select` matches (the e2e passes a user's label/handle), plus an
/// index-aligned actor-id table read at submit time. Options: "None" at index 0,
/// then one entry per **non-suspended** user — the filter is UX only; the nest
/// re-validates the guardian (exists / not suspended / not itself supervised /
/// ≠ the admitted actor) inside the admission transaction.
#[derive(Clone)]
pub struct GuardianSelect {
    dd: gtk::DropDown,
    /// Index-aligned with the DropDown model: `None` at 0 ("None"), then one
    /// actor id per listed user.
    actors: Rc<RefCell<Vec<Option<Vec<u8>>>>>,
    /// Set while [`Self::populate`] swaps the model — the swap passes through
    /// "None" before the selection is restored, which must not read as the
    /// admin clearing the guardian ([`Self::connect_changed`]).
    populating: Rc<std::cell::Cell<bool>>,
}

impl GuardianSelect {
    /// Build the picker with only its "None" option — [`Self::populate`] fills in
    /// the users when `fauna.admin.users.list` lands (the two callers' build
    /// order vs. the users fetch is not guaranteed).
    fn new(testid: &str) -> Self {
        let dd = gtk::DropDown::from_strings(&[admin::users_page::GUARDIAN_NONE]);
        dd.add_css_class("flat");
        dd.set_selected(0);
        crate::testid::set_test_id(&dd, testid);
        Self {
            dd,
            actors: Rc::new(RefCell::new(vec![None])),
            populating: Rc::new(std::cell::Cell::new(false)),
        }
    }

    /// Rebuild the option list from every account on the nest
    /// ([`AdminHandles::picker_users`] — never the Users page on screen),
    /// preserving the current selection by actor id when it is still listed.
    fn populate(&self, users: Option<&[fauna_client_admin::AdminUser]>) {
        let previous = self.selected();

        let mut labels: Vec<String> = vec![admin::users_page::GUARDIAN_NONE.to_string()];
        let mut actors: Vec<Option<Vec<u8>>> = vec![None];
        for u in users.unwrap_or_default() {
            if u.suspended {
                continue;
            }
            labels.push(fauna_client_admin::admin_picker_option(u));
            actors.push(Some(u.actor_id.to_vec()));
        }

        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.populating.set(true);
        self.dd.set_model(Some(&gtk::StringList::new(&refs)));
        let restored = previous
            .and_then(|id| actors.iter().position(|a| a.as_deref() == Some(&id[..])))
            .unwrap_or(0);
        *self.actors.borrow_mut() = actors;
        self.dd.set_selected(restored as u32);
        self.populating.set(false);
        // One settled notification for the restored selection — a guardian
        // that is no longer listed reads as cleared, exactly once.
        self.dd.notify("selected");
    }

    /// Call `on_change(guardian_selected)` whenever the selection settles on a
    /// new option (never mid-[`Self::populate`]). Captures the shared actor
    /// table, not `self`, so the DropDown holds no reference cycle to itself.
    fn connect_changed(&self, on_change: impl Fn(bool) + 'static) {
        let actors = Rc::clone(&self.actors);
        let populating = Rc::clone(&self.populating);
        self.dd.connect_selected_notify(move |d| {
            if populating.get() {
                return;
            }
            let selected = actors
                .borrow()
                .get(d.selected() as usize)
                .is_some_and(Option::is_some);
            on_change(selected);
        });
    }

    /// The selected guardian's actor id — `None` for the "None" option (an
    /// ordinary admission), which is what the shared `AdminClient`'s
    /// `guardian_actor: Option<Vec<u8>>` arg then carries.
    fn selected(&self) -> Option<Vec<u8>> {
        self.actors
            .borrow()
            .get(self.dd.selected() as usize)
            .cloned()
            .flatten()
    }

    fn widget(&self) -> &gtk::DropDown {
        &self.dd
    }
}

/// An **age-band picker** — the two age-band admission surfaces
/// (`family-safety.md` § App surface → *Age-band surfaces*):
/// `admin-users-invite-age-band-select` (mint form) and the indexed
/// `invite-request-row-age-band-select` (per pending-request row).
///
/// The model holds the shared catalog's option VALUES
/// (`fauna_client_admin::age_band_options` — `not-set` + the four wire
/// tokens, in `AgeBand::ORDER`), so `select()`/`text_of()` speak the value
/// contract `actions/admin.py` drives; a display `ClosureExpression` paints
/// the localized label (the `build_registration_mode_dropdown` split, in its
/// lighter shape). No band vocabulary is spelled here. **Enabled only while a
/// guardian is selected, reset to `not-set` when the guardian is cleared**
/// ([`Self::follow_guardian`]) — the nest refuses a band without a guardian,
/// and that refusal stays the authority; this gate is UX.
#[derive(Clone)]
pub struct AgeBandSelect {
    dd: gtk::DropDown,
}

impl AgeBandSelect {
    /// Build the picker preselected at `initial` (an option value — `not-set`,
    /// or the applicant's claim via `claimed_age_band_option`).
    fn new(testid: &str, initial: &str) -> Self {
        let values = age_band_option_values();
        let refs: Vec<&str> = values.iter().map(String::as_str).collect();
        let dd = gtk::DropDown::builder()
            .model(&gtk::StringList::new(&refs))
            .build();
        dd.add_css_class("flat");
        let label_expr = gtk::ClosureExpression::new::<String>(
            &[] as &[gtk::Expression],
            gtk::glib::closure!(|item: gtk::StringObject| {
                age_band_option_label(item.string().as_str())
            }),
        );
        dd.set_expression(Some(&label_expr));
        crate::testid::set_test_id(&dd, testid);
        let select = Self { dd };
        select.set_value(initial);
        select
    }

    fn set_value(&self, value: &str) {
        if let Some(i) = age_band_option_values().iter().position(|v| v == value) {
            self.dd.set_selected(i as u32);
        }
    }

    /// The typed band the picker names — `None` for `not-set` (and anything
    /// the shared vocabulary cannot name).
    fn selected(&self) -> Option<fauna_protocol::age::AgeBand> {
        dropdown_wire_value(&self.dd)
            .as_deref()
            .and_then(fauna_client_admin::age_band_from_option_value)
    }

    /// Gate this picker on `guardian`: sensitive only while a guardian is
    /// selected (and `enabled` — a decided request row stays inert), reset to
    /// `not-set` whenever the guardian is cleared, so a stale band can never
    /// ride a now-unsupervised admission.
    fn follow_guardian(&self, guardian: &GuardianSelect, enabled: bool) {
        self.paint(enabled, guardian.selected().is_some());
        let band = self.clone();
        guardian.connect_changed(move |selected| {
            if !selected {
                band.set_value(fauna_client_admin::AGE_BAND_NOT_SET_VALUE);
            }
            band.paint(enabled, selected);
        });
    }

    /// Paint the picker from the shared answer
    /// (`fauna_client_admin::age_band_possibility`; `admin.md` § 2 → *What a
    /// row offers*): blocked, its reason on the tooltip, until a guardian is
    /// picked. A decided request row (`enabled` false) stays inert on top.
    fn paint(&self, enabled: bool, guardian_selected: bool) {
        crate::possible::paint(
            &self.dd,
            None,
            fauna_client_admin::age_band_possibility(guardian_selected),
        );
        if !enabled {
            self.dd.set_sensitive(false);
        }
    }

    /// The band an admission sends, asking the shared answer again: `None`
    /// unless a guardian is picked (the nest refuses a band without one).
    fn asked(&self, guardian_selected: bool) -> Option<fauna_protocol::age::AgeBand> {
        fauna_client_admin::age_band_possibility(guardian_selected)
            .is_possible()
            .then(|| self.selected())
            .flatten()
    }

    fn widget(&self) -> &gtk::DropDown {
        &self.dd
    }
}

/// The age-band pickers' option values, in the shared catalog's order.
fn age_band_option_values() -> Vec<String> {
    fauna_client_admin::age_band_options()
        .into_iter()
        .map(|o| o.value)
        .collect()
}

/// The localized label the shared catalog pairs with an option value.
fn age_band_option_label(value: &str) -> String {
    fauna_client_admin::age_band_options()
        .into_iter()
        .find(|o| o.value == value)
        .map(|o| o.label.resolve(crate::i18n::strings::lookup))
        .unwrap_or_else(|| value.to_string())
}

/// The tier a `gtk::DropDown` tier picker currently shows, i.e. its selected
/// `StringObject`'s string. `None` when nothing is selected (empty model).
fn dropdown_tier(dd: &gtk::DropDown) -> Option<String> {
    dd.selected_item()
        .and_then(|o| o.downcast::<gtk::StringObject>().ok())
        .map(|s| s.string().to_string())
}

/// Build a tier picker as a native `gtk::DropDown` over `tier_names`, with
/// `initial` preselected. Changing the selection invokes `on_select(new_tier)`.
/// The in-process automation agent actuates a `DropDown` by display label
/// (`driver.select`), so a real dropdown is now drivable headless — replacing
/// the old cycle-button work-around. `on_select` is wired *after* the initial
/// selection so building a row at its current tier doesn't spuriously fire it
/// (which, for the live Users picker, would re-apply the same tier each render).
fn build_tier_select_dropdown(
    testid: &str,
    initial: &str,
    tier_names: &Rc<RefCell<Vec<String>>>,
    on_select: impl Fn(&str) + 'static,
) -> gtk::DropDown {
    let names = tier_names.borrow();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let dd = gtk::DropDown::from_strings(&refs);
    dd.add_css_class("flat");
    if let Some(i) = names.iter().position(|t| t == initial) {
        dd.set_selected(i as u32);
    }
    drop(names);
    crate::testid::set_test_id(&dd, testid);
    let tier_names = Rc::clone(tier_names);
    dd.connect_selected_notify(move |d| {
        if let Some(tier) = tier_names.borrow().get(d.selected() as usize) {
            on_select(tier);
        }
    });
    dd
}

/// The registration-mode select's option catalog (wire value + localized
/// label, in display order) — the shared `fauna_client_admin::registration_mode_options`
/// (`public-mode.md` § Registration Modes; `admin.md` § Where logic lives).
/// Resolved once at dropdown-build time. This list's wire values literally
/// drive the `DropDown`'s model (`build_registration_mode_dropdown`), so
/// `select()`/`text_of()` (`automation/{agent,find}.rs`) — which read/write the
/// model's `StringObject` text, never the custom factory's rendered label — speak
/// the wire-value contract the e2e driver requires
/// (`tests/e2e-unified/actions/admin.py::registration_mode`) with zero
/// automation-layer changes.
fn registration_mode_options() -> Vec<(String, String)> {
    fauna_client_admin::registration_mode_options()
        .into_iter()
        .map(|o| (o.value, o.label.resolve(crate::i18n::strings::lookup)))
        .collect()
}

/// The wire value the registration-mode `DropDown`'s model currently shows — its
/// selected `StringObject`'s string (`"open"` / `"invite_required"` /
/// `"closed"`), NEVER the localized label the custom factory renders. `None`
/// when nothing is selected (empty model). The registration-section twin of
/// `dropdown_tier`, kept separate because the two pickers' display-vs-value
/// relationship differs (tier: display == value; registration mode: they
/// deliberately diverge — see `build_registration_mode_dropdown`).
fn dropdown_wire_value(dd: &gtk::DropDown) -> Option<String> {
    dd.selected_item()
        .and_then(|o| o.downcast::<gtk::StringObject>().ok())
        .map(|s| s.string().to_string())
}

/// Build the registration-mode `DropDown`: the model holds the WIRE VALUES
/// (`registration_mode_options`) — so `select()`/`text_of()` naturally speak
/// the wire-value contract the e2e driver requires, as `dropdown_wire_value`'s
/// doc explains — while a custom `gtk::SignalListItemFactory` renders the
/// localized label (resolved once, into the closure) for the human-visible
/// dropdown (both the closed-state button and the popup rows: `set_factory`
/// covers both unless a separate `list_factory` is set, which this doesn't do).
/// This is the first select on this page where the display string differs from
/// the dispatch value — every other `DropDown` here (`build_tier_select_dropdown`,
/// `GuardianSelect`) has display == value. It was also the first on linux when
/// written; the split is now the app-wide idiom for any picker whose wire value
/// and label diverge (`views/devices_folders/folders.rs`, `views/media/mod.rs`,
/// `views/feed/feed_list.rs::build_rule_type_dropdown`, …), most of them via a
/// display `ClosureExpression` rather than a full factory — reach for that
/// lighter shape unless, as here, the rows need real widgets.
///
/// `connect_setup`/`connect_bind` take `&glib::Object` (not `&gtk::ListItem`)
/// under the `v4_8` GTK feature this crate's `v4_12` pin implies — downcast to
/// `gtk::ListItem` inside each callback, matching the vendored gtk4-rs 0.9.7
/// signature (verified against `Cargo.lock`'s pinned version before writing this).
fn build_registration_mode_dropdown() -> gtk::DropDown {
    let options = registration_mode_options();
    let wire_values: Vec<&str> = options.iter().map(|(v, _)| v.as_str()).collect();
    let model = gtk::StringList::new(&wire_values);
    let dd = gtk::DropDown::new(Some(model), gtk::Expression::NONE);
    dd.add_css_class("flat");

    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, obj| {
        let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let label = gtk::Label::new(None);
        label.set_halign(gtk::Align::Start);
        list_item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, obj| {
        let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let wire = list_item
            .item()
            .and_then(|o| o.downcast::<gtk::StringObject>().ok())
            .map(|s| s.string().to_string())
            .unwrap_or_default();
        if let Some(label) = list_item
            .child()
            .and_then(|w| w.downcast::<gtk::Label>().ok())
        {
            let text = options
                .iter()
                .find(|(v, _)| *v == wire)
                .map(|(_, l)| l.as_str())
                .unwrap_or(&wire);
            label.set_text(text);
        }
    });
    dd.set_factory(Some(&factory));

    crate::testid::set_test_id(&dd, ids::ADMIN_USERS_REGISTRATION_MODE_SELECT);
    dd
}

/// A section container with a heading label that carries `section_testid` (one
/// of the `admin-users-*-section` view IDs). The id rides the heading **label**,
/// not the `gtk::Box`: a bare container's accessible name/description is not
/// exposed to AT-SPI (only a `gtk::Label`/`gtk::Button`/`gtk::ListBoxRow` is),
/// so the e2e driver can only `wait_for`/`is_visible` the section when its anchor
/// is a label — the same anchor-on-a-label pattern as `quota-section`
/// (`views/status.rs`). The visible heading IS the section's anchor.
fn build_section(section_testid: &str, heading_text: &str) -> gtk::Box {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 0);
    section.set_margin_top(8);

    let heading = gtk::Label::new(Some(heading_text));
    heading.add_css_class("title-4");
    heading.set_halign(gtk::Align::Start);
    heading.set_margin_start(12);
    heading.set_margin_top(8);
    heading.set_margin_bottom(4);
    crate::testid::set_test_id(&heading, section_testid);
    section.append(&heading);

    section
}

fn build_users_hub(client: &Rc<FaunaClient>) -> UsersHubHandles {
    let tier_names = Rc::new(RefCell::new(
        DEFAULT_TIERS
            .iter()
            .map(|t| t.to_string())
            .collect::<Vec<_>>(),
    ));
    // Pagination state (admin.md § Users — `limit`/`offset` on `users.list`).
    let users_offset = Rc::new(std::cell::Cell::new(0i64));
    let users_total = Rc::new(std::cell::Cell::new(0i64));

    // The hub's dedicated error surface is `admin-users-action-error` (admin.md
    // § Users / § Errors), NOT the generic `error-message` — ui.yaml scopes only
    // `admin-users-action-error` on this page. Hidden until a Users-section action
    // fails (the `app.rs` `ActionResult::Failed` routing populates it, plus the
    // Registration section's own client-side cap-validation guard below). Built
    // early (not where it's appended to `outer`) so the Section 2 save handler can
    // capture it.
    let users_action_error = gtk::Label::new(None);
    users_action_error.set_visible(false);
    users_action_error.set_wrap(true);
    users_action_error.set_halign(gtk::Align::Start);
    users_action_error.set_margin_start(12);
    users_action_error.set_margin_end(12);
    users_action_error.set_margin_bottom(8);
    users_action_error.add_css_class("error");
    crate::testid::set_test_id(&users_action_error, ids::ADMIN_USERS_ACTION_ERROR);

    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

    // Visible page heading.
    let heading = gtk::Label::new(Some(admin::users_page::TITLE));
    heading.add_css_class("title-2");
    heading.set_margin_top(16);
    heading.set_margin_bottom(4);
    heading.set_margin_start(12);
    heading.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&heading, ids::ADMIN_USERS_HEADING);
    outer.append(&heading);

    let scroll_body = gtk::Box::new(gtk::Orientation::Vertical, 0);

    // ── Section 1: Pending requests ──────────────────────────────────────────
    let requests_section = build_section(
        "admin-users-requests-section",
        admin::users_page::SECTION_REQUESTS,
    );
    let invite_requests_list = gtk::ListBox::new();
    invite_requests_list.set_selection_mode(gtk::SelectionMode::None);
    invite_requests_list.add_css_class("boxed-list");
    invite_requests_list.set_margin_start(8);
    invite_requests_list.set_margin_end(8);
    crate::testid::set_test_id(&invite_requests_list, ids::ADMIN_INVITE_REQUESTS_LIST);
    let requests_placeholder = adw::StatusPage::builder()
        .title(admin::invite_requests_page::EMPTY)
        .icon_name("mail-unread-symbolic")
        .build();
    invite_requests_list.set_placeholder(Some(&requests_placeholder));
    requests_section.append(&invite_requests_list);
    scroll_body.append(&requests_section);

    // ── Section 2: Registration ──────────────────────────────────────────────
    // The nest's registration posture (open / invite_required / closed) plus the
    // orthogonal free-tier ceiling, saved together by ONE
    // `fauna.admin.set_registration_mode` call (admin.md § 2 Users → Section 2 —
    // Registration). A `None`/unparseable mode from `fauna.setup.status` is NEVER
    // coerced to a guessed variant — the whole editable block disappears and a
    // read-only i18n message takes its place instead (public-mode.md §
    // Registration Modes + Implementation status today), matching web's
    // `registrationMode === null` branch. Both widgets below start hidden; the
    // real state is set by `set_registration_mode` (views/admin.rs) once
    // `RegistrationModeLoaded` lands (app.rs wires the fetch on admin-status).
    let registration_section = build_section(
        "admin-users-registration-section",
        admin::users_page::SECTION_REGISTRATION,
    );

    let registration_readonly_label = gtk::Label::new(None);
    registration_readonly_label.set_wrap(true);
    registration_readonly_label.set_halign(gtk::Align::Start);
    registration_readonly_label.set_margin_start(12);
    registration_readonly_label.set_margin_bottom(8);
    registration_readonly_label.add_css_class("dim-label");
    registration_readonly_label.set_visible(false);
    // The read-only reading carries the select's id, as tui's label does: the
    // dropdown sits in the hidden editable box then, so the driver's read of
    // `admin-users-registration-mode-select` lands on the explainer naming the
    // raw mode — never on a stale known selection.
    crate::testid::set_test_id(
        &registration_readonly_label,
        ids::ADMIN_USERS_REGISTRATION_MODE_SELECT,
    );
    registration_section.append(&registration_readonly_label);

    let registration_editable_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    registration_editable_box.set_margin_start(12);
    registration_editable_box.set_margin_end(12);
    registration_editable_box.set_margin_bottom(8);
    registration_editable_box.set_visible(false);

    let registration_mode_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let registration_mode_label = gtk::Label::new(Some(admin::users_page::REGISTRATION_MODE_LABEL));
    registration_mode_label.set_halign(gtk::Align::Start);
    registration_mode_row.append(&registration_mode_label);
    let registration_mode_select = build_registration_mode_dropdown();
    registration_mode_row.append(&registration_mode_select);
    registration_editable_box.append(&registration_mode_row);

    let registration_cap_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let registration_cap_label = gtk::Label::new(Some(admin::users_page::MAX_FREE_USERS_LABEL));
    registration_cap_label.set_halign(gtk::Align::Start);
    registration_cap_row.append(&registration_cap_label);
    let registration_max_free_users_input = gtk::Entry::new();
    registration_max_free_users_input.set_width_chars(8);
    crate::testid::set_test_id(
        &registration_max_free_users_input,
        ids::ADMIN_USERS_MAX_FREE_USERS_INPUT,
    );
    registration_cap_row.append(&registration_max_free_users_input);
    registration_editable_box.append(&registration_cap_row);

    let registration_cap_hint = gtk::Label::new(Some(admin::users_page::MAX_FREE_USERS_HINT));
    registration_cap_hint.add_css_class("dim-label");
    registration_cap_hint.set_halign(gtk::Align::Start);
    registration_editable_box.append(&registration_cap_hint);

    // The age require-knob (`family-safety.md` § App surface → *Age-band
    // surfaces*; `admin.md` § 2 Users → Registration): a DRAFT seeded from
    // `fauna.setup.status` (`set_registration_mode`), committed only by the
    // section's save below. The driver reads it as `on`/`off` via the `state`
    // marker, re-marked in the same turn the switch flips.
    let registration_age_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let registration_age_label =
        gtk::Label::new(Some(admin::users_page::AGE_VERIFICATION_REQUIRED_LABEL));
    registration_age_label.set_halign(gtk::Align::Start);
    registration_age_label.set_hexpand(true);
    registration_age_label.set_wrap(true);
    registration_age_row.append(&registration_age_label);
    let registration_age_verification_toggle =
        gtk::Switch::builder().valign(gtk::Align::Center).build();
    crate::testid::set_test_id(
        &registration_age_verification_toggle,
        ids::ADMIN_USERS_REGISTRATION_AGE_VERIFICATION_TOGGLE,
    );
    mark_switch_state(&registration_age_verification_toggle);
    registration_age_verification_toggle.connect_active_notify(mark_switch_state);
    registration_age_row.append(&registration_age_verification_toggle);
    registration_editable_box.append(&registration_age_row);
    let registration_age_verification_persisted = Rc::new(std::cell::Cell::new(false));

    let registration_save = gtk::Button::with_label(admin::users_page::REGISTRATION_SAVE);
    registration_save.add_css_class("suggested-action");
    registration_save.set_halign(gtk::Align::End);
    crate::testid::set_test_id(
        &registration_save,
        ids::ADMIN_USERS_REGISTRATION_SAVE_BUTTON,
    );
    // tui's `admin::Action::SaveRegistration`.
    crate::offline_gate::declare_wire_kind(&registration_save, "fauna.admin.set_registration_mode");
    registration_editable_box.append(&registration_save);

    registration_section.append(&registration_editable_box);
    scroll_body.append(&registration_section);

    // The save is painted from the shared draft predicate over the cap draft
    // (`admin.md` § Errors & edge cases, *A form's submit is live only for a
    // draft the nest would accept*): blank or a whole number. The section's
    // read gate is its visibility — the editable box shows only once the
    // posture read resolved. Repainted on every keystroke, the seed included.
    {
        let save = registration_save.clone();
        let paint = move |entry: &gtk::Entry| {
            crate::possible::paint(
                &save,
                None,
                fauna_client_admin::registration_ceiling_possibility(&entry.text()),
            );
        };
        paint(&registration_max_free_users_input);
        registration_max_free_users_input.connect_changed(paint);
    }

    // Save → ask the same predicate again (a refusal reads on
    // `admin-users-action-error`, nothing is sent), then dispatch mode + cap
    // TOGETHER — the nest re-read after success (`RegistrationModeSaved` →
    // `fetch_registration_mode`) is the only confirmation (admin.md § 2
    // specifies no separate confirmation element).
    {
        let client_ref = Rc::clone(client);
        let mode_dd = registration_mode_select.clone();
        let cap_entry = registration_max_free_users_input.clone();
        let age_toggle = registration_age_verification_toggle.clone();
        let age_persisted = Rc::clone(&registration_age_verification_persisted);
        let error_label = users_action_error.clone();
        registration_save.connect_clicked(move |_| {
            // The DropDown's model only ever holds the three wire values (built by
            // `build_registration_mode_dropdown`), and the save button is only
            // reachable while the section is in its editable state — so this
            // always resolves; the `None` arm is unreachable defensiveness, not a
            // real path (never send a guessed mode — public-mode.md's rule).
            let Some(wire_mode) = dropdown_wire_value(&mode_dd) else {
                return;
            };
            let raw_cap = cap_entry.text();
            if crate::possible::refused_at_press(
                &fauna_client_admin::registration_ceiling_possibility(&raw_cap),
                &error_label,
            ) {
                return;
            }
            let Ok(cap) = fauna_client_admin::parse_registration_ceiling(&raw_cap) else {
                return;
            };
            render_page_error(&error_label, None);
            // The knob rides this save only when it changed — an unchanged
            // knob sends nothing (one gesture, no half-saved section).
            let age_draft = age_toggle.is_active();
            let age_verification = (age_draft != age_persisted.get()).then_some(age_draft);
            client_ref.set_registration_mode(wire_mode, cap, age_verification);
        });
    }

    // ── Section 3: Admit (direct admission — `fauna.admin.users.create`, the
    // third account-creation path, `public-mode.md` § Registration & Identity;
    // user-approved 2026-08-15; tui's `admin/users.rs::admit_section` is the
    // reference). The admin types a known actor id, names the handle the actor
    // is admitted under (a blank handle admits the deliberate handle-less
    // state — there is no set-later, only `fauna.admin.users.clear_handle`),
    // picks a tier ("admission is always choosing a tier"), and admits — one
    // `AdminClient::users_create` call. The form stays populated on both
    // success and failure (tui's own idiom: nothing here clears the drafts);
    // success feedback is the new row appearing in the Users-section refetch.
    let admit_section = build_section(
        "admin-users-admit-section",
        admin::users_page::SECTION_ADMIT,
    );

    let admit_actor_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let admit_actor_label = gtk::Label::new(Some(admin::users_page::ADMIT_ACTOR_LABEL));
    admit_actor_label.set_halign(gtk::Align::Start);
    admit_actor_row.append(&admit_actor_label);
    let admit_actor_input = gtk::Entry::new();
    admit_actor_input.set_hexpand(true);
    crate::testid::set_test_id(&admit_actor_input, ids::ADMIN_USERS_ADMIT_ACTOR_INPUT);
    admit_actor_row.append(&admit_actor_input);
    admit_section.append(&admit_actor_row);

    let admit_handle_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let admit_handle_label = gtk::Label::new(Some(admin::users_page::ADMIT_HANDLE_LABEL));
    admit_handle_label.set_halign(gtk::Align::Start);
    admit_handle_row.append(&admit_handle_label);
    let admit_handle_input = gtk::Entry::new();
    admit_handle_input.set_hexpand(true);
    crate::testid::set_test_id(&admit_handle_input, ids::ADMIN_USERS_ADMIT_HANDLE_INPUT);
    admit_handle_row.append(&admit_handle_input);
    admit_section.append(&admit_handle_row);

    let admit_tier_select = build_tier_select_dropdown(
        ids::ADMIN_USERS_ADMIT_TIER_SELECT,
        DEFAULT_TIERS[0],
        &tier_names,
        |_| {},
    );
    admit_section.append(&admit_tier_select);

    // Guardian for a supervised admission (`family-safety.md` § App surface →
    // Admission surfaces); defaults to "None", populated by
    // `refresh_guardian_pickers`. The band beside it follows the guardian
    // (`account-age-band.md` § App surface → *Age-band surfaces*).
    let admit_guardian_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let admit_guardian_caption = gtk::Label::new(Some(admin::users_page::GUARDIAN_LABEL));
    admit_guardian_caption.set_halign(gtk::Align::Start);
    admit_guardian_row.append(&admit_guardian_caption);
    let admit_guardian_select = GuardianSelect::new(ids::ADMIN_USERS_ADMIT_GUARDIAN_SELECT);
    admit_guardian_row.append(admit_guardian_select.widget());
    admit_section.append(&admit_guardian_row);

    let admit_age_band_select = AgeBandSelect::new(
        ids::ADMIN_USERS_ADMIT_AGE_BAND_SELECT,
        fauna_client_admin::AGE_BAND_NOT_SET_VALUE,
    );
    admit_age_band_select.follow_guardian(&admit_guardian_select, true);
    admit_section.append(admit_age_band_select.widget());

    let admit_button = gtk::Button::with_label(admin::users_page::ADMIT_BUTTON);
    admit_button.add_css_class("suggested-action");
    admit_button.set_halign(gtk::Align::End);
    crate::testid::set_test_id(&admit_button, ids::ADMIN_USERS_ADMIT_BUTTON);
    // tui's `admin::Action::AdmitUser`.
    crate::offline_gate::declare_wire_kind(&admit_button, "fauna.admin.users.create");
    admit_section.append(&admit_button);

    scroll_body.append(&admit_section);

    // Admit → client-side 64-hex actor validation (mirrors tui's
    // `admin_mutation`: a malformed id is a user error, never dispatched — the
    // nest would refuse it anyway, and failing local keeps the message
    // actionable), a blank handle ⇒ `None` (the handle-less admission), then
    // one `fauna.admin.users.create` call. Success re-render is the Users
    // section's own `AdminUserUpdated` refetch (shared with tier-change/evict).
    {
        let client_ref = Rc::clone(client);
        let actor_entry = admit_actor_input.clone();
        let handle_entry = admit_handle_input.clone();
        let tier_dd = admit_tier_select.clone();
        let guardian_dd = admit_guardian_select.clone();
        let band_dd = admit_age_band_select.clone();
        let error_label = users_action_error.clone();
        let asked_tiers = Rc::clone(&tier_names);
        admit_button.connect_clicked(move |_| {
            // The tier gate, asked again (`TierGate`).
            if !fauna_client_admin::tier_pick_possibility(&asked_tiers.borrow()).is_possible() {
                return;
            }
            // The draft gate, asked again: a malformed key reads on
            // `admin-users-action-error` and nothing is sent.
            let raw = actor_entry.text();
            if crate::possible::refused_at_press(
                &fauna_client_admin::admit_actor_possibility(&raw),
                &error_label,
            ) {
                return;
            }
            let Some(actor) = fauna_client_admin::parse_admit_actor(&raw) else {
                return;
            };
            let handle = {
                let h = handle_entry.text();
                let h = h.trim();
                (!h.is_empty()).then(|| h.to_string())
            };
            let tier = dropdown_tier(&tier_dd).unwrap_or_else(|| DEFAULT_TIERS[0].to_string());
            render_page_error(&error_label, None);
            // A guardian on a handle-less admit is refused by the nest and
            // surfaces through `admin-users-action-error` — no local rule.
            // The band rides only beside a guardian (the select is disabled
            // without one; this is the belt to that brace).
            let guardian = guardian_dd.selected();
            let age_band = band_dd.asked(guardian.is_some());
            client_ref.admit_user(actor, tier, handle, guardian, age_band);
        });
    }

    // ── Section 4: Invite (mint a code) ──────────────────────────────────────
    let invite_section = build_section(
        "admin-users-invite-section",
        admin::users_page::SECTION_INVITE,
    );

    let invite_codes_list = gtk::ListBox::new();
    invite_codes_list.set_selection_mode(gtk::SelectionMode::None);
    invite_codes_list.add_css_class("boxed-list");
    invite_codes_list.set_margin_start(8);
    invite_codes_list.set_margin_end(8);
    let codes_placeholder = adw::StatusPage::builder()
        .title(admin::settings_page::NO_CODES)
        .icon_name("emblem-documents-symbolic")
        .build();
    invite_codes_list.set_placeholder(Some(&codes_placeholder));
    invite_section.append(&invite_codes_list);

    // Create form (tier picker + max-uses); revealed on Create, gated by Confirm.
    let create_form = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    crate::testid::set_test_id(&create_form, ids::ADMIN_SETTINGS_INVITE_CREATE_FORM);
    create_form.set_margin_start(8);
    create_form.set_margin_end(8);
    create_form.set_margin_top(8);
    create_form.set_visible(false);

    let invite_tier_select = build_tier_select_dropdown(
        "admin-settings-tier-select",
        DEFAULT_TIERS[0],
        &tier_names,
        |_| {},
    );
    create_form.append(&invite_tier_select);

    let invite_max_uses = gtk::Entry::builder()
        .placeholder_text(admin::settings_page::MAX_USES)
        .text("1")
        .build();
    invite_max_uses.set_width_chars(6);
    crate::testid::set_test_id(&invite_max_uses, ids::ADMIN_SETTINGS_MAX_USES_INPUT);
    create_form.append(&invite_max_uses);

    // Guardian for a supervised admission (`family-safety.md` § App surface →
    // Admission surfaces). Defaults to "None"; populated from the users list when
    // `AdminUsersLoaded` lands (`refresh_guardian_pickers`).
    let guardian_caption = gtk::Label::new(Some(admin::users_page::GUARDIAN_LABEL));
    guardian_caption.add_css_class("dim-label");
    guardian_caption.set_valign(gtk::Align::Center);
    create_form.append(&guardian_caption);

    let invite_guardian_select = GuardianSelect::new("admin-users-invite-guardian-select");
    create_form.append(invite_guardian_select.widget());

    // The band the redeemed account is admitted under — gated on the guardian
    // (`family-safety.md` § App surface → *Age-band surfaces*).
    let invite_age_band_select = AgeBandSelect::new(
        ids::ADMIN_USERS_INVITE_AGE_BAND_SELECT,
        fauna_client_admin::AGE_BAND_NOT_SET_VALUE,
    );
    invite_age_band_select.follow_guardian(&invite_guardian_select, true);
    create_form.append(invite_age_band_select.widget());
    invite_section.append(&create_form);

    // Button row.
    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btn_box.set_margin_start(8);
    btn_box.set_margin_end(8);
    btn_box.set_margin_top(8);
    btn_box.set_margin_bottom(8);
    btn_box.set_halign(gtk::Align::End);

    let create_btn = gtk::Button::with_label(admin::settings_page::CREATE_CODE);
    create_btn.add_css_class("suggested-action");
    crate::testid::set_test_id(&create_btn, ids::CREATE_INVITE_CODE_BTN);

    let cancel_btn = gtk::Button::with_label(common::CANCEL);
    cancel_btn.set_visible(false);
    crate::testid::set_test_id(&cancel_btn, ids::ADMIN_SETTINGS_INVITE_CANCEL_BUTTON);

    let confirm_btn = gtk::Button::with_label(admin::settings_page::CREATE_CODE);
    confirm_btn.add_css_class("destructive-action");
    confirm_btn.set_visible(false);
    crate::testid::set_test_id(&confirm_btn, ids::CREATE_INVITE_CONFIRM_BTN);
    // `create_btn` only arms this form; the confirm is the mint (tui's
    // `admin::Action::ConfirmInvite`).
    crate::offline_gate::declare_wire_kind(&confirm_btn, "fauna.admin.invite_codes.create");

    // Copy the freshly minted token. Hidden until a code is minted.
    let copy_btn = gtk::Button::with_label(admin::users_page::COPY_CODE);
    copy_btn.set_visible(false);
    crate::testid::set_test_id(&copy_btn, ids::ADMIN_USERS_INVITE_CODE_COPY_BTN);

    btn_box.append(&copy_btn);
    btn_box.append(&create_btn);
    btn_box.append(&cancel_btn);
    btn_box.append(&confirm_btn);
    invite_section.append(&btn_box);
    scroll_body.append(&invite_section);

    let tier_gate = Rc::new(TierGate {
        tier_names: Rc::clone(&tier_names),
        admit: admit_button.clone(),
        admit_actor: admit_actor_input.clone(),
        open: create_btn.clone(),
        confirm: confirm_btn.clone(),
    });
    tier_gate.paint();
    // The admit button also follows its account-key draft.
    {
        let gate = Rc::clone(&tier_gate);
        admit_actor_input.connect_changed(move |_| gate.paint());
    }

    let minted_code = Rc::new(RefCell::new(String::new()));

    // Create → reveal form + confirm/cancel.
    {
        let form = create_form.clone();
        let confirm_ref = confirm_btn.clone();
        let cancel_ref = cancel_btn.clone();
        let asked_tiers = Rc::clone(&tier_names);
        create_btn.connect_clicked(move |btn| {
            if !fauna_client_admin::tier_pick_possibility(&asked_tiers.borrow()).is_possible() {
                return;
            }
            btn.set_visible(false);
            form.set_visible(true);
            confirm_ref.set_visible(true);
            cancel_ref.set_visible(true);
        });
    }
    // Cancel → hide form.
    {
        let form = create_form.clone();
        let confirm_ref = confirm_btn.clone();
        let create_ref = create_btn.clone();
        cancel_btn.connect_clicked(move |btn| {
            btn.set_visible(false);
            form.set_visible(false);
            confirm_ref.set_visible(false);
            create_ref.set_visible(true);
        });
    }
    // Confirm → mint at the picked tier + max-uses (empty code ⇒ nest mints).
    {
        let client_ref = Rc::clone(client);
        let form = create_form.clone();
        let cancel_ref = cancel_btn.clone();
        let create_ref = create_btn.clone();
        let tier_dd = invite_tier_select.clone();
        let uses_entry = invite_max_uses.clone();
        let guardian_dd = invite_guardian_select.clone();
        let band_dd = invite_age_band_select.clone();
        let asked_tiers = Rc::clone(&tier_names);
        confirm_btn.connect_clicked(move |btn| {
            if !fauna_client_admin::tier_pick_possibility(&asked_tiers.borrow()).is_possible() {
                return;
            }
            let tier = dropdown_tier(&tier_dd).unwrap_or_else(|| DEFAULT_TIERS[0].to_string());
            let uses = uses_entry.text().trim().parse::<i64>().unwrap_or(1).max(1);
            let guardian = guardian_dd.selected();
            // The band rides only beside a guardian (the select is disabled
            // without one; this is the belt to that brace).
            let age_band = band_dd.asked(guardian.is_some());
            client_ref.create_admin_invite_code(tier, uses, guardian, age_band);
            btn.set_visible(false);
            form.set_visible(false);
            cancel_ref.set_visible(false);
            create_ref.set_visible(true);
            create_ref.set_sensitive(false);
        });
    }
    // Copy → write the last minted token to the clipboard.
    {
        let minted = Rc::clone(&minted_code);
        let action_error = users_action_error.clone();
        copy_btn.connect_clicked(move |btn| {
            let code = minted.borrow().clone();
            copy_minted_code(btn, &action_error, &code, crate::clipboard::try_copy_text);
        });
    }

    // ── Section 5: Users ─────────────────────────────────────────────────────
    let users_section = build_section("admin-users-list-section", admin::users_page::SECTION_USERS);

    let count_label = gtk::Label::new(Some(admin::users_page::LOADING));
    count_label.add_css_class("dim-label");
    count_label.set_halign(gtk::Align::Start);
    count_label.set_margin_start(12);
    count_label.set_margin_bottom(8);
    crate::testid::set_test_id(&count_label, ids::USER_COUNT_TEXT);
    users_section.append(&count_label);

    let users_list_box = gtk::ListBox::new();
    users_list_box.set_selection_mode(gtk::SelectionMode::None);
    users_list_box.add_css_class("boxed-list");
    users_list_box.set_margin_start(8);
    users_list_box.set_margin_end(8);
    users_list_box.set_margin_bottom(8);
    let users_placeholder = adw::StatusPage::builder()
        .title(admin::users_page::LOADING)
        .icon_name("avatar-default-symbolic")
        .build();
    users_list_box.set_placeholder(Some(&users_placeholder));
    users_section.append(&users_list_box);

    // Pagination controls (admin.md § Users — prev/next over `users.list`
    // `limit`/`offset`). `update_users_page` paints both from the shared
    // `fauna_client_admin::users_page_step_possibility` through the
    // possibility seam (blocked at a bound, the reason on the tooltip), and
    // each click asks that answer again before stepping. The `admin-users-pagination` container id rides
    // the page-indicator `gtk::Label` (a bare `gtk::Box` doesn't surface its id
    // to AT-SPI — the section-anchor idiom).
    let pagination_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    pagination_box.set_halign(gtk::Align::Center);
    pagination_box.set_margin_top(8);
    pagination_box.set_margin_bottom(8);

    let users_prev_page = gtk::Button::with_label(admin::users_page::PREV_PAGE);
    crate::testid::set_test_id(&users_prev_page, ids::ADMIN_USERS_PREV_PAGE);
    {
        let client = Rc::clone(client);
        let offset = Rc::clone(&users_offset);
        let total = Rc::clone(&users_total);
        users_prev_page.connect_clicked(move |_| {
            let cur = offset.get();
            // The painted answer, asked again; the step is the same bound.
            if !fauna_client_admin::users_page_step_possibility(
                cur,
                total.get(),
                USERS_PAGE_SIZE,
                false,
            )
            .is_possible()
            {
                return;
            }
            if let Some(next) = fauna_core::format::prev_page_offset(cur, USERS_PAGE_SIZE) {
                offset.set(next);
                client.fetch_admin_users_page(next);
            }
        });
    }
    pagination_box.append(&users_prev_page);

    let users_pagination = gtk::Label::new(Some(&admin::users_page::page_indicator("1", "1")));
    users_pagination.add_css_class("dim-label");
    users_pagination.set_valign(gtk::Align::Center);
    crate::testid::set_test_id(&users_pagination, ids::ADMIN_USERS_PAGINATION);
    pagination_box.append(&users_pagination);

    let users_next_page = gtk::Button::with_label(admin::users_page::NEXT_PAGE);
    crate::testid::set_test_id(&users_next_page, ids::ADMIN_USERS_NEXT_PAGE);
    {
        let client = Rc::clone(client);
        let offset = Rc::clone(&users_offset);
        let total = Rc::clone(&users_total);
        users_next_page.connect_clicked(move |_| {
            let cur = offset.get();
            if !fauna_client_admin::users_page_step_possibility(
                cur,
                total.get(),
                USERS_PAGE_SIZE,
                true,
            )
            .is_possible()
            {
                return;
            }
            if let Some(next) =
                fauna_core::format::next_page_offset(cur, total.get(), USERS_PAGE_SIZE)
            {
                offset.set(next);
                client.fetch_admin_users_page(next);
            }
        });
    }
    pagination_box.append(&users_next_page);
    // Before the first read: page 1 of nothing, both steps blocked.
    for (button, forward) in [(&users_prev_page, false), (&users_next_page, true)] {
        crate::possible::paint(
            button,
            None,
            fauna_client_admin::users_page_step_possibility(0, 0, USERS_PAGE_SIZE, forward),
        );
    }
    users_section.append(&pagination_box);

    scroll_body.append(&users_section);

    // ── Section 6: Pending admin actions (below the user list, as on tui) ───
    let pending_actions = super::admin_pending_actions::build();
    scroll_body.append(&pending_actions.section);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&scroll_body)
        .build();
    outer.append(&scrolled);

    // `users_action_error` was built earlier (right after `users_total`) so the
    // Section 2 (Registration) save handler could capture it; append it here,
    // in its original visual position (after the scrolled body).
    outer.append(&users_action_error);

    UsersHubHandles {
        page: outer,
        users_list_box,
        users_page_count: count_label,
        users_offset,
        users_total,
        users_prev_page,
        users_next_page,
        users_pagination,
        invite_codes_list,
        admit_guardian_select,
        invite_guardian_select,
        invite_copy_btn: copy_btn,
        minted_code,
        invite_requests_list,
        pending_actions,
        tier_names,
        tier_gate,
        users_action_error,
        registration_readonly_label,
        registration_editable_box,
        registration_mode_select,
        registration_max_free_users_input,
        registration_age_verification_toggle,
        registration_age_verification_persisted,
    }
}

/// Short hex of a raw 32-byte actor id for display.
fn short_actor_id(actor_id: &[u8]) -> String {
    // Canonical short-id display, shared with web + native apps
    // (`fauna_core::format::short_id`): first 12 hex chars + `…`. Behaviour is
    // identical to the prior inline form this delegates from. Priority #1/#4.
    fauna_core::format::short_id(&fauna_core::format::hex_full(actor_id))
}

/// Build one row for a pending/decided invite request from a typed
/// [`AdminInviteRequest`]. Carries the `admin-invite-requests-list` component
/// IDs incl. the per-row `invite-request-row-tier-select` (the tier to admit at)
/// and `invite-request-row-guardian-select` (the guardian to admit *under*, for
/// a supervised admission — `family-safety.md` § App surface); approve/deny
/// call the shared `AdminClient` via `client`.
fn build_invite_request_row(
    request: &fauna_client_admin::admin::AdminInviteRequest,
    tier_names: &Rc<RefCell<Vec<String>>>,
    users: Option<&[fauna_client_admin::AdminUser]>,
    client: &Rc<FaunaClient>,
) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    let id = request.id;
    row.set_widget_name(&id.to_string());

    let actor = short_actor_id(request.actor_id.as_ref());
    row.set_title(&request.handle);
    row.set_subtitle(&request.message);

    let handle_label = gtk::Label::new(Some(&request.handle));
    handle_label.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&handle_label, ids::INVITE_REQUEST_ROW_HANDLE);
    row.add_prefix(&handle_label);

    let actor_label = gtk::Label::new(Some(&actor));
    actor_label.add_css_class("monospace");
    actor_label.add_css_class("fauna-muted");
    actor_label.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&actor_label, ids::INVITE_REQUEST_ROW_ACTOR);
    row.add_prefix(&actor_label);

    let message_label = gtk::Label::new(Some(&request.message));
    message_label.set_wrap(true);
    message_label.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&message_label, ids::INVITE_REQUEST_ROW_MESSAGE);
    row.add_suffix(&message_label);

    // Tier to admit at (DropDown; read at approve time).
    let tier_select = build_tier_select_dropdown(
        "invite-request-row-tier-select",
        DEFAULT_TIERS[0],
        tier_names,
        |_| {},
    );
    row.add_suffix(&tier_select);

    // Guardian to admit UNDER (DropDown; read at approve time). "None" = an
    // ordinary admission; picking a user admits the account supervised by them,
    // in one admission transaction (`family-safety.md` § Wire & data shape).
    let guardian_select = GuardianSelect::new("invite-request-row-guardian-select");
    guardian_select.populate(users);
    row.add_suffix(guardian_select.widget());

    // The applicant's recorded claim — total: absence IS the signal the
    // admitting admin reads (`family-safety.md` § The account age band, D6).
    let age_claim_label = gtk::Label::new(Some(
        &fauna_protocol::age::age_claim_label(
            request.age_band.as_deref(),
            request.age_band_provenance.as_deref(),
        )
        .resolve_nested(crate::i18n::strings::lookup),
    ));
    age_claim_label.add_css_class("dim-label");
    age_claim_label.set_wrap(true);
    crate::testid::set_test_id(&age_claim_label, ids::INVITE_REQUEST_ROW_AGE_CLAIM);
    row.add_suffix(&age_claim_label);

    // The band to admit at — seeded from the applicant's claim (D5: the claim
    // corroborates, the admitting adult decides), gated on the guardian.
    let pending = request.is_pending();
    let age_band_select = AgeBandSelect::new(
        ids::INVITE_REQUEST_ROW_AGE_BAND_SELECT,
        &fauna_client_admin::claimed_age_band_option(request.age_band.as_deref()),
    );
    age_band_select.follow_guardian(&guardian_select, pending);
    row.add_suffix(age_band_select.widget());

    let deny_reason = gtk::Entry::builder()
        .placeholder_text(admin::invite_requests_page::DENY_REASON_PLACEHOLDER)
        .build();
    crate::testid::set_test_id(&deny_reason, ids::INVITE_REQUEST_ROW_DENY_REASON_FIELD);
    row.add_suffix(&deny_reason);

    let deny_btn = gtk::Button::with_label(admin::invite_requests_page::DENY);
    deny_btn.add_css_class("destructive-action");
    crate::testid::set_test_id(&deny_btn, ids::INVITE_REQUEST_ROW_DENY_BUTTON);
    // tui's `admin::Action::DenyRequest`.
    crate::offline_gate::declare_wire_kind(&deny_btn, "fauna.admin.invite_requests.deny");
    row.add_suffix(&deny_btn);

    let approve_btn = gtk::Button::with_label(admin::invite_requests_page::APPROVE);
    approve_btn.add_css_class("suggested-action");
    crate::testid::set_test_id(&approve_btn, ids::INVITE_REQUEST_ROW_APPROVE_BUTTON);
    // tui's `admin::Action::ApproveRequest`.
    crate::offline_gate::declare_wire_kind(&approve_btn, "fauna.admin.invite_requests.approve");
    row.add_suffix(&approve_btn);

    // Already-decided rows display for context but the actions don't fire.
    approve_btn.set_sensitive(pending);
    deny_btn.set_sensitive(pending);
    tier_select.set_sensitive(pending);
    guardian_select.widget().set_sensitive(pending);

    {
        let client = Rc::clone(client);
        let tier_dd = tier_select.clone();
        let guardian_dd = guardian_select.clone();
        let band_dd = age_band_select.clone();
        approve_btn.connect_clicked(move |_| {
            let guardian = guardian_dd.selected();
            let age_band = band_dd.asked(guardian.is_some());
            client.approve_invite_request(id, dropdown_tier(&tier_dd), guardian, age_band);
        });
    }
    {
        let client = Rc::clone(client);
        deny_btn.connect_clicked(move |_| {
            let reason = deny_reason.text().to_string().trim().to_string();
            let reason = if reason.is_empty() {
                None
            } else {
                Some(reason)
            };
            client.deny_invite_request(id, reason);
        });
    }

    row
}

/// Populate the Pending requests section from a typed
/// [`AdminInviteRequestsListReply`]. Caches the reply so a later
/// `AdminUsersLoaded` can re-render the rows with a populated guardian picker
/// (see [`refresh_guardian_pickers`]).
pub fn update_invite_requests(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminInviteRequestsListReply,
    client: &Rc<FaunaClient>,
) {
    *handles.last_invite_requests.borrow_mut() = Some(reply.clone());
    render_invite_requests(handles, reply, client);
}

fn render_invite_requests(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminInviteRequestsListReply,
    client: &Rc<FaunaClient>,
) {
    // A successful requests render clears any prior Users-section action error.
    render_page_error(&handles.users_action_error, None);
    clear_list_box(&handles.invite_requests_list);
    let users = handles.picker_users.borrow();
    // The section lists PENDING requests (`admin.md` § 2 → Section 1): a decided
    // row leaves it, as on tui (`is_pending()`), web (`onlyPending`) and android.
    for req in reply.invite_requests.iter().filter(|r| r.is_pending()) {
        let row = build_invite_request_row(req, &handles.tier_names, users.as_deref(), client);
        handles.invite_requests_list.append(&row);
    }
}

/// Repaint the Pending admin actions section from a fresh
/// `fauna.admin.pending_actions.list` read. A successful render clears any prior
/// Users-section action error.
pub fn update_admin_pending_actions(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminPendingActionsListReply,
    client: &Rc<FaunaClient>,
) {
    render_page_error(&handles.users_action_error, None);
    super::admin_pending_actions::render(&handles.pending_actions, &reply.actions, client);
}

/// Refill both guardian pickers (`family-safety.md` § App surface → Admission
/// surfaces) from every account on the nest ([`AdminHandles::picker_users`]).
/// Called whenever that list lands ([`set_admin_picker_users`]): the users fetch
/// and the invite-requests fetch are fired together at admin confirmation and
/// race, so a row built before the accounts landed would offer only "None". The
/// mint-form picker is repopulated in place (preserving its selection); the
/// pending rows are re-rendered from the cached requests reply.
pub fn refresh_guardian_pickers(handles: &AdminHandles, client: &Rc<FaunaClient>) {
    handles
        .invite_guardian_select
        .populate(handles.picker_users.borrow().as_deref());
    handles
        .admit_guardian_select
        .populate(handles.picker_users.borrow().as_deref());
    let cached = handles.last_invite_requests.borrow().clone();
    if let Some(reply) = cached {
        render_invite_requests(handles, &reply, client);
    }
}

/// Store the defined tier names so the page's tier pickers cycle through the
/// real set (`fauna.admin.tiers.list`), AND render the tier *definitions* on the
/// Settings page (`admin-settings-tier-item`). Empty list keeps the seeded
/// picker defaults and leaves the definitions list empty.
pub fn update_tiers(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminTiersListReply,
    client: &Rc<FaunaClient>,
) {
    // The add form waits for this read (`admin.md` § Errors & edge cases,
    // *Controls wait for their read*).
    handles.tier_add_form.read.set(true);
    handles.tier_add_form.paint();
    if reply.tiers.is_empty() {
        // Reply arrived with no tier definitions: swap the loading placeholder
        // for the empty-state (`admin.settings_page.no_tiers`), matching web's
        // loading_tiers → no_tiers distinction (the placeholder is built as
        // LOADING_TIERS, so before any reply it correctly reads as loading).
        // Clear any prior rows so the placeholder shows.
        clear_list_box(&handles.settings_tiers_list);
        let placeholder = adw::StatusPage::builder()
            .title(admin::settings_page::NO_TIERS)
            .icon_name("emblem-system-symbolic")
            .build();
        handles
            .settings_tiers_list
            .set_placeholder(Some(&placeholder));
        return;
    }
    *handles.tier_names.borrow_mut() = reply.tiers.iter().map(|t| t.name.clone()).collect();
    handles.tier_gate.paint();

    // Settings page: one `admin-settings-tier-item` row per definition, with the
    // tier name + an editable raw-i64 input per cap + a save button (the tier
    // *is* the quota — admin.md § 3, in-place tier-cap editing).
    clear_list_box(&handles.settings_tiers_list);
    for tier in &reply.tiers {
        handles
            .settings_tiers_list
            .append(&build_tier_definition_row(tier, client));
    }
}

/// An editable tier-*definition* row (`admin-settings-tier-item`): the tier name
/// (read-only — it identifies the row) + one raw-i64 `gtk::Entry` per `AdminTier`
/// cap (`admin-settings-tier-cap-*`, pre-filled with the persisted value) + an
/// `admin-settings-tier-save-button` firing `fauna.admin.tiers.update`. Raw
/// integers (bytes for byte caps, counts otherwise); a unit-aware editor is a
/// future shared-Rust refinement (admin.md § 3). A `gtk::ListBoxRow` (not
/// `adw::ActionRow`) and ids that ride a `Label`/`Entry`/`Button` so they surface
/// to AT-SPI — same constraint as `build_user_row` / `update_invite_codes`.
fn build_tier_definition_row(
    tier: &fauna_client_admin::admin::AdminTier,
    client: &Rc<FaunaClient>,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    crate::testid::set_test_id(&row, ids::ADMIN_SETTINGS_TIER_ITEM);

    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 6);
    vbox.set_margin_top(8);
    vbox.set_margin_bottom(8);
    vbox.set_margin_start(12);
    vbox.set_margin_end(12);

    let name = gtk::Label::new(Some(&tier.name));
    name.add_css_class("heading");
    name.set_halign(gtk::Align::Start);
    vbox.append(&name);

    // One labeled raw-i64 entry per cap, pre-filled with the persisted value.
    let inbox = build_cap_entry(
        &vbox,
        admin::settings_page::CAP_INBOX_BYTES,
        "admin-settings-tier-cap-inbox",
        tier.max_inbox_bytes,
    );
    let storage = build_cap_entry(
        &vbox,
        admin::settings_page::CAP_STORAGE_BYTES,
        "admin-settings-tier-cap-storage",
        tier.max_storage_bytes,
    );
    let devices = build_cap_entry(
        &vbox,
        admin::settings_page::CAP_DEVICES,
        "admin-settings-tier-cap-devices",
        tier.max_devices,
    );
    let blob_size = build_cap_entry(
        &vbox,
        admin::settings_page::CAP_BLOB_SIZE,
        "admin-settings-tier-cap-blob-size",
        tier.max_blob_size,
    );
    let feeds = build_cap_entry(
        &vbox,
        admin::settings_page::CAP_FEEDS,
        "admin-settings-tier-cap-feeds",
        tier.max_feeds,
    );

    let save = gtk::Button::with_label(admin::settings_page::SAVE_TIER);
    save.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&save, ids::ADMIN_SETTINGS_TIER_SAVE_BUTTON);
    // tui's `admin::Action::SaveTier`.
    crate::offline_gate::declare_wire_kind(&save, "fauna.admin.tiers.update");
    // The save is painted from the shared `tier_caps_possibility` over the five
    // cap drafts (`admin.md` § Errors & edge cases, draft validity), repainted
    // on every keystroke; the row exists only once the tiers read resolved.
    let caps = [inbox, storage, devices, blob_size, feeds];
    paint_tier_caps_save(&save, &caps);
    for cap in &caps {
        let save = save.clone();
        let caps = caps.clone();
        cap.connect_changed(move |_| paint_tier_caps_save(&save, &caps));
    }
    {
        let client = Rc::clone(client);
        // The save replaces *all* caps for the named tier; a cap that does not
        // parse refuses the save on `error-message` — never sent with the value
        // the row was rendered with.
        let name = tier.name.clone();
        save.connect_clicked(move |_| {
            if let Some(reason) = crate::possible::reason_text(&tier_caps_answer(&caps)) {
                client.report_localized_error(reason);
                return;
            }
            let Some([inbox, storage, devices, blob_size, feeds]) = read_caps(&caps) else {
                return;
            };
            let req = fauna_client_admin::admin::AdminTierUpdateRequest {
                name: name.clone(),
                max_inbox_bytes: inbox,
                max_storage_bytes: storage,
                max_devices: devices,
                max_blob_size: blob_size,
                max_feeds: feeds,
                extra: Default::default(),
            };
            client.update_admin_tier(req);
        });
    }
    vbox.append(&save);

    // `admin-settings-tier-delete-button`, painted from the shared answer
    // (`admin.md` § 3 → *Removing a tier*): absent on `free`, which the nest
    // always refuses; a still-referenced tier's refusal reads on the page's
    // error line. No confirm; the click asks again. tui's
    // `admin::Action::DeleteTier`.
    let delete = gtk::Button::with_label(admin::settings_page::DELETE_TIER);
    delete.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&delete, ids::ADMIN_SETTINGS_TIER_DELETE_BUTTON);
    crate::possible::paint(
        &delete,
        None,
        fauna_client_admin::tier_delete_possibility(&tier.name),
    );
    crate::offline_gate::declare_wire_kind(&delete, "fauna.admin.tiers.delete");
    {
        let client = Rc::clone(client);
        let name = tier.name.clone();
        delete.connect_clicked(move |_| {
            if fauna_client_admin::tier_delete_possibility(&name).is_possible() {
                client.delete_admin_tier(name.clone());
            }
        });
    }
    vbox.append(&delete);

    row.set_child(Some(&vbox));
    row
}

/// Build a labeled raw-i64 cap `gtk::Entry` (id `test_id`), pre-filled with
/// `value`, appended to `parent`. Returns the entry so the save handler can read
/// it back.
fn build_cap_entry(parent: &gtk::Box, label: &str, test_id: &str, value: i64) -> gtk::Entry {
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let lbl = gtk::Label::new(Some(label));
    lbl.add_css_class("dim-label");
    lbl.set_halign(gtk::Align::Start);
    lbl.set_width_chars(16);
    lbl.set_xalign(0.0);
    hbox.append(&lbl);

    let entry = gtk::Entry::builder().hexpand(true).build();
    entry.set_text(&value.to_string());
    crate::testid::set_test_id(&entry, test_id);
    hbox.append(&entry);

    parent.append(&hbox);
    entry
}

/// A tier row's save answer: the shared `tier_caps_possibility` over its five
/// cap drafts (`[inbox, storage, devices, blob_size, feeds]`).
fn tier_caps_answer(caps: &[gtk::Entry; 5]) -> Possibility {
    let texts = caps.each_ref().map(|c| c.text());
    fauna_client_admin::tier_caps_possibility(texts.each_ref().map(|t| t.as_str()))
}

/// Paint a tier row's save from [`tier_caps_answer`].
fn paint_tier_caps_save(save: &gtk::Button, caps: &[gtk::Entry; 5]) {
    crate::possible::paint(save, None, tier_caps_answer(caps));
}

/// A membership row's save answer: the shared `membership_save_possibility`
/// over the picked admitted-at tier (blank while none is picked).
fn membership_save_answer(admin_tier_select: &gtk::DropDown) -> Possibility {
    fauna_client_admin::membership_save_possibility(
        &dropdown_tier(admin_tier_select).unwrap_or_default(),
    )
}

/// Paint a membership row's save from [`membership_save_answer`].
fn paint_membership_save(save: &gtk::Button, admin_tier_select: &gtk::DropDown) {
    crate::possible::paint(save, None, membership_save_answer(admin_tier_select));
}

/// The five caps as the shared validator `fauna_core::format::parse_cap`
/// reads them (`docs/goal/behavior/value-formatting.md` § Tier cap
/// validation); `None` when any does not parse — never a stored fallback.
fn read_caps(caps: &[gtk::Entry; 5]) -> Option<[i64; 5]> {
    let [a, b, c, d, e] = caps
        .each_ref()
        .map(|cap| fauna_core::format::parse_cap(&cap.text()));
    Some([a?, b?, c?, d?, e?])
}

/// Re-render the membership section (`admin-settings-membership-item`,
/// monetization.md § Pillar 4) from BOTH cached sources —
/// `own_membership_tier_names` (the row set: every subscription tier the
/// admin owns) and `last_membership_tiers` (which of those rows already carry
/// a designation). Called from both fetches' arrival handlers, mirroring
/// `refresh_guardian_pickers`'s race tolerance — whichever lands second
/// produces the final correct render.
///
/// An empty row set is the normal out-of-the-box state (no subscription
/// tiers minted yet) — rendered as an empty-state pointer at the admin's own
/// Tiers tab (admin.md § Users → Paid nest access: "designating does not
/// create either kind of tier"), never an error.
pub fn update_membership_tiers(handles: &AdminHandles, client: &Rc<FaunaClient>) {
    let own_names = handles.own_membership_tier_names.borrow().clone();
    clear_list_box(&handles.membership_tiers_list);
    if own_names.is_empty() {
        let placeholder = adw::StatusPage::builder()
            .title(admin::settings_page::NO_MEMBERSHIP_TIERS)
            .icon_name("emblem-system-symbolic")
            .build();
        handles
            .membership_tiers_list
            .set_placeholder(Some(&placeholder));
        return;
    }
    let designations = handles.last_membership_tiers.borrow();
    for tier_name in &own_names {
        let existing = designations.as_ref().and_then(|reply| {
            reply
                .membership_tiers
                .iter()
                .find(|m| &m.tier_name == tier_name)
        });
        handles.membership_tiers_list.append(&build_membership_row(
            tier_name,
            existing,
            &handles.own_membership_tier_names,
            &handles.tier_names,
            client,
        ));
    }
}

/// One `admin-settings-membership-item` row: the subscription tier name (via
/// `admin-settings-membership-tier-select`, pre-selected to this row's own
/// tier — day-to-day it is a display, but a real select per the approved
/// shape, and it lets an admin fix a mis-set row without deleting it), the
/// admitted/lapsed quota-tier selects (pre-filled from `existing` when
/// designated, else `admin.md`'s documented default — `free` for lapse, the
/// first quota tier for admit), and Save/Clear. Save always sends an explicit
/// `Some(lapse_tier)` (never relies on the wire's omit-means-default, since
/// the row always shows a definite selection). Clear is desensitized when
/// this row carries no designation yet — nothing to clear.
fn build_membership_row(
    tier_name: &str,
    existing: Option<&fauna_client_admin::admin::AdminMembershipTier>,
    own_tier_names: &Rc<RefCell<Vec<String>>>,
    quota_tier_names: &Rc<RefCell<Vec<String>>>,
    client: &Rc<FaunaClient>,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    crate::testid::set_test_id(&row, ids::ADMIN_SETTINGS_MEMBERSHIP_ITEM);

    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 6);
    vbox.set_margin_top(8);
    vbox.set_margin_bottom(8);
    vbox.set_margin_start(12);
    vbox.set_margin_end(12);

    let tier_select = build_tier_select_dropdown(
        "admin-settings-membership-tier-select",
        tier_name,
        own_tier_names,
        |_| {}, // Display + fix-up only — Save reads the current selection directly.
    );
    vbox.append(&tier_select);

    let admin_tier_initial = existing.map(|m| m.admin_tier.as_str()).unwrap_or("");
    let admin_tier_hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let admin_tier_label = gtk::Label::new(Some(admin::settings_page::MEMBERSHIP_ADMITS_AT));
    admin_tier_label.add_css_class("dim-label");
    admin_tier_label.set_halign(gtk::Align::Start);
    admin_tier_label.set_width_chars(12);
    admin_tier_hbox.append(&admin_tier_label);
    let admin_tier_select = build_tier_select_dropdown(
        "admin-settings-membership-admin-tier-select",
        admin_tier_initial,
        quota_tier_names,
        |_| {},
    );
    admin_tier_hbox.append(&admin_tier_select);
    vbox.append(&admin_tier_hbox);

    let lapse_tier_initial = existing
        .map(|m| m.lapse_tier.as_str())
        .unwrap_or(fauna_protocol::admin::DEFAULT_LAPSE_TIER);
    let lapse_tier_hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let lapse_tier_label = gtk::Label::new(Some(admin::settings_page::MEMBERSHIP_LAPSES_TO));
    lapse_tier_label.add_css_class("dim-label");
    lapse_tier_label.set_halign(gtk::Align::Start);
    lapse_tier_label.set_width_chars(12);
    lapse_tier_hbox.append(&lapse_tier_label);
    let lapse_tier_select = build_tier_select_dropdown(
        "admin-settings-membership-lapse-tier-select",
        lapse_tier_initial,
        quota_tier_names,
        |_| {},
    );
    lapse_tier_hbox.append(&lapse_tier_select);
    vbox.append(&lapse_tier_hbox);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);

    let save = gtk::Button::with_label(admin::settings_page::MEMBERSHIP_SAVE);
    crate::testid::set_test_id(&save, ids::ADMIN_SETTINGS_MEMBERSHIP_SAVE_BUTTON);
    // tui's `admin::Action::SaveMembership`.
    crate::offline_gate::declare_wire_kind(&save, "fauna.admin.membership_tiers.set");
    // Painted from the shared `membership_save_possibility` over the picked
    // admitted-at tier, repainted on every pick (`admin.md` § Errors & edge
    // cases, draft validity).
    paint_membership_save(&save, &admin_tier_select);
    {
        let save = save.clone();
        admin_tier_select.connect_selected_notify(move |dd| paint_membership_save(&save, dd));
    }
    {
        let client = Rc::clone(client);
        let tier_select = tier_select.clone();
        let admin_tier_select = admin_tier_select.clone();
        let lapse_tier_select = lapse_tier_select.clone();
        save.connect_clicked(move |_| {
            // The painted answer, asked again: a refusal reads on
            // `error-message` and nothing is sent.
            if let Some(reason) =
                crate::possible::reason_text(&membership_save_answer(&admin_tier_select))
            {
                client.report_localized_error(reason);
                return;
            }
            let Some(tier_name) = dropdown_tier(&tier_select) else {
                return;
            };
            let Some(admin_tier) = dropdown_tier(&admin_tier_select) else {
                return;
            };
            let lapse_tier = dropdown_tier(&lapse_tier_select);
            client.save_membership_tier(fauna_client_admin::admin::AdminMembershipTierSetRequest {
                tier_name,
                admin_tier,
                lapse_tier,
                extra: Default::default(),
            });
        });
    }
    buttons.append(&save);

    let clear = gtk::Button::with_label(admin::settings_page::MEMBERSHIP_CLEAR);
    crate::testid::set_test_id(&clear, ids::ADMIN_SETTINGS_MEMBERSHIP_CLEAR_BUTTON);
    // Blocked, saying nothing is set, while the row holds no persisted
    // designation (the shared `membership_clear_possibility`); the click asks
    // again.
    crate::possible::paint(
        &clear,
        None,
        fauna_client_admin::membership_clear_possibility(existing.is_some()),
    );
    // tui's `admin::Action::ClearMembership`.
    crate::offline_gate::declare_wire_kind(&clear, "fauna.admin.membership_tiers.clear");
    {
        let client = Rc::clone(client);
        let tier_name = tier_name.to_string();
        let has_existing = existing.is_some();
        clear.connect_clicked(move |_| {
            if !fauna_client_admin::membership_clear_possibility(has_existing).is_possible() {
                return;
            }
            client.clear_membership_tier(tier_name.clone());
        });
    }
    buttons.append(&clear);

    vbox.append(&buttons);
    row.set_child(Some(&vbox));
    row
}

/// Seed the `admin-nest-serving-port-input` from `fauna.setup.status`'s
/// `serving_port` (default 443 when the admin never set it). A plain text set
/// (the entry only dispatches on the save button, never on change), guarded so a
/// re-seed doesn't clobber an in-progress edit.
///
/// `fronted` (`fauna.setup.status` `fronted_by_router`) renders the field
/// read-only on a router-fronted nest: the entry is desensitized, the save is
/// blocked with the hint as its reason ([`NestDraftGates`]),
/// and the "served on 443 by this deployment" hint is revealed (the chosen port
/// is inert behind the :443 SNI router, and the nest rejects a write). On a
/// direct listener (the default) the field stays editable. nest/common.md
/// § Serving ports.
pub fn set_nest_serving_port(handles: &AdminHandles, port: u16, fronted: bool) {
    let text = port.to_string();
    if handles.serving_port_entry.text() != text {
        handles.serving_port_entry.set_text(&text);
    }
    handles.serving_port_hint.set_visible(fronted);
    handles.nest_drafts.serving_port_fronted.set(Some(fronted));
    handles.nest_drafts.paint_serving_port();
}

/// Seed the declared-region section from `fauna.admin.region.get`'s reply,
/// via the shared `fauna_client_admin::AdminRegionView` fold (tui's
/// `admin/nest.rs`, the reference leg — this file decides nothing about the
/// plane). The draft entry mirrors the declaration, guarded so a re-seed
/// doesn't clobber an in-progress edit — and so a withdrawal empties the
/// field rather than leaving the withdrawn code sitting in it looking
/// declared. The authority/staleness lines paint only when the fold says so,
/// and the withdraw button shows only while `can_withdraw`.
pub fn set_nest_region(handles: &AdminHandles, view: &fauna_client_admin::AdminRegionView) {
    let declared = view.declared.clone().unwrap_or_default();
    if handles.region_entry.text() != declared {
        handles.region_entry.set_text(&declared);
    }
    handles
        .region_status
        .set_text(&view.status.resolve(crate::i18n::strings::lookup));
    match view.authority.as_ref() {
        Some(authority) => {
            handles
                .region_authority
                .set_text(&authority.resolve(crate::i18n::strings::lookup));
            handles.region_authority.set_visible(true);
        }
        None => {
            handles.region_authority.set_text("");
            handles.region_authority.set_visible(false);
        }
    }
    match view.staleness.as_ref() {
        Some(stale) => {
            handles
                .region_staleness
                .set_text(&stale.resolve(crate::i18n::strings::lookup));
            handles.region_staleness.set_visible(true);
        }
        None => {
            handles.region_staleness.set_text("");
            handles.region_staleness.set_visible(false);
        }
    }
    handles.region_withdraw.set_visible(view.can_withdraw);
    handles.nest_drafts.region_read.set(true);
    handles.nest_drafts.paint_region();
}

/// The NAT-mode radios' answer (`admin.md` § Errors & edge cases, *Controls
/// wait for their read*): the shared `select_possibility` over
/// `fauna.setup.status` — still loading, or failed to load — then still
/// saving while a save is on its way.
fn nat_select_answer(
    machine: &fauna_onboarding_machine::AdminNatModeMachine,
    inflight: bool,
) -> Possibility {
    machine.select_possibility().and(if inflight {
        Possibility::blocked(fauna_core::localized::LocalizedText::key(
            "common.in_flight",
        ))
    } else {
        Possibility::Possible
    })
}

/// The Nest page's two draft-gated saves (`admin.md` § Errors & edge cases,
/// *A form's submit is live only for a draft the nest would accept*): each
/// save's answer is its read gate first, then the shared draft predicate over
/// what is typed — `serving_port_possibility` and `region_possibility`. The
/// press asks the same answer and refuses on the page's `error-message`.
#[derive(Clone)]
pub struct NestDraftGates {
    serving_port_entry: gtk::Entry,
    serving_port_save: gtk::Button,
    /// `None` until `fauna.setup.status` lands; then whether the nest is
    /// router-fronted (the port is inert there and the nest refuses a write).
    serving_port_fronted: Rc<std::cell::Cell<Option<bool>>>,
    region_entry: gtk::Entry,
    region_save: gtk::Button,
    /// Whether `fauna.admin.region.get` has answered.
    region_read: Rc<std::cell::Cell<bool>>,
    /// `admin-service-pairing-toggle`, painted from [`Self::pairing_answer`].
    pairing_toggle: gtk::Switch,
    /// Whether `fauna.admin.services.list` has answered.
    pairing_read: Rc<std::cell::Cell<bool>>,
}

impl NestDraftGates {
    /// The serving-port save's answer: still loading before the status read,
    /// then the shared `serving_port_save_possibility` — blocked with the
    /// fronted hint on a router-fronted nest, else the port draft's answer.
    fn serving_port_answer(&self) -> Possibility {
        match self.serving_port_fronted.get() {
            None => Possibility::once_read(false),
            Some(fronted) => fauna_client_admin::serving_port_save_possibility(
                fronted,
                &self.serving_port_entry.text(),
            ),
        }
    }

    /// The serving-port input's answer: still loading before the status
    /// read, then the shared `serving_port_settable_possibility` — blocked
    /// with the fronted hint on a router-fronted nest (the port is inert
    /// there). The port draft never reaches the input it is typed in.
    fn serving_port_entry_answer(&self) -> Possibility {
        match self.serving_port_fronted.get() {
            None => Possibility::once_read(false),
            Some(fronted) => fauna_client_admin::serving_port_settable_possibility(fronted),
        }
    }

    /// The pairing toggle's answer: the reflective services read (`admin.md`
    /// § Errors & edge cases, *Controls wait for their read*).
    fn pairing_answer(&self) -> Possibility {
        Possibility::once_read(self.pairing_read.get())
    }

    fn paint_pairing(&self) {
        crate::possible::paint(&self.pairing_toggle, None, self.pairing_answer());
    }

    /// The region save's answer: the region read first, then the code draft.
    fn region_answer(&self) -> Possibility {
        Possibility::once_read(self.region_read.get()).and(fauna_client_admin::region_possibility(
            &self.region_entry.text(),
        ))
    }

    fn paint_serving_port(&self) {
        crate::possible::paint(
            &self.serving_port_entry,
            None,
            self.serving_port_entry_answer(),
        );
        crate::possible::paint(&self.serving_port_save, None, self.serving_port_answer());
    }

    fn paint_region(&self) {
        crate::possible::paint(&self.region_save, None, self.region_answer());
    }

    /// Paint both saves now and on every keystroke in their entries.
    fn connect(&self) {
        self.paint_serving_port();
        self.paint_region();
        self.paint_pairing();
        let gates = self.clone();
        self.serving_port_entry
            .connect_changed(move |_| gates.paint_serving_port());
        let gates = self.clone();
        self.region_entry
            .connect_changed(move |_| gates.paint_region());
    }
}

/// The web-app origin section's widgets (`admin-nest-web-app-origin-*`).
#[derive(Clone)]
pub struct WebOriginWidgets {
    /// `admin-nest-web-app-origin-section` — the whole section, shown only
    /// where the view's `section_possibility` is.
    pub section: gtk::Box,
    pub bundled: gtk::CheckButton,
    /// Shown only where the view's `central_possibility` is.
    pub central: gtk::CheckButton,
    pub status: gtk::Label,
    pub scope: gtk::Label,
    pub save: gtk::Button,
}

/// Paint the web-app origin section from `fauna.admin.web_app_origin.get`'s
/// reply (or `.set`'s own reply — the save repaints with no second read), via
/// the shared `fauna_client_admin::AdminWebAppOriginView` fold (tui's
/// `admin/nest.rs`, the reference leg — this file words nothing).
pub fn set_nest_web_app_origin(
    handles: &AdminHandles,
    view: &fauna_client_admin::AdminWebAppOriginView,
) {
    *handles.web_origin_view.borrow_mut() = Some(view.clone());
    paint_web_app_origin(&handles.web_origin, view);
}

/// Whether the section and its central radio exist are the view's
/// `section_possibility` / `central_possibility` (`web-content-hosting.md`
/// § Same-origin security model → *While the central origin is not live, the
/// choice is not offered*, rule 5) — nothing is re-derived here. The radios are
/// painted from the shared `set_possibility` answer — blocked by the status
/// sentence where the origin cannot be set (`admin.md` § Errors & edge cases);
/// the save from the same answer asked with the marked radio's mode as the
/// draft, so a `central` draft the nest would refuse is never saveable. A
/// `None` selection leaves neither radio marked rather than state a choice the
/// nest does not hold.
fn paint_web_app_origin(w: &WebOriginWidgets, view: &fauna_client_admin::AdminWebAppOriginView) {
    use fauna_client_admin::{WebAppOrigin, web_app_origin_set_possibility};
    use fauna_core::possibility::Possibility;
    let lookup = crate::i18n::strings::lookup;
    crate::possible::paint(&w.section, None, view.section_possibility.clone());
    let answer = web_app_origin_set_possibility(Some(view), None);
    crate::possible::paint(&w.bundled, None, answer.clone());
    let central = if view.central_possibility.is_shown() {
        answer
    } else {
        Possibility::Absent
    };
    crate::possible::paint(&w.central, None, central);
    match view.selected {
        Some(WebAppOrigin::Bundled) => w.bundled.set_active(true),
        Some(WebAppOrigin::Central) => w.central.set_active(true),
        None => {
            w.bundled.set_active(false);
            w.central.set_active(false);
        }
    }
    w.central
        .set_label(Some(&view.central_label.resolve(lookup)));
    w.status.set_text(&view.status.resolve(lookup));
    w.scope.set_text(&view.scope.resolve(lookup));
    w.scope.set_visible(true);
    paint_web_app_origin_save(w, view);
}

/// The save's paint: the shared answer asked with the marked radio's mode, and
/// insensitive while nothing is marked (nothing to save). Re-run on every
/// radio toggle.
fn paint_web_app_origin_save(
    w: &WebOriginWidgets,
    view: &fauna_client_admin::AdminWebAppOriginView,
) {
    use fauna_client_admin::WebAppOrigin;
    let draft = if w.central.is_active() {
        Some(WebAppOrigin::Central)
    } else if w.bundled.is_active() {
        Some(WebAppOrigin::Bundled)
    } else {
        None
    };
    let answer = fauna_client_admin::web_app_origin_set_possibility(Some(view), draft);
    crate::possible::paint(&w.save, None, answer);
    if draft.is_none() {
        w.save.set_sensitive(false);
    }
}

/// Paint the update-channel section from `fauna.admin.update_channel.get`'s
/// read (or the fresh read after `.set`), via the shared
/// `fauna_client_admin::AdminUpdateChannelView` fold (tui's `admin/nest.rs`,
/// the reference leg — this file words nothing). The radios and save are
/// painted from the shared `set_possibility` answer — blocked by the status
/// sentence where the channel cannot be set (`admin.md` § Errors & edge
/// cases); a `None` selection leaves none marked rather than state a choice
/// the nest does not hold.
pub fn set_nest_update_channel(
    handles: &AdminHandles,
    view: &fauna_client_admin::AdminUpdateChannelView,
) {
    let lookup = crate::i18n::strings::lookup;
    let answer = fauna_client_admin::update_channel_set_possibility(Some(view));
    for (i, option) in view.options.iter().enumerate().take(3) {
        let radio = &handles.update_channel_radios[i];
        crate::possible::paint(radio, None, answer.clone());
        radio.set_label(Some(&option.label.resolve(lookup)));
        handles.update_channel_descs[i].set_text(&option.description.resolve(lookup));
        radio.set_active(view.selected == Some(option.channel));
    }
    handles
        .update_channel_status
        .set_text(&view.status.resolve(lookup));
    crate::possible::paint(&handles.update_channel_save, None, answer);
    // The draft half: settable, but nothing marked yet → nothing to save.
    if !handles
        .update_channel_radios
        .iter()
        .any(|radio| radio.is_active())
    {
        handles.update_channel_save.set_sensitive(false);
    }
}

/// Render the host-OS-maintenance indicator from `fauna.setup.status`'s `os_*`
/// fields (installers/vps.md § Host OS Maintenance § 4). The status line maps
/// through the shared `fauna_core::format::os_maintenance_status_label` (the same
/// state→key decision every app uses); the count badge shows the raw pending
/// count only when `> 0`; the restart-now button shows only when a reboot is
/// pending. A nest with no host channel reads no host-status file
/// (`host_status_present` false) → the line reads "OS status not reported by this
/// host" and neither the badge nor the button render.
pub fn set_nest_os_maintenance(
    handles: &AdminHandles,
    host_status_present: bool,
    security_updates_pending: u32,
    reboot_pending: bool,
) {
    handles.os_maintenance_status.set_text(
        &fauna_core::format::os_maintenance_status_label(
            host_status_present,
            security_updates_pending,
            reboot_pending,
        )
        .resolve(crate::i18n::strings::lookup),
    );
    if security_updates_pending > 0 {
        handles
            .os_updates_count
            .set_text(&security_updates_pending.to_string());
        handles.os_updates_count.set_visible(true);
    } else {
        handles.os_updates_count.set_visible(false);
    }
    handles.os_restart_now_button.set_visible(reboot_pending);
}

/// `admin-users-invite-code-copy-btn`'s press: write the minted `code` through
/// `write` ([`crate::clipboard::try_copy_text`] in production) and record the
/// outcome — confirmed on the button with the code as its `copied` attr (the
/// `account-actor-id-copy-btn` contract), a failure said on
/// `admin-users-action-error` (`common.copy_failed`). No code minted, nothing
/// to copy.
fn copy_minted_code(
    btn: &gtk::Button,
    action_error: &gtk::Label,
    code: &str,
    write: impl FnOnce(&str) -> Result<(), String>,
) {
    if code.is_empty() {
        return;
    }
    let outcome = write(code);
    crate::clipboard::record_copy_outcome(
        btn,
        action_error,
        admin::users_page::COPY_CODE,
        code,
        outcome,
    );
}

/// Surface a freshly minted invite-code token copyable: stash it for the copy
/// button and reveal the button (its tooltip carries the token so a headless
/// e2e can read it via `get_attr`).
pub fn show_minted_invite_code(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminInviteCodeCreateReply,
) {
    *handles.minted_code.borrow_mut() = reply.code.clone();
    handles
        .invite_copy_btn
        .set_tooltip_text(Some(&admin::users_page::minted_code(&reply.code)));
    handles.invite_copy_btn.set_visible(true);
}

// ---------------------------------------------------------------------------
// Dashboard sub-page (existing logic, extracted)
// ---------------------------------------------------------------------------

/// Attach hidden per-card E2E markers to a dashboard stat-card row:
/// `admin-stat-card-label` (the card's title text) + `admin-stat-card-value`.
/// Returns the value marker so the caller can fill it. One label+value pair PER
/// card lets the shared `dashboard_card_value(title)` e2e accessor match a card
/// by its title and read that card's value — the same contract every other app
/// implements (e.g. web's per-card `admin-stat-card-label`/`-value` divs in
/// apps/fauna-web/src/routes/admin/+page.svelte).
fn attach_stat_markers(row: &adw::ActionRow, title: &str) -> gtk::Label {
    let label_marker = gtk::Label::new(Some(title));
    label_marker.set_height_request(1);
    label_marker.set_overflow(gtk::Overflow::Hidden);
    crate::testid::set_test_id(&label_marker, ids::ADMIN_STAT_CARD_LABEL);
    row.add_suffix(&label_marker);
    let value_marker = gtk::Label::new(None);
    value_marker.set_height_request(1);
    value_marker.set_overflow(gtk::Overflow::Hidden);
    crate::testid::set_test_id(&value_marker, ids::ADMIN_STAT_CARD_VALUE);
    row.add_suffix(&value_marker);
    value_marker
}

struct DashboardHandles {
    stats_group: adw::PreferencesGroup,
    error: gtk::Label,
}

fn build_dashboard_page(client: &Rc<FaunaClient>) -> (adw::PreferencesPage, DashboardHandles) {
    let page = adw::PreferencesPage::new();

    // --- Nest Statistics group: the shared snapshot's cards, rebuilt per read ---
    // The heading is the group's visible title itself, a label of its own so
    // it carries its id (a 1 px id-carrier beside the group's own title was
    // text painted with no area, read by the layout walk at every class).
    let heading_group = adw::PreferencesGroup::new();
    let dashboard_heading = gtk::Label::new(Some(admin::view::NEST_STATISTICS));
    dashboard_heading.add_css_class("heading");
    dashboard_heading.set_xalign(0.0);
    dashboard_heading.set_wrap(true);
    crate::testid::set_test_id(&dashboard_heading, ids::ADMIN_DASHBOARD_HEADING);
    heading_group.add(&dashboard_heading);
    page.add(&heading_group);
    let stats_group = adw::PreferencesGroup::new();
    page.add(&stats_group);

    let error = build_error_label();
    let error_group = adw::PreferencesGroup::new();
    error_group.add(&error);
    page.add(&error_group);

    // The snapshot re-reads on every entry to the dashboard (no client cache),
    // the twin of tui's `subpage_load_op` — a map fires each time the stack
    // seats this page.
    {
        let client = Rc::clone(client);
        page.connect_map(move |_| client.fetch_admin_dashboard());
    }

    (page, DashboardHandles { stats_group, error })
}

// ---------------------------------------------------------------------------
// Settings sub-page (nav label "Tiers") — tier *definitions* only (policy;
// admission lives on the Users hub). The invite-code section moved to the Users
// hub's Invite section (2026-05-29, admin.md § 3); domain management moved to
// `admin-dns` (2026-05-25); the read-only storage-mode indicator + the Factory
// Reset danger zone moved to the Nest page (admin.md § Admin IA redesign,
// 2026-06-04). Editing a tier's caps in place is not yet surfaced — ui.yaml has
// no edit-field IDs for it (admin.md § 3 "view / edit", edit half pending
// approval-gated IDs), so this builds the display only. Returns the tier-item
// list box for the update path.
// ---------------------------------------------------------------------------

/// The add-a-tier form's inputs, kept so a successful create can clear them.
#[derive(Clone)]
pub struct TierAddForm {
    name: gtk::Entry,
    /// `[inbox, storage, devices, blob_size, feeds]` — the wire order of
    /// `fauna_client_admin::tier_create_request`.
    caps: [gtk::Entry; 5],
    /// `admin-settings-tier-add-button`, painted from [`Self::answer`].
    add: gtk::Button,
    /// Whether `fauna.admin.tiers.list` has answered: the form waits for it
    /// (`admin.md` § Errors & edge cases, *Controls wait for their read*).
    read: Rc<std::cell::Cell<bool>>,
}

impl TierAddForm {
    /// The fields' answer: the tiers read alone (the drafts never reach the
    /// inputs they are typed into).
    fn read_answer(&self) -> Possibility {
        Possibility::once_read(self.read.get())
    }

    /// The add button's answer: the tiers read first, then the shared
    /// `tier_create_possibility` over the name and the five cap drafts.
    fn answer(&self) -> Possibility {
        let texts = self.caps.each_ref().map(|c| c.text());
        self.read_answer()
            .and(fauna_client_admin::tier_create_possibility(
                &self.name.text(),
                texts.each_ref().map(|t| t.as_str()),
            ))
    }

    fn paint(&self) {
        let read = self.read_answer();
        crate::possible::paint(&self.name, None, read.clone());
        for cap in &self.caps {
            crate::possible::paint(cap, None, read.clone());
        }
        crate::possible::paint(&self.add, None, self.answer());
    }
}

/// Clear the add-a-tier form (after `fauna.admin.tiers.create` succeeded).
pub fn clear_tier_add_form(handles: &AdminHandles) {
    handles.tier_add_form.name.set_text("");
    for cap in &handles.tier_add_form.caps {
        cap.set_text("");
    }
}

/// The add-a-tier form (`admin-settings-tier-add-section`, admin.md § 3 →
/// *Defining a new tier*), a sibling of the tier rows so it shows on a fresh box
/// with no tiers. The section id rides the form's container (the e2e scopes the
/// five `admin-settings-tier-cap-*` entries under it, exactly as under a row).
/// Empty name / bad cap are refused locally through the shared
/// `fauna_client_admin::tier_create_request`, worded on the banner; the form
/// clears only once the nest accepts the create.
fn build_tier_add_form(client: &Rc<FaunaClient>) -> (gtk::Box, TierAddForm) {
    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 6);
    vbox.set_margin_top(8);
    vbox.set_margin_bottom(8);
    vbox.set_margin_start(20);
    vbox.set_margin_end(20);
    crate::testid::set_test_id(&vbox, ids::ADMIN_SETTINGS_TIER_ADD_SECTION);

    let heading = gtk::Label::new(Some(admin::settings_page::ADD_TIER_SECTION));
    heading.add_css_class("heading");
    heading.set_halign(gtk::Align::Start);
    vbox.append(&heading);

    let name_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let name_label = gtk::Label::new(Some(admin::settings_page::ADD_TIER_NAME));
    name_label.add_css_class("dim-label");
    name_label.set_halign(gtk::Align::Start);
    name_label.set_width_chars(16);
    name_label.set_xalign(0.0);
    name_row.append(&name_label);
    let name = gtk::Entry::builder().hexpand(true).build();
    crate::testid::set_test_id(&name, ids::ADMIN_SETTINGS_TIER_ADD_NAME_INPUT);
    name_row.append(&name);
    vbox.append(&name_row);

    let blank = |label: &str, test_id: &str| {
        let entry = build_cap_entry(&vbox, label, test_id, 0);
        entry.set_text("");
        entry
    };
    let caps = [
        blank(
            admin::settings_page::CAP_INBOX_BYTES,
            "admin-settings-tier-cap-inbox",
        ),
        blank(
            admin::settings_page::CAP_STORAGE_BYTES,
            "admin-settings-tier-cap-storage",
        ),
        blank(
            admin::settings_page::CAP_DEVICES,
            "admin-settings-tier-cap-devices",
        ),
        blank(
            admin::settings_page::CAP_BLOB_SIZE,
            "admin-settings-tier-cap-blob-size",
        ),
        blank(
            admin::settings_page::CAP_FEEDS,
            "admin-settings-tier-cap-feeds",
        ),
    ];

    let add = gtk::Button::with_label(admin::settings_page::ADD_TIER);
    add.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&add, ids::ADMIN_SETTINGS_TIER_ADD_BUTTON);
    // tui's `admin::Action::AddTier`.
    crate::offline_gate::declare_wire_kind(&add, "fauna.admin.tiers.create");
    let form = TierAddForm {
        name,
        caps,
        add,
        read: Rc::new(std::cell::Cell::new(false)),
    };
    // Painted from the shared `tier_create_possibility` on every keystroke in
    // the name or a cap (the clear after a create included).
    form.paint();
    for entry in std::iter::once(&form.name).chain(form.caps.iter()) {
        let form = form.clone();
        entry.connect_changed(move |_| form.paint());
    }
    {
        let client = Rc::clone(client);
        let form = form.clone();
        form.add.clone().connect_clicked(move |_| {
            // The painted answer, asked again: a refusal reads on
            // `error-message` with its own sentence and nothing is sent.
            if let Some(reason) = crate::possible::reason_text(&form.answer()) {
                client.report_localized_error(reason);
                return;
            }
            let texts = form.caps.each_ref().map(|c| c.text());
            let drafts = texts.each_ref().map(|t| t.as_str());
            if let Ok(req) = fauna_client_admin::tier_create_request(&form.name.text(), drafts) {
                client.add_admin_tier(req);
            }
        });
    }
    vbox.append(&form.add);

    (vbox, form)
}

fn build_settings_page(
    client: &Rc<FaunaClient>,
) -> (gtk::Box, gtk::ListBox, gtk::ListBox, TierAddForm) {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let heading = gtk::Label::new(Some(admin::settings_page::TITLE));
    heading.add_css_class("title-2");
    heading.set_margin_top(16);
    heading.set_margin_bottom(4);
    heading.set_margin_start(12);
    heading.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&heading, ids::ADMIN_SETTINGS_HEADING);
    outer.append(&heading);

    // ── Tier definitions (`admin-settings-tiers-section` + items) ────────────
    // The section anchor rides a `gtk::Label` (a bare Box/ActionRow doesn't
    // surface its id as a findable AT-SPI name — see `build_section`).
    let tiers_section = build_section("admin-settings-tiers-section", admin::settings_page::TIERS);

    let settings_tiers_list = gtk::ListBox::new();
    settings_tiers_list.set_selection_mode(gtk::SelectionMode::None);
    settings_tiers_list.add_css_class("boxed-list");
    settings_tiers_list.set_margin_start(8);
    settings_tiers_list.set_margin_end(8);
    settings_tiers_list.set_margin_bottom(8);
    let tiers_placeholder = adw::StatusPage::builder()
        .title(admin::settings_page::LOADING_TIERS)
        .icon_name("emblem-system-symbolic")
        .build();
    settings_tiers_list.set_placeholder(Some(&tiers_placeholder));
    tiers_section.append(&settings_tiers_list);
    let (tier_add_box, tier_add_form) = build_tier_add_form(client);
    tiers_section.append(&tier_add_box);
    outer.append(&tiers_section);

    // ── Membership designations (`admin-settings-membership-section` + items,
    // monetization.md § Pillar 4) — a link editor over the admin's own
    // subscription tiers, never a third tier list. ─────────────────────────
    let membership_section = build_section(
        "admin-settings-membership-section",
        admin::settings_page::MEMBERSHIP_SECTION,
    );

    let membership_tiers_list = gtk::ListBox::new();
    membership_tiers_list.set_selection_mode(gtk::SelectionMode::None);
    membership_tiers_list.add_css_class("boxed-list");
    membership_tiers_list.set_margin_start(8);
    membership_tiers_list.set_margin_end(8);
    membership_tiers_list.set_margin_bottom(8);
    let membership_placeholder = adw::StatusPage::builder()
        .title(admin::settings_page::LOADING_MEMBERSHIP)
        .icon_name("emblem-system-symbolic")
        .build();
    membership_tiers_list.set_placeholder(Some(&membership_placeholder));
    membership_section.append(&membership_tiers_list);
    outer.append(&membership_section);

    // Per-page `error-message` (cross-app rule #2: every page carries one).
    outer.append(&build_error_label());

    (
        outer,
        settings_tiers_list,
        membership_tiers_list,
        tier_add_form,
    )
}

/// The admin "Retire this server" section (`admin-nest-retire-section` /
/// `admin-nest-retire-button`): opens the `nest_retire` page in a window over
/// the live session (`views/onboarding/nest_retire.rs`). The page itself is
/// pre-auth by design — it talks to the person's cloud provider, never to the
/// nest — so the button needs no wire kind and stays live offline; the admin
/// entry only adds the inputs a session can supply (the nest's active local
/// domains, the account's held DNS credentials).
fn build_retire_section(client: &Rc<FaunaClient>) -> gtk::Box {
    let section = build_section(
        ids::ADMIN_NEST_RETIRE_SECTION,
        admin::nest_page::RETIRE_TITLE,
    );

    let row = adw::ActionRow::builder()
        .title(admin::nest_page::RETIRE_TITLE)
        .subtitle(admin::nest_page::RETIRE_DESC)
        .build();

    let retire_btn = gtk::Button::builder()
        .label(admin::nest_page::RETIRE_BUTTON)
        .valign(gtk::Align::Center)
        .css_classes(["destructive-action"])
        .build();
    crate::testid::set_test_id(&retire_btn, ids::ADMIN_NEST_RETIRE_BUTTON);
    {
        let client = Rc::clone(client);
        retire_btn.connect_clicked(move |btn| {
            let Some(parent) = btn.root().and_downcast::<gtk::Window>() else {
                return;
            };
            super::onboarding::nest_retire::open(
                &parent,
                super::onboarding::nest_retire::RetireOpen {
                    entry: super::onboarding::nest_retire::RetireEntry::Admin,
                    nest_url: Some(client.node_url().to_string()).filter(|u| !u.is_empty()),
                    local_domains: Some(client.local_domains_machine()),
                },
            );
        });
    }
    row.add_suffix(&retire_btn);

    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list.set_margin_start(8);
    list.set_margin_end(8);
    list.set_margin_bottom(8);
    list.append(&row);
    section.append(&list);

    section
}

/// The admin "Danger zone" — a destructive "Factory reset this nest" button
/// (`admin-factory-reset-button`) behind an `adw::AlertDialog` confirm. On
/// confirm it calls `FaunaClient::factory_reset`, which hits the Admin-gated
/// `fauna.admin.factory_reset`; the reply's claim code drives the re-onboard
/// (the message-pump `FactoryResetComplete` handler tears down the session and
/// re-seeds onboarding at claim-code with the code pre-filled). Admin-gated
/// **nest-side** — `fauna.admin.factory_reset` is `require_admin`, and that is
/// the whole boundary: the admin view itself is built regardless of `is_admin`
/// (only the sidebar *row* is gated, `app.rs`'s `show_admin_sidebar_row`), the
/// entry-level-never-content-level shape all 7 apps share
/// (`docs/goal/behavior/admin.md` § Entry-level, never content-level). v1 of the
/// kind has no extra cooldown gate (admin.rs § Factory reset). Per
/// `docs/goal/behavior/mail-bridge-lifecycle.md` § Factory reset.
fn build_factory_reset_section() -> gtk::Box {
    let section = build_section(
        "admin-factory-reset-section",
        admin::settings_page::FACTORY_RESET_SECTION,
    );

    let row = adw::ActionRow::builder()
        .title(admin::settings_page::FACTORY_RESET_TITLE)
        .subtitle(admin::settings_page::FACTORY_RESET_DESC)
        .build();

    let reset_btn = gtk::Button::builder()
        .label(admin::settings_page::FACTORY_RESET_BUTTON)
        .valign(gtk::Align::Center)
        .css_classes(["destructive-action"])
        .build();
    crate::testid::set_test_id(&reset_btn, ids::ADMIN_FACTORY_RESET_BUTTON);
    // Arming the confirm is LOCAL: the opener declares no wire kind and stays
    // live offline. The gated call is the reset itself, so the kind is declared
    // on the CONFIRM button inside the dialog (`with_wire_kind` below) — the
    // shape every app shares, asserted by
    // `test_offline_gate.py::test_the_admin_plane_desensitizes_with_no_nest`.
    reset_btn.connect_clicked(|btn| {
        crate::confirm_dialog::present_confirm(
            btn,
            crate::confirm_dialog::ConfirmSpec::new(
                admin::settings_page::FACTORY_RESET_CONFIRM_TITLE,
                crate::confirm_dialog::ConfirmBody::Text(
                    admin::settings_page::FACTORY_RESET_CONFIRM_BODY,
                ),
                "factory-reset",
                admin::settings_page::FACTORY_RESET_CONFIRM_BUTTON,
                admin::settings_page::FACTORY_RESET_CANCEL,
            )
            .with_confirm_id(ids::ADMIN_FACTORY_RESET_CONFIRM_BUTTON)
            .with_wire_kind("fauna.admin.factory_reset")
            .with_cancel_id(ids::ADMIN_FACTORY_RESET_CANCEL_BUTTON),
            || {
                if let Some(client) = crate::settings::get_client() {
                    client.factory_reset();
                } else {
                    tracing::error!("factory_reset: no client available");
                }
            },
        );
    });

    row.add_suffix(&reset_btn);

    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list.set_margin_start(8);
    list.set_margin_end(8);
    list.set_margin_bottom(8);
    list.append(&row);
    section.append(&list);

    section
}

// ---------------------------------------------------------------------------
// Update functions
// ---------------------------------------------------------------------------

/// Store the latest [`LocalDomainsSnapshot`] (active + soft-deleted +
/// `is_primary`) and re-render the unified admin-dns page. Called on every
/// `AdminLocalDomainsLoaded` (page load + after add/remove/restore).
pub fn set_local_domains_snapshot(
    handles: &AdminHandles,
    snapshot: &LocalDomainsSnapshot,
    client: &Rc<FaunaClient>,
) {
    *handles.last_local_domains.borrow_mut() = Some(snapshot.clone());
    render_admin_dns(handles, client);
}

/// Cache every account on the nest ([`AdminHandles::picker_users`]) — the option
/// source of the admin-dns catch-all + role-address pickers and both guardian
/// pickers — then re-render admin-dns and refill the guardian pickers, so each
/// populates whichever of its fetches landed first. Called from the
/// `AdminUsersLoaded` handler alongside the users-page + dashboard renders.
pub fn set_admin_picker_users(
    handles: &AdminHandles,
    users: &[fauna_client_admin::AdminUser],
    client: &Rc<FaunaClient>,
) {
    *handles.picker_users.borrow_mut() = Some(users.to_vec());
    render_admin_dns(handles, client);
    refresh_guardian_pickers(handles, client);
}

/// Store the latest [`DnsSnapshot`] (per-domain record matrix + verdicts) and
/// re-render the unified admin-dns page. Called on every `AdminDnsRecordsLoaded`.
pub fn set_dns_snapshot(handles: &AdminHandles, snapshot: &DnsSnapshot, client: &Rc<FaunaClient>) {
    *handles.last_dns.borrow_mut() = Some(snapshot.clone());
    render_admin_dns(handles, client);
}

// ---------------------------------------------------------------------------
// Bridges-pending sub-page (I3 Phase H — admin approves enrolled mail bridges)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Nest sub-page (`admin-nest`) — nest-wide settings (admin.md § N Nest). Holds
// the admin pairing toggle + the Factory Reset danger zone. Replaces the
// removed standalone Services page (the per-page-services redesign, admin.md
// § Admin IA redesign, 2026-06-04: the vestigial `bridge` + residue
// `algorithm` toggles were dropped, mail on/off is the Mail page's
// `admin-mail-enabled-toggle`, and the dns master switch lives on
// `admin-dns` as `admin-dns-manage-all-toggle`). The read-only storage-mode
// indicator is retired with the storage-mode question itself
// (storage-modes.md § no-modes).
// ---------------------------------------------------------------------------

/// Widget handles produced by [`build_nest_page`], folded into [`AdminHandles`].
struct NestPage {
    page: gtk::Box,
    /// `admin-service-pairing-toggle` + `-pairing-status` — reflective admin
    /// pairing knob (synced by `update_services`), guarded against the
    /// programmatic `set_active`.
    pairing_toggle: gtk::Switch,
    pairing_status: gtk::Label,
    pairing_guard: Rc<std::cell::Cell<bool>>,
    /// `admin-nest-serving-port-input` — the admin-set client-facing API serving
    /// port entry (seeded by `set_nest_serving_port` once `fauna.setup.status`
    /// lands; the save button drives `fauna.admin.set_serving_port`).
    serving_port_entry: gtk::Entry,
    /// Read-only hint shown only on a router-fronted nest (`set_nest_serving_port`
    /// flips its visibility from `fronted_by_router`).
    serving_port_hint: gtk::Label,
    /// Declared region (`admin-nest-region-*`) — see [`AdminHandles`]'s
    /// fields of the same name for what each holds.
    region_status: gtk::Label,
    region_authority: gtk::Label,
    region_staleness: gtk::Label,
    region_entry: gtk::Entry,
    region_withdraw: gtk::Button,
    drafts: NestDraftGates,
    /// Web-app origin (`admin-nest-web-app-origin-*`) — see
    /// [`AdminHandles::web_origin`].
    web_origin: WebOriginWidgets,
    web_origin_view: Rc<RefCell<Option<fauna_client_admin::AdminWebAppOriginView>>>,
    /// Update channel (`admin-nest-update-channel-*`) — see [`AdminHandles`]'s
    /// fields of the same name.
    update_channel_radios: [gtk::CheckButton; 3],
    update_channel_descs: [gtk::Label; 3],
    update_channel_status: gtk::Label,
    update_channel_save: gtk::Button,
    /// Host-OS-maintenance status line / count badge / restart-now button
    /// (set by `set_nest_os_maintenance` from `fauna.setup.status` `os_*`).
    os_maintenance_status: gtk::Label,
    os_updates_count: gtk::Label,
    os_restart_now_button: gtk::Button,
    /// Deployment identity (`admin-nest-seed-rotate-*`) — see [`AdminHandles`]'s
    /// fields of the same name for what each holds.
    seed_rotate_confirm_box: gtk::Box,
    seed_rotate_roster_box: gtk::Box,
    seed_rotate_reason: gtk::Label,
    seed_rotate_confirm_button: gtk::Button,
    seed_rotate_status: gtk::Label,
    seed_rotate_confirm: Rc<RefCell<Option<SeedRotateConfirmState>>>,
    /// Outside-app sign-in keys (`admin-nest-oauth-*`) — see [`AdminHandles::oauth`].
    oauth: Rc<OauthSectionCtx>,
    /// Legal takedown (`admin-nest-takedown-*`) — see [`AdminHandles::takedown_status`].
    takedown_status: gtk::Label,
    /// The page's `error-message` — see [`AdminHandles::nest_error`].
    error_label: gtk::Label,
}

/// Build one service row: a title label, a status badge `gtk::Label` carrying
/// `status_testid`, a native `gtk::Switch` carrying `toggle_testid` (the agent
/// actuates it via `set_active`), and a dim description below. The switch's
/// active state is *reflective* (synced from the fetched flag), so the caller
/// wires the `active-notify` handler behind a guard. Returns the row plus the
/// switch + status handles.
fn build_service_row(
    title: &str,
    desc: &str,
    toggle_testid: &str,
    status_testid: &str,
) -> (gtk::Box, gtk::Switch, gtk::Label) {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
    row.set_margin_start(12);
    row.set_margin_end(12);
    row.set_margin_top(8);
    row.set_margin_bottom(8);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);

    // Title rides its own label; the switch sits at the far right edge with the
    // status text between, mirroring the Adwaita layout.
    let title_label = gtk::Label::new(Some(title));
    title_label.set_halign(gtk::Align::Start);
    header.append(&title_label);

    let status = gtk::Label::new(None);
    status.set_halign(gtk::Align::End);
    status.set_hexpand(true);
    status.set_xalign(1.0);
    status.add_css_class("dim-label");
    crate::testid::set_test_id(&status, status_testid);
    header.append(&status);

    let toggle = gtk::Switch::builder()
        .active(false)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::End)
        .build();
    crate::testid::set_test_id(&toggle, toggle_testid);
    header.append(&toggle);

    row.append(&header);

    let desc_label = gtk::Label::new(Some(desc));
    desc_label.set_halign(gtk::Align::Start);
    desc_label.set_xalign(0.0);
    desc_label.set_wrap(true);
    desc_label.add_css_class("dim-label");
    row.append(&desc_label);

    (row, toggle, status)
}

thread_local! {
    /// The Feature limits section and the box [`paint_feature_limits`] owns.
    static FEATURE_LIMITS_SECTION: RefCell<Option<(gtk::Box, gtk::Box)>> =
        const { RefCell::new(None) };
}

/// Feature limits (`admin-nest-feature-limits-*`): one row per gated feature
/// the nest carries — its name, the admin's AUTHORED document in words, and the
/// edit button that opens the shared `feature-policy-editor` right under that
/// row. Hidden until the authored read answers (the section anchor registers on
/// real data, the `feature-limits-section` contract).
fn build_feature_limits_section() -> gtk::Box {
    use crate::i18n::strings::features as f;

    let section = build_section("admin-nest-feature-limits-section", f::ADMIN_SECTION_TITLE);
    section.set_visible(false);

    let desc = gtk::Label::new(Some(f::ADMIN_SECTION_DESC));
    desc.set_halign(gtk::Align::Start);
    desc.set_xalign(0.0);
    desc.set_wrap(true);
    desc.add_css_class("dim-label");
    desc.set_margin_start(12);
    desc.set_margin_end(12);
    section.append(&desc);

    // The one box `paint_feature_limits` clears and rebuilds.
    let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    rows_box.set_margin_start(12);
    rows_box.set_margin_end(12);
    section.append(&rows_box);

    FEATURE_LIMITS_SECTION.with_borrow_mut(|slot| *slot = Some((section.clone(), rows_box)));
    section
}

/// Repaint the Feature limits section from `crate::feature_editor`'s admin-host
/// state. **Paints; decides nothing** — every word is `fauna_client_features`'
/// (`AuthoredSurface::rows`, the editor's view-model), and the editor's tier
/// picks the write kind. A failed read gets its worded reason, never an empty
/// list that would read as "this nest gates nothing".
pub fn paint_feature_limits() {
    use crate::feature_editor::{Host, build_editor, open, with_state};
    use crate::i18n::strings::features as f;

    let Some((section, rows_box)) = FEATURE_LIMITS_SECTION.with_borrow(|s| s.clone()) else {
        return;
    };
    let Some((rows, failed, editing)) = with_state(Host::Admin, |s| {
        let rows = s.surface.as_ref().map(|surface| surface.rows());
        let editing = s.editor.as_ref().map(|e| e.feature_key().to_string());
        Some((rows, s.read_failed.clone(), editing))
    }) else {
        return;
    };
    // Not read yet: stay hidden.
    if rows.is_none() && failed.is_none() {
        return;
    }
    while let Some(child) = rows_box.first_child() {
        rows_box.remove(&child);
    }
    section.set_visible(true);
    if let Some(reason) = failed {
        let label = gtk::Label::new(Some(&reason));
        label.set_halign(gtk::Align::Start);
        label.set_wrap(true);
        rows_box.append(&label);
        return;
    }
    let lookup = crate::i18n::strings::lookup;
    for row in rows.unwrap_or_default() {
        let row_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        row_box.set_margin_top(6);
        row_box.set_margin_bottom(6);
        crate::testid::set_test_id(&row_box, ids::ADMIN_NEST_FEATURE_LIMITS_ROW);

        let name = gtk::Label::new(Some(&row.name.resolve(lookup)));
        name.set_halign(gtk::Align::Start);
        name.add_css_class("heading");
        crate::testid::set_test_id(&name, ids::ADMIN_NEST_FEATURE_LIMITS_NAME);
        row_box.append(&name);

        let summary = gtk::Label::new(Some(&row.summary.resolve(lookup)));
        summary.set_halign(gtk::Align::Start);
        summary.set_wrap(true);
        crate::testid::set_test_id(&summary, ids::ADMIN_NEST_FEATURE_LIMITS_SUMMARY);
        row_box.append(&summary);

        let edit = gtk::Button::with_label(f::ADMIN_EDIT);
        edit.set_halign(gtk::Align::Start);
        crate::testid::set_test_id(&edit, ids::ADMIN_NEST_FEATURE_LIMITS_EDIT_BUTTON);
        let feature = row.feature.clone();
        edit.connect_clicked(move |_| {
            open(Host::Admin, &feature);
            // The button is rebuilt by the repaint: do it off its own handler.
            gtk::glib::idle_add_local_once(paint_feature_limits);
        });
        row_box.append(&edit);

        if editing.as_deref() == Some(row.feature.as_str())
            && let Some(editor) = build_editor(Host::Admin, Rc::new(paint_feature_limits))
        {
            row_box.append(&editor);
        }
        rows_box.append(&row_box);
    }
}

/// Build the `admin-nest` sub-page: a heading + the admin pairing toggle
/// row + the Factory Reset danger zone + a per-page `error-message`. The
/// pairing toggle flips `fauna.admin.services.{list,update}` name "pairing"
/// via the shared `AdminClient` (`client.set_service`); it is reflective
/// (`update_services` syncs it from `AdminServicesListReply.services.pairing`),
/// so its `active-notify` handler is guarded against the programmatic
/// `set_active`. The pairing + Factory Reset strings reuse the
/// `settings_page` / `services_page` i18n namespaces (kept for the 5
/// not-yet-migrated clients); they consolidate under `nest_page` once all six
/// apps lift (en.yaml).
fn build_nest_page(client: &Rc<FaunaClient>) -> NestPage {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let heading = gtk::Label::new(Some(admin::nest_page::TITLE));
    heading.add_css_class("title-2");
    heading.set_margin_top(16);
    heading.set_margin_bottom(4);
    heading.set_margin_start(12);
    heading.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&heading, ids::ADMIN_NEST_HEADING);
    outer.append(&heading);

    // Page subtitle (`admin.nest_page.description`) — the other 5 clients render
    // a one-line description under the heading; lift it for parity (decorative,
    // no test id).
    let description = gtk::Label::new(Some(admin::nest_page::DESCRIPTION));
    description.add_css_class("dim-label");
    description.set_halign(gtk::Align::Start);
    description.set_wrap(true);
    description.set_xalign(0.0);
    description.set_margin_start(12);
    description.set_margin_bottom(8);
    outer.append(&description);

    // ── Host-OS maintenance (installers/vps.md § Host OS Maintenance § 4) ─────
    // A passive status line read from the `fauna.setup.status` `os_*` fields:
    // "OS up to date" (default — a nest with no host channel reports the
    // serde-default zeros) / "Security updates pending" / "Restart pending — …".
    // The state→line decision is shared (`fauna_core::format::os_maintenance_status_label`,
    // single-sourced across all 7 apps), the pending-update count renders as a
    // focused integer badge (`nest-os-updates-count`, shown only when
    // `os_security_updates_pending > 0`), and a "restart now" button
    // (`nest-os-restart-now-button`, shown only when `os_reboot_pending`) drives
    // `fauna.admin.request_host_restart` to expedite the otherwise idle-gated
    // reboot. Hydrated by `set_nest_os_maintenance` on every page show (the
    // `connect_map` refetch below — os_* can change at runtime, unlike the
    // claim-time storage mode).
    let os_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    os_row.set_margin_start(12);
    os_row.set_margin_end(12);
    os_row.set_margin_bottom(8);

    let os_maintenance_status = gtk::Label::new(Some(
        &fauna_core::format::os_maintenance_status_label(false, 0, false)
            .resolve(crate::i18n::strings::lookup),
    ));
    os_maintenance_status.add_css_class("dim-label");
    os_maintenance_status.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&os_maintenance_status, ids::NEST_OS_MAINTENANCE_STATUS);
    os_row.append(&os_maintenance_status);

    // Focused pending-updates count, split out of the categorical status line
    // (the line never carries the number — ratified in installers/vps.md § 4).
    let os_updates_count = gtk::Label::new(None);
    os_updates_count.add_css_class("dim-label");
    os_updates_count.set_halign(gtk::Align::Start);
    os_updates_count.set_visible(false);
    crate::testid::set_test_id(&os_updates_count, ids::NEST_OS_UPDATES_COUNT);
    os_row.append(&os_updates_count);

    let os_restart_now_button = gtk::Button::builder()
        .label(admin::nest_page::OS_RESTART_NOW)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::End)
        .hexpand(true)
        .build();
    os_restart_now_button.set_visible(false);
    crate::testid::set_test_id(&os_restart_now_button, ids::NEST_OS_RESTART_NOW_BUTTON);
    crate::offline_gate::declare_wire_kind(
        &os_restart_now_button,
        "fauna.admin.request_host_restart",
    );
    os_row.append(&os_restart_now_button);

    outer.append(&os_row);

    // Refetch `setup.status` whenever admin-nest is shown so the os_* indicator
    // reflects the host's current state (mirrors the `connect_map` refresh-on-show
    // in settings/{mail,logs}.rs). The login-time fetch in `AdminStatusLoaded`
    // seeds it; this keeps it live. The outside-app sign-in key set re-reads on
    // the same edge (tui's nav-edge `reflect_nest` reads it with the rest of the
    // page) — as its own result, so a failed read words its own section and
    // never blanks this one.
    {
        let client = Rc::clone(client);
        outer.connect_map(move |_| {
            client.fetch_nest_os_maintenance();
            client.fetch_oauth_issuer_keys();
            // The pairing toggle's reflective read, like every other read
            // this page's controls wait for: every entry asks it again
            // (`admin.md` § Errors & edge cases, *Controls wait for their
            // read*).
            client.fetch_admin_services();
        });
    }

    // Restart-now → `fauna.admin.request_host_restart` via the shared `AdminClient`
    // (no per-feature wrapper — a raw `fauna.admin.*` call, the serving-port twin).
    // The nest writes a `restart-requested` flag the host coordinator consumes; a
    // nest with no maintenance mount rejects `no_host`, surfaced on the page error.
    {
        let client = Rc::clone(client);
        os_restart_now_button.connect_clicked(move |_| client.request_host_restart());
    }

    // Per-page `error-message` (rule #2): the page-level error surface for a
    // failed `services.{list,update}` on the pairing toggle path, a press
    // refused before its read (pairing, NAT mode), the client-side
    // invalid-serving-port message, and the client-side invalid-region
    // message. Built first so every handler can target it; appended last to
    // sit at the page tail.
    let error_label = build_error_label();

    // ── Pairing (fauna.admin.services.update name="pairing") ─────────────────
    // The admin nest-level master switch for user-initiated nest pairing
    // (per-user multi-homing). Default on; off → the nest rejects
    // `fauna.pair.add` (pair_handlers.rs). The user-facing link/unlink surface
    // is settings/linked_nests.rs (linked-nests.md); this is the admin's only
    // pairing control. (Moved off the removed Services page.)
    let (pairing_row, pairing_toggle, pairing_status) = build_service_row(
        admin::services_page::PAIRING,
        admin::services_page::PAIRING_DESC,
        "admin-service-pairing-toggle",
        "admin-service-pairing-status",
    );
    // One `services.update` row, so one kind (tui's `admin::Action::TogglePairing`).
    crate::offline_gate::declare_wire_kind(&pairing_toggle, "fauna.admin.services.update");
    let pairing_guard = Rc::new(std::cell::Cell::new(false));
    // Whether `fauna.admin.services.list` has answered: the toggle waits for
    // it (`admin.md` § Errors & edge cases, *Controls wait for their read*),
    // never flipping a guessed `false`.
    let pairing_read = Rc::new(std::cell::Cell::new(false));
    {
        let client = Rc::clone(client);
        let guard = Rc::clone(&pairing_guard);
        let read = Rc::clone(&pairing_read);
        let err = error_label.clone();
        pairing_toggle.connect_active_notify(move |sw| {
            if guard.get() {
                return; // reflective sync from update_services, not a user click
            }
            if crate::possible::refused_toggle(
                sw,
                &Possibility::once_read(read.get()),
                &err,
                &guard,
            ) {
                return;
            }
            client.set_service("pairing".into(), sw.is_active());
        });
    }
    outer.append(&pairing_row);

    // ── Serving port (fauna.admin.set_serving_port) ──────────────────────────
    // The admin-set client-facing API serving port (nest/common.md § Serving
    // ports), the symmetric twin of the CalDAV port on admin-calendar. A
    // text_input + save button: the entry holds the in-progress edit, the save
    // button validates a u16 in [1, 65535] (invalid → error-message, no dispatch)
    // then drives the raw `fauna.admin.set_serving_port` kind via the shared
    // `AdminClient` (no policy machine — a `fauna.admin.*` call). Seeded from
    // `setup.status` (`serving_port`) by `set_nest_serving_port`. Governs only the
    // router-less direct listener; inert behind the :443 SNI router.
    let serving_port_row = gtk::Box::new(gtk::Orientation::Vertical, 2);
    serving_port_row.set_margin_start(12);
    serving_port_row.set_margin_end(12);
    serving_port_row.set_margin_top(8);
    serving_port_row.set_margin_bottom(8);

    let sp_title = gtk::Label::new(Some(admin::nest_page::SERVING_PORT_LABEL));
    sp_title.set_halign(gtk::Align::Start);
    serving_port_row.append(&sp_title);

    let sp_input_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let serving_port_entry = gtk::Entry::builder()
        .valign(gtk::Align::Center)
        .width_chars(12)
        .hexpand(true)
        .build();
    crate::testid::set_test_id(&serving_port_entry, ids::ADMIN_NEST_SERVING_PORT_INPUT);
    sp_input_row.append(&serving_port_entry);

    let serving_port_save = gtk::Button::builder()
        .label(admin::nest_page::SERVING_PORT_SAVE)
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    crate::testid::set_test_id(&serving_port_save, ids::ADMIN_NEST_SERVING_PORT_SAVE_BUTTON);
    // The entry beside it issues nothing; only the save does — the same split
    // tui declares (`admin::Action::SaveServingPort`), so typing stays possible
    // offline and only the commit is withheld.
    crate::offline_gate::declare_wire_kind(&serving_port_save, "fauna.admin.set_serving_port");
    sp_input_row.append(&serving_port_save);
    serving_port_row.append(&sp_input_row);

    let sp_desc = gtk::Label::new(Some(admin::nest_page::SERVING_PORT_DESC));
    sp_desc.set_halign(gtk::Align::Start);
    sp_desc.set_xalign(0.0);
    sp_desc.set_wrap(true);
    sp_desc.add_css_class("dim-label");
    serving_port_row.append(&sp_desc);

    // Read-only hint shown only when the nest sits behind the cloud :443 SNI
    // router (`fauna.setup.status` `fronted_by_router`): the entry + save button
    // are desensitized and this replaces the editable affordance with "served on
    // 443 by this deployment". Hidden on a direct listener (the default), where
    // the port is a genuine admin choice. nest/common.md § Serving ports.
    let serving_port_hint = gtk::Label::new(Some(admin::nest_page::SERVING_PORT_FRONTED_HINT));
    serving_port_hint.set_halign(gtk::Align::Start);
    serving_port_hint.set_xalign(0.0);
    serving_port_hint.set_wrap(true);
    serving_port_hint.add_css_class("dim-label");
    serving_port_hint.set_visible(false);
    serving_port_row.append(&serving_port_hint);

    outer.append(&serving_port_row);

    // ── NAT mode (fauna.setup.nat_mode via the shared AdminNatModeMachine) ───
    // The post-onboarding change surface for the axis the wizard's
    // nat_mode_choice confirmed once at claim (admin.md § Nest → NAT-mode
    // control). Radios + save + status off the shared machine
    // (`fauna_onboarding_machine::admin_nat_mode` — the same seam and commit
    // ceremony as the wizard page); labels reuse the onboarding.nat_mode
    // strings so both surfaces read identically. No defer button — navigating
    // away is the defer. Save stays enabled after success (mutable upsert; an
    // immediate re-flip is allowed).
    let nat_row = gtk::Box::new(gtk::Orientation::Vertical, 2);
    nat_row.set_margin_start(12);
    nat_row.set_margin_end(12);
    nat_row.set_margin_top(8);
    nat_row.set_margin_bottom(8);

    let nat_title = gtk::Label::new(Some(admin::nest_page::NAT_MODE_LABEL));
    nat_title.set_halign(gtk::Align::Start);
    nat_row.append(&nat_title);

    use crate::i18n::strings::onboarding::nat_mode as nat_strings;
    let nat_public_radio = gtk::CheckButton::with_label(nat_strings::PUBLIC_LABEL);
    nat_public_radio.set_margin_top(4);
    crate::testid::set_test_id(&nat_public_radio, ids::ADMIN_NEST_NAT_MODE_PUBLIC_RADIO);
    nat_row.append(&nat_public_radio);

    let nat_public_desc = gtk::Label::new(Some(nat_strings::PUBLIC_DESC));
    nat_public_desc.set_halign(gtk::Align::Start);
    nat_public_desc.set_xalign(0.0);
    nat_public_desc.set_wrap(true);
    nat_public_desc.add_css_class("dim-label");
    nat_row.append(&nat_public_desc);

    let nat_private_radio = gtk::CheckButton::with_label(nat_strings::PRIVATE_LABEL);
    nat_private_radio.set_group(Some(&nat_public_radio));
    nat_private_radio.set_margin_top(4);
    crate::testid::set_test_id(&nat_private_radio, ids::ADMIN_NEST_NAT_MODE_PRIVATE_RADIO);
    nat_row.append(&nat_private_radio);

    let nat_private_desc = gtk::Label::new(Some(nat_strings::PRIVATE_DESC));
    nat_private_desc.set_halign(gtk::Align::Start);
    nat_private_desc.set_xalign(0.0);
    nat_private_desc.set_wrap(true);
    nat_private_desc.add_css_class("dim-label");
    nat_row.append(&nat_private_desc);

    let nat_action_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    nat_action_row.set_margin_top(4);

    // Status line: renders the machine snapshot's message — the idle/saved
    // texts carry the live-vs-restart-applied caveat.
    let nat_status = gtk::Label::new(None);
    nat_status.set_halign(gtk::Align::Start);
    nat_status.set_xalign(0.0);
    nat_status.set_wrap(true);
    nat_status.set_hexpand(true);
    nat_status.add_css_class("dim-label");
    crate::testid::set_test_id(&nat_status, ids::ADMIN_NEST_NAT_MODE_STATUS);
    nat_action_row.append(&nat_status);

    let nat_save = gtk::Button::builder()
        .label(admin::nest_page::NAT_MODE_SAVE)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::End)
        .css_classes(["suggested-action"])
        .build();
    crate::testid::set_test_id(&nat_save, ids::ADMIN_NEST_NAT_MODE_SAVE_BUTTON);
    // The two radios are a local selection; the save is what signs and commits
    // it (tui's `admin::Action::SaveNatMode`).
    crate::offline_gate::declare_wire_kind(&nat_save, "fauna.setup.nat_mode");
    nat_action_row.append(&nat_save);
    nat_row.append(&nat_action_row);

    outer.append(&nat_row);

    // Wiring: dispatch-style — await an action on the worker runtime, then
    // re-render from the snapshot (the nat_mode_choice.rs idiom).
    let (nat_machine, nat_rehydrate): (_, Rc<dyn Fn()>) = {
        let machine = client.admin_nat_mode_machine();
        let nat_updating = Rc::new(std::cell::Cell::new(false));

        let nat_refresh: Rc<dyn Fn()> = Rc::new({
            let machine = machine.clone();
            let public_radio = nat_public_radio.clone();
            let private_radio = nat_private_radio.clone();
            let save = nat_save.clone();
            let status = nat_status.clone();
            let updating = Rc::clone(&nat_updating);
            move || {
                use fauna_onboarding_machine::{NatModeState, NodeMode};
                let snap = machine.snapshot();
                updating.set(true);
                match snap.selected_mode {
                    NodeMode::Public if !public_radio.is_active() => {
                        public_radio.set_active(true);
                    }
                    NodeMode::Private if !private_radio.is_active() => {
                        private_radio.set_active(true);
                    }
                    _ => {}
                }
                updating.set(false);
                // The radios and the save wait for `fauna.setup.status`
                // (`admin.md` § Errors & edge cases, *Controls wait for their
                // read*): a failed read leaves them blocked, never saving the
                // pre-selected `public` over a mode the page never read.
                let inflight = snap.state == NatModeState::Submitting;
                let select = nat_select_answer(&machine, inflight);
                crate::possible::paint(&public_radio, None, select.clone());
                crate::possible::paint(&private_radio, None, select);
                crate::possible::paint(&save, None, machine.save_possibility());
                status.set_text(&snap.message.resolve(crate::i18n::strings::lookup));
            }
        });

        // Radio toggles: guarded against the programmatic set_active above.
        {
            let machine = machine.clone();
            let updating = Rc::clone(&nat_updating);
            let refresh = Rc::clone(&nat_refresh);
            let err = error_label.clone();
            nat_public_radio.connect_toggled(move |r| {
                if updating.get() || !r.is_active() {
                    return;
                }
                // Refused before the read: the reason on `error-message`, and
                // the refresh puts the radios back on the machine's mode.
                let inflight =
                    machine.snapshot().state == fauna_onboarding_machine::NatModeState::Submitting;
                if !crate::possible::refused_at_press(&nat_select_answer(&machine, inflight), &err)
                {
                    machine.select(fauna_onboarding_machine::NodeMode::Public);
                }
                refresh();
            });
        }
        {
            let machine = machine.clone();
            let updating = Rc::clone(&nat_updating);
            let refresh = Rc::clone(&nat_refresh);
            let err = error_label.clone();
            nat_private_radio.connect_toggled(move |r| {
                if updating.get() || !r.is_active() {
                    return;
                }
                // Refused before the read: the reason on `error-message`, and
                // the refresh puts the radios back on the machine's mode.
                let inflight =
                    machine.snapshot().state == fauna_onboarding_machine::NatModeState::Submitting;
                if !crate::possible::refused_at_press(&nat_select_answer(&machine, inflight), &err)
                {
                    machine.select(fauna_onboarding_machine::NodeMode::Private);
                }
                refresh();
            });
        }

        // Save → sign + commit the mutable fauna.setup.nat_mode.
        {
            let machine = machine.clone();
            let refresh = Rc::clone(&nat_refresh);
            let err = error_label.clone();
            nat_save.connect_clicked(move |_| {
                if crate::possible::refused_at_press(&machine.save_possibility(), &err) {
                    return;
                }
                let m = machine.clone();
                let refresh = Rc::clone(&refresh);
                crate::async_helper::run_on_tokio(async move { m.submit().await }, move |()| {
                    refresh()
                });
            });
        }

        // Hydrate on every page show: pre-select the current node_mode from
        // fauna.setup.status (the mode can change from another client).
        let rehydrate: Rc<dyn Fn()> = {
            let machine = machine.clone();
            let refresh = Rc::clone(&nat_refresh);
            Rc::new(move || {
                let m = machine.clone();
                let refresh = Rc::clone(&refresh);
                crate::async_helper::run_on_tokio(async move { m.hydrate().await }, move |()| {
                    refresh()
                });
            })
        };
        {
            let rehydrate = Rc::clone(&rehydrate);
            outer.connect_map(move |_| rehydrate());
        }

        nat_refresh();
        (machine, rehydrate)
    };

    // ── Web-app origin (fauna.admin.web_app_origin.{get,set}) ────────────────
    // What this nest's own address answers: the app it ships, or a redirect to
    // the central origin (`admin.md` § N Nest → *Web-app origin*), directly
    // after NAT mode and mirroring its radio shape. Paint only: every sentence,
    // the `can_set` verdict and whether the section and its central radio
    // exist are the shared `admin_web_app_origin_view` fold (tui's
    // `admin/nest.rs`, the reference leg). The radios are a local selection;
    // the save commits it and repaints from the set's own reply.
    let web_origin_section = build_section(
        "admin-nest-web-app-origin-section",
        admin::nest_page::WEB_APP_ORIGIN_LABEL,
    );
    // Not painted until the read lands: whether the section exists is the
    // read's answer (`section_possibility`), never a guess withdrawn.
    web_origin_section.set_visible(false);
    let web_origin_view: Rc<RefCell<Option<fauna_client_admin::AdminWebAppOriginView>>> =
        Rc::new(RefCell::new(None));

    let web_origin_desc = gtk::Label::new(Some(admin::nest_page::WEB_APP_ORIGIN_DESC));
    web_origin_desc.set_halign(gtk::Align::Start);
    web_origin_desc.set_xalign(0.0);
    web_origin_desc.set_wrap(true);
    web_origin_desc.add_css_class("dim-label");
    web_origin_desc.set_margin_start(12);
    web_origin_desc.set_margin_end(12);
    web_origin_section.append(&web_origin_desc);

    let web_origin_bundled = gtk::CheckButton::with_label(admin::nest_page::WEB_APP_ORIGIN_BUNDLED);
    web_origin_bundled.set_margin_start(12);
    web_origin_bundled.set_margin_top(4);
    web_origin_bundled.set_sensitive(false);
    crate::testid::set_test_id(
        &web_origin_bundled,
        ids::ADMIN_NEST_WEB_APP_ORIGIN_BUNDLED_RADIO,
    );
    web_origin_section.append(&web_origin_bundled);

    let web_origin_central = gtk::CheckButton::with_label(
        &fauna_client_admin::AdminWebAppOriginView::default()
            .central_label
            .resolve(crate::i18n::strings::lookup),
    );
    web_origin_central.set_group(Some(&web_origin_bundled));
    web_origin_central.set_margin_start(12);
    web_origin_central.set_margin_top(4);
    web_origin_central.set_sensitive(false);
    crate::testid::set_test_id(
        &web_origin_central,
        ids::ADMIN_NEST_WEB_APP_ORIGIN_CENTRAL_RADIO,
    );
    web_origin_section.append(&web_origin_central);

    let web_origin_action_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    web_origin_action_row.set_margin_start(12);
    web_origin_action_row.set_margin_end(12);
    web_origin_action_row.set_margin_top(4);

    let web_origin_status = gtk::Label::new(Some(admin::nest_page::WEB_APP_ORIGIN_LOADING));
    web_origin_status.set_halign(gtk::Align::Start);
    web_origin_status.set_xalign(0.0);
    web_origin_status.set_wrap(true);
    web_origin_status.set_hexpand(true);
    web_origin_status.add_css_class("dim-label");
    crate::testid::set_test_id(&web_origin_status, ids::ADMIN_NEST_WEB_APP_ORIGIN_STATUS);
    web_origin_action_row.append(&web_origin_status);

    let web_origin_save = gtk::Button::builder()
        .label(admin::nest_page::WEB_APP_ORIGIN_SAVE)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::End)
        .css_classes(["suggested-action"])
        .build();
    web_origin_save.set_sensitive(false);
    crate::testid::set_test_id(&web_origin_save, ids::ADMIN_NEST_WEB_APP_ORIGIN_SAVE_BUTTON);
    crate::offline_gate::declare_wire_kind(&web_origin_save, "fauna.admin.web_app_origin.set");
    web_origin_action_row.append(&web_origin_save);
    web_origin_section.append(&web_origin_action_row);

    // The scope sentence — shown once the fold supplies it.
    let web_origin_scope = gtk::Label::new(None);
    web_origin_scope.set_halign(gtk::Align::Start);
    web_origin_scope.set_xalign(0.0);
    web_origin_scope.set_wrap(true);
    web_origin_scope.add_css_class("dim-label");
    web_origin_scope.set_margin_start(12);
    web_origin_scope.set_margin_end(12);
    web_origin_scope.set_visible(false);
    web_origin_section.append(&web_origin_scope);

    outer.append(&web_origin_section);

    let web_origin = WebOriginWidgets {
        section: web_origin_section,
        bundled: web_origin_bundled.clone(),
        central: web_origin_central.clone(),
        status: web_origin_status,
        scope: web_origin_scope,
        save: web_origin_save.clone(),
    };

    // Picking a radio is local: it only re-asks the save's answer with the
    // newly marked mode as the draft, over the view last painted.
    for radio in [&web_origin_bundled, &web_origin_central] {
        let w = web_origin.clone();
        let held = Rc::clone(&web_origin_view);
        radio.connect_toggled(move |_| {
            if let Some(view) = held.borrow().as_ref() {
                paint_web_app_origin_save(&w, view);
            }
        });
    }

    // Save → `fauna.admin.web_app_origin.set` with the marked radio's mode.
    {
        let client = Rc::clone(client);
        let bundled = web_origin_bundled.clone();
        let central = web_origin_central.clone();
        web_origin_save.connect_clicked(move |save| {
            use fauna_client_admin::WebAppOrigin;
            // The press asks the answer the save was painted from again.
            if !crate::possible::painted_possible(save) {
                return;
            }
            if central.is_active() {
                client.set_web_app_origin(WebAppOrigin::Central);
            } else if bundled.is_active() {
                client.set_web_app_origin(WebAppOrigin::Bundled);
            }
        });
    }

    // The nav-edge read: the choice can change from another session, so every
    // page show re-reads it.
    {
        let client = Rc::clone(client);
        outer.connect_map(move |_| {
            client.fetch_nest_web_app_origin();
        });
    }

    // ── Update channel (fauna.admin.update_channel.{get,set}) ────────────────
    // Which builds this nest installs on its own (`nest/update-channel.md` § The
    // UI; `admin.md` § N Nest → *Update channel*), directly after the web-app
    // origin and mirroring its radio shape. Paint only: the radios' labels and
    // descriptions and every status sentence are the shared
    // `admin_update_channel_view` fold's (tui's `admin/nest.rs`, the reference
    // leg). Until the read lands nothing is settable and no radio is marked. The
    // radios are a local selection; the save commits it and the section
    // repaints from the fresh read.
    let update_channel_section = build_section(
        "admin-nest-update-channel-section",
        admin::nest_page::UPDATE_CHANNEL_LABEL,
    );

    let update_channel_desc = gtk::Label::new(Some(admin::nest_page::UPDATE_CHANNEL_DESC));
    update_channel_desc.set_halign(gtk::Align::Start);
    update_channel_desc.set_xalign(0.0);
    update_channel_desc.set_wrap(true);
    update_channel_desc.add_css_class("dim-label");
    update_channel_desc.set_margin_start(12);
    update_channel_desc.set_margin_end(12);
    update_channel_section.append(&update_channel_desc);

    let update_channel_ids = [
        ids::ADMIN_NEST_UPDATE_CHANNEL_STABLE_RADIO,
        ids::ADMIN_NEST_UPDATE_CHANNEL_TEST_RADIO,
        ids::ADMIN_NEST_UPDATE_CHANNEL_DEV_RADIO,
    ];
    let update_channel_default = fauna_client_admin::AdminUpdateChannelView::default();
    let update_channel_radios: [gtk::CheckButton; 3] = std::array::from_fn(|i| {
        let option = &update_channel_default.options[i];
        let radio =
            gtk::CheckButton::with_label(&option.label.resolve(crate::i18n::strings::lookup));
        radio.set_margin_start(12);
        radio.set_margin_top(4);
        radio.set_sensitive(false);
        crate::testid::set_test_id(&radio, update_channel_ids[i]);
        radio
    });
    let update_channel_descs: [gtk::Label; 3] = std::array::from_fn(|i| {
        let option = &update_channel_default.options[i];
        let desc = gtk::Label::new(Some(
            &option.description.resolve(crate::i18n::strings::lookup),
        ));
        desc.set_halign(gtk::Align::Start);
        desc.set_xalign(0.0);
        desc.set_wrap(true);
        desc.add_css_class("dim-label");
        desc.set_margin_start(36);
        desc.set_margin_end(12);
        desc
    });
    for i in 0..3 {
        if i > 0 {
            update_channel_radios[i].set_group(Some(&update_channel_radios[0]));
        }
        update_channel_section.append(&update_channel_radios[i]);
        update_channel_section.append(&update_channel_descs[i]);
    }

    let update_channel_action_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    update_channel_action_row.set_margin_start(12);
    update_channel_action_row.set_margin_end(12);
    update_channel_action_row.set_margin_top(4);

    let update_channel_status = gtk::Label::new(Some(admin::nest_page::UPDATE_CHANNEL_LOADING));
    update_channel_status.set_halign(gtk::Align::Start);
    update_channel_status.set_xalign(0.0);
    update_channel_status.set_wrap(true);
    update_channel_status.set_hexpand(true);
    update_channel_status.add_css_class("dim-label");
    crate::testid::set_test_id(
        &update_channel_status,
        ids::ADMIN_NEST_UPDATE_CHANNEL_STATUS,
    );
    update_channel_action_row.append(&update_channel_status);

    let update_channel_save = gtk::Button::builder()
        .label(admin::nest_page::UPDATE_CHANNEL_SAVE)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::End)
        .css_classes(["suggested-action"])
        .build();
    update_channel_save.set_sensitive(false);
    crate::testid::set_test_id(
        &update_channel_save,
        ids::ADMIN_NEST_UPDATE_CHANNEL_SAVE_BUTTON,
    );
    crate::offline_gate::declare_wire_kind(&update_channel_save, "fauna.admin.update_channel.set");
    update_channel_action_row.append(&update_channel_save);
    update_channel_section.append(&update_channel_action_row);

    outer.append(&update_channel_section);

    // Picking a radio is local: it only arms the save.
    for radio in &update_channel_radios {
        let save = update_channel_save.clone();
        let radios = update_channel_radios.clone();
        radio.connect_toggled(move |_| {
            save.set_sensitive(
                radios[0].is_sensitive() && radios.iter().any(|radio| radio.is_active()),
            );
        });
    }

    // Save → `fauna.admin.update_channel.set` with the marked radio's channel.
    {
        let client = Rc::clone(client);
        let radios = update_channel_radios.clone();
        update_channel_save.connect_clicked(move |save| {
            // The press asks the answer the save was painted from again.
            if !crate::possible::painted_possible(save) {
                return;
            }
            if let Some(i) = radios.iter().position(|radio| radio.is_active()) {
                client.set_update_channel(fauna_client_admin::UpdateChannel::ALL[i]);
            }
        });
    }

    // The nav-edge read: the channel can change from another session, so every
    // page show re-reads it.
    {
        let client = Rc::clone(client);
        outer.connect_map(move |_| {
            client.fetch_nest_update_channel();
        });
    }

    // ── Declared region (fauna.admin.region.{get,set}) ───────────────────────
    // The deployment's legal situs — the region tier's one human choice
    // (region-blocking.md § Region determination; dynamic-features.md § The
    // region tier). Every rendering decision below is the shared
    // `fauna_client_admin::admin_region_view` fold (tui's `admin/nest.rs`, the
    // reference leg) — this file paints exactly what it hands back and wires
    // two buttons; it decides nothing about the plane (priority #2 — six apps
    // lift the same fold, and what an admin is told about a tier that can BIND
    // accounts here must not differ per app).
    // ⚠ DECLARED, NEVER DETECTED (ratified 2026-08-11): no detect/prefill
    // affordance may be added here — `parse_region_code` deliberately does not
    // even case-fold.
    let region_section = build_section("admin-nest-region-section", admin::nest_page::REGION_LABEL);

    let region_desc = gtk::Label::new(Some(admin::nest_page::REGION_DESC));
    region_desc.set_halign(gtk::Align::Start);
    region_desc.set_xalign(0.0);
    region_desc.set_wrap(true);
    region_desc.add_css_class("dim-label");
    region_desc.set_margin_start(12);
    region_desc.set_margin_end(12);
    region_section.append(&region_desc);

    // `admin-nest-region-status` — the declared region, or that none is
    // declared. A NORMAL state, never an error: a deployment that has never
    // declared is conforming (seeded by `set_nest_region` from the fold).
    let region_status = gtk::Label::new(Some(admin::nest_page::REGION_NONE));
    region_status.set_halign(gtk::Align::Start);
    region_status.set_xalign(0.0);
    region_status.set_wrap(true);
    region_status.set_margin_start(12);
    region_status.set_margin_top(4);
    crate::testid::set_test_id(&region_status, ids::ADMIN_NEST_REGION_STATUS);
    region_section.append(&region_status);

    // `admin-nest-region-authority` — present only while a region is
    // declared: before that there is no authority channel to describe, and
    // inventing a line about one would be a claim.
    let region_authority = gtk::Label::new(None);
    region_authority.set_halign(gtk::Align::Start);
    region_authority.set_xalign(0.0);
    region_authority.set_wrap(true);
    region_authority.add_css_class("dim-label");
    region_authority.set_margin_start(12);
    region_authority.set_visible(false);
    crate::testid::set_test_id(&region_authority, ids::ADMIN_NEST_REGION_AUTHORITY);
    region_section.append(&region_authority);

    // `admin-nest-region-staleness` — the nest-reported "act when you can"
    // warning, only when the channel is unreached. The rules already
    // received stay in force, so this is a caveat, never an outage.
    let region_staleness = gtk::Label::new(None);
    region_staleness.set_halign(gtk::Align::Start);
    region_staleness.set_xalign(0.0);
    region_staleness.set_wrap(true);
    region_staleness.add_css_class("dim-label");
    region_staleness.set_margin_start(12);
    region_staleness.set_visible(false);
    crate::testid::set_test_id(&region_staleness, ids::ADMIN_NEST_REGION_STALENESS);
    region_section.append(&region_staleness);

    let region_input_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    region_input_row.set_margin_start(12);
    region_input_row.set_margin_end(12);
    region_input_row.set_margin_top(8);

    let region_entry = gtk::Entry::builder()
        .valign(gtk::Align::Center)
        .width_chars(12)
        .hexpand(true)
        .build();
    region_entry.set_placeholder_text(Some(admin::nest_page::REGION_PLACEHOLDER));
    crate::testid::set_test_id(&region_entry, ids::ADMIN_NEST_REGION_INPUT);
    region_input_row.append(&region_entry);

    let region_save = gtk::Button::builder()
        .label(admin::nest_page::REGION_SAVE)
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    crate::testid::set_test_id(&region_save, ids::ADMIN_NEST_REGION_SAVE_BUTTON);
    crate::offline_gate::declare_wire_kind(&region_save, "fauna.admin.region.set");
    region_input_row.append(&region_save);
    region_section.append(&region_input_row);

    // `admin-nest-region-withdraw-button` — shown only while `can_withdraw`
    // (a region is declared). Withdrawing also retires the previous region's
    // feature-policy document nest-side (a document is one authority's
    // statement about deployments in its own region and must not survive a
    // change of situs).
    let region_withdraw = gtk::Button::builder()
        .label(admin::nest_page::REGION_WITHDRAW)
        .halign(gtk::Align::Start)
        .margin_start(12)
        .margin_top(4)
        .build();
    region_withdraw.set_visible(false);
    crate::testid::set_test_id(&region_withdraw, ids::ADMIN_NEST_REGION_WITHDRAW_BUTTON);
    crate::offline_gate::declare_wire_kind(&region_withdraw, "fauna.admin.region.set");
    region_section.append(&region_withdraw);

    outer.append(&region_section);

    // The nav-edge read (`admin.md` § N Nest → Declared region: folded on the
    // same read as the serving port): the nest's view can change without an
    // admin gesture here — another session declares, or the authority channel
    // goes quiet — so every page show re-reads both.
    {
        let client = Rc::clone(client);
        outer.connect_map(move |_| {
            client.fetch_nest_serving_port();
            client.fetch_nest_region();
        });
    }

    // ── Feature limits (fauna.features.policy.{get,update}) ──────────────────
    // The admin tier's authoring host (`admin.md` § N Nest → Feature limits),
    // directly after the declared region: two tiers of one plane side by side.
    // Paint only — see [`paint_feature_limits`].
    {
        let section = build_feature_limits_section();
        outer.append(&section);
        // The nav-edge read: the admin document can change from another
        // session, so every page show re-reads it.
        let client = Rc::clone(client);
        outer.connect_map(move |_| {
            client.fetch_feature_limits(crate::feature_editor::Host::Admin);
        });
    }

    // ── Deployment identity — the rotation ceremony (`box-recovery.md` §
    // Deployment-seed rotation), driven by the shared
    // plane drive (`deployment_seeds::rotate_deployment_seed`). Same inline-confirm shape as the
    // Factory reset below, with one thing the reset does not have: the
    // confirm's whole job is to name **the set that will inherit** before
    // dispatch (the doc's ordering rule), so the roster listing is not
    // decoration — it is the decision, and the confirm stays disabled until it
    // can be shown. Mirrors tui's `admin/nest.rs` (the reference leg).
    let seed_rotate_section = build_section(
        "admin-nest-seed-rotate-section",
        admin::nest_page::ROTATE_SEED_LABEL,
    );
    let seed_rotate_desc = gtk::Label::new(Some(admin::nest_page::ROTATE_SEED_DESC));
    seed_rotate_desc.set_halign(gtk::Align::Start);
    seed_rotate_desc.set_xalign(0.0);
    seed_rotate_desc.set_wrap(true);
    seed_rotate_desc.add_css_class("dim-label");
    seed_rotate_desc.set_margin_start(12);
    seed_rotate_desc.set_margin_end(12);
    seed_rotate_section.append(&seed_rotate_desc);

    let seed_rotate_button = gtk::Button::builder()
        .label(admin::nest_page::ROTATE_SEED_BUTTON)
        .halign(gtk::Align::Start)
        .margin_start(12)
        .margin_top(4)
        .build();
    crate::testid::set_test_id(&seed_rotate_button, ids::ADMIN_NEST_SEED_ROTATE_BUTTON);
    // The click only arms the confirm, but the ceremony behind it can end in
    // exactly one kind, so the ENTRY declares (the same reasoning as the
    // Factory reset button below).
    crate::offline_gate::declare_wire_kind(&seed_rotate_button, "fauna.admin.admins.list");
    seed_rotate_section.append(&seed_rotate_button);

    let seed_rotate_confirm_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    seed_rotate_confirm_box.set_margin_start(12);
    seed_rotate_confirm_box.set_margin_end(12);
    seed_rotate_confirm_box.set_margin_top(4);
    seed_rotate_confirm_box.set_visible(false);

    let seed_rotate_confirm_body =
        gtk::Label::new(Some(admin::nest_page::ROTATE_SEED_CONFIRM_BODY));
    seed_rotate_confirm_body.set_halign(gtk::Align::Start);
    seed_rotate_confirm_body.set_xalign(0.0);
    seed_rotate_confirm_body.set_wrap(true);
    seed_rotate_confirm_box.append(&seed_rotate_confirm_body);

    // Roster-row container — one label per inheritor, painted only from a
    // resolved roster. `Loading` and `Failed` deliberately paint NO rows: an
    // empty list beside a live confirm would read as "nobody inherits", the
    // one wrong thing this surface must never say.
    let seed_rotate_roster_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    seed_rotate_confirm_box.append(&seed_rotate_roster_box);

    let seed_rotate_reason = gtk::Label::new(None);
    seed_rotate_reason.set_halign(gtk::Align::Start);
    seed_rotate_reason.set_xalign(0.0);
    seed_rotate_reason.set_wrap(true);
    seed_rotate_reason.add_css_class("dim-label");
    seed_rotate_reason.set_visible(false);
    crate::testid::set_test_id(
        &seed_rotate_reason,
        ids::ADMIN_NEST_SEED_ROTATE_ROSTER_REASON,
    );
    seed_rotate_confirm_box.append(&seed_rotate_reason);

    let seed_rotate_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let seed_rotate_confirm_button = gtk::Button::builder()
        .label(admin::nest_page::ROTATE_SEED_CONFIRM_BUTTON)
        .css_classes(["destructive-action"])
        .sensitive(false)
        .build();
    crate::testid::set_test_id(
        &seed_rotate_confirm_button,
        ids::ADMIN_NEST_SEED_ROTATE_CONFIRM_BUTTON,
    );
    crate::offline_gate::declare_wire_kind(
        &seed_rotate_confirm_button,
        "fauna.admin.deployment_seed.rotate",
    );
    seed_rotate_buttons.append(&seed_rotate_confirm_button);

    let seed_rotate_cancel_button = gtk::Button::builder()
        .label(admin::nest_page::ROTATE_SEED_CANCEL_BUTTON)
        .build();
    crate::testid::set_test_id(
        &seed_rotate_cancel_button,
        ids::ADMIN_NEST_SEED_ROTATE_CANCEL_BUTTON,
    );
    seed_rotate_buttons.append(&seed_rotate_cancel_button);
    seed_rotate_confirm_box.append(&seed_rotate_buttons);

    seed_rotate_section.append(&seed_rotate_confirm_box);

    let seed_rotate_status = gtk::Label::new(None);
    seed_rotate_status.set_halign(gtk::Align::Start);
    seed_rotate_status.set_xalign(0.0);
    seed_rotate_status.set_wrap(true);
    seed_rotate_status.set_margin_start(12);
    seed_rotate_status.set_visible(false);
    crate::testid::set_test_id(&seed_rotate_status, ids::ADMIN_NEST_SEED_ROTATE_STATUS);
    seed_rotate_section.append(&seed_rotate_status);

    outer.append(&seed_rotate_section);

    // The armed confirm's state — `None` while un-armed. See `AdminHandles`'s
    // field of the same name for the disarm-before-dispatch discipline.
    let seed_rotate_confirm: Rc<RefCell<Option<SeedRotateConfirmState>>> =
        Rc::new(RefCell::new(None));

    {
        let client = Rc::clone(client);
        let state = Rc::clone(&seed_rotate_confirm);
        let confirm_box = seed_rotate_confirm_box.clone();
        let roster_box = seed_rotate_roster_box.clone();
        let reason = seed_rotate_reason.clone();
        let confirm_button = seed_rotate_confirm_button.clone();
        let status = seed_rotate_status.clone();
        seed_rotate_button.connect_clicked(move |_| {
            // Arm into `Loading` FIRST, so the confirm exists (disabled) from
            // the same frame the button was pressed — a confirm that
            // appeared only once the network answered would read as a dead
            // button under load.
            *state.borrow_mut() = Some(SeedRotateConfirmState::Loading);
            status.set_visible(false);
            render_seed_rotate(
                &state.borrow(),
                &confirm_box,
                &roster_box,
                &reason,
                &confirm_button,
            );
            client.load_seed_rotate_roster();
        });
    }
    {
        let state = Rc::clone(&seed_rotate_confirm);
        let confirm_box = seed_rotate_confirm_box.clone();
        let roster_box = seed_rotate_roster_box.clone();
        let reason = seed_rotate_reason.clone();
        let confirm_button = seed_rotate_confirm_button.clone();
        seed_rotate_cancel_button.connect_clicked(move |_| {
            *state.borrow_mut() = None;
            render_seed_rotate(
                &state.borrow(),
                &confirm_box,
                &roster_box,
                &reason,
                &confirm_button,
            );
        });
    }
    {
        let client = Rc::clone(client);
        let state = Rc::clone(&seed_rotate_confirm);
        let confirm_box = seed_rotate_confirm_box.clone();
        let roster_box = seed_rotate_roster_box.clone();
        let reason = seed_rotate_reason.clone();
        let confirm_button = seed_rotate_confirm_button.clone();
        let status = seed_rotate_status.clone();
        seed_rotate_confirm_button.connect_clicked(move |_| {
            // Disarm FIRST (the bridges-rotate discipline): a double click
            // must not dispatch a second ceremony, which would chain a
            // *second* rotation onto the first and strand a successor nobody
            // marked.
            let armed = state.borrow_mut().take();
            let Some(SeedRotateConfirmState::Ready(view)) = armed else {
                // Re-arm: the roster never answered (or this fired while
                // Loading/Failed — the button is disabled then, but a
                // just-landed disable can race a queued click), so there is
                // nothing to confirm against and the admin keeps the surface
                // they had.
                *state.borrow_mut() = armed;
                return;
            };
            if !view.can_confirm {
                *state.borrow_mut() = Some(SeedRotateConfirmState::Ready(view));
                return;
            }
            render_seed_rotate(
                &state.borrow(),
                &confirm_box,
                &roster_box,
                &reason,
                &confirm_button,
            );
            status.set_text(admin::nest_page::ROTATE_SEED_WORKING);
            status.set_visible(true);
            client.rotate_deployment_seed();
        });
    }

    // ── Outside-app sign-in keys (`fauna.oauth.*`; authorization-server.md §
    // The issuer → *Two rotation arms*) — the nest-held OAuth issuer key set
    // and its second signer, the refresh-token secret. Directly after the
    // deployment identity: the same class of deployment crypto, no nav entry
    // (admin.md § N Nest → Outside-app sign-in keys). Paint only — every
    // sentence is a shared `fauna_client_admin` fold, and the four gestures'
    // guards live in the GTK-free `OauthSectionState`. Mirrors tui's
    // `admin/nest.rs` `oauth_elements` (the reference leg).
    let (oauth_section, oauth_widgets) = build_oauth_section();
    outer.append(&oauth_section);
    let oauth = Rc::new(OauthSectionCtx {
        state: RefCell::new(OauthSectionState::default()),
        widgets: oauth_widgets,
    });
    render_oauth(&oauth);
    wire_oauth_section(&oauth, client);

    // ── Legal takedown (`fauna.moderation.legal_takedown`; moderation.md §
    // Legal takedown → Invocation surface, ruled 2026-08-16). Every gating/wording decision is the shared
    // `fauna_client_moderation::takedown` fold (`takedown_form_view` /
    // `takedown_verdict`) — this section paints and wires; nothing here
    // decides. Same inline arm→confirm→dispatch shape as the deployment-
    // identity rotation above, but simpler: the confirm has no async
    // intermediate — `takedown_form_view` is pure, so the arm control's
    // sensitivity + reason recompute synchronously on every keystroke/toggle,
    // never behind a "Loading" state. Mirrors tui's `admin/nest.rs` (the
    // reference leg).
    let takedown_section = build_section(
        "admin-nest-takedown-section",
        admin::nest_page::TAKEDOWN_LABEL,
    );
    let takedown_desc = gtk::Label::new(Some(admin::nest_page::TAKEDOWN_DESC));
    takedown_desc.set_halign(gtk::Align::Start);
    takedown_desc.set_xalign(0.0);
    takedown_desc.set_wrap(true);
    takedown_desc.add_css_class("dim-label");
    takedown_desc.set_margin_start(12);
    takedown_desc.set_margin_end(12);
    takedown_section.append(&takedown_desc);

    let takedown_content_id_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    takedown_content_id_row.set_margin_start(12);
    takedown_content_id_row.set_margin_end(12);
    takedown_content_id_row.set_margin_top(8);
    let takedown_content_id_label =
        gtk::Label::new(Some(admin::nest_page::TAKEDOWN_CONTENT_ID_LABEL));
    takedown_content_id_row.append(&takedown_content_id_label);
    let takedown_content_id_entry = gtk::Entry::builder()
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    crate::testid::set_test_id(
        &takedown_content_id_entry,
        ids::ADMIN_NEST_TAKEDOWN_CONTENT_ID_INPUT,
    );
    takedown_content_id_row.append(&takedown_content_id_entry);
    takedown_section.append(&takedown_content_id_row);

    let takedown_type_post_radio =
        gtk::CheckButton::with_label(admin::nest_page::TAKEDOWN_TYPE_POST);
    takedown_type_post_radio.set_active(true);
    takedown_type_post_radio.set_margin_start(12);
    takedown_type_post_radio.set_margin_top(4);
    crate::testid::set_test_id(
        &takedown_type_post_radio,
        ids::ADMIN_NEST_TAKEDOWN_TYPE_POST_RADIO,
    );
    takedown_section.append(&takedown_type_post_radio);

    let takedown_type_conversation_radio =
        gtk::CheckButton::with_label(admin::nest_page::TAKEDOWN_TYPE_CONVERSATION);
    takedown_type_conversation_radio.set_group(Some(&takedown_type_post_radio));
    takedown_type_conversation_radio.set_margin_start(12);
    crate::testid::set_test_id(
        &takedown_type_conversation_radio,
        ids::ADMIN_NEST_TAKEDOWN_TYPE_CONVERSATION_RADIO,
    );
    takedown_section.append(&takedown_type_conversation_radio);

    let takedown_reference_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    takedown_reference_row.set_margin_start(12);
    takedown_reference_row.set_margin_end(12);
    takedown_reference_row.set_margin_top(8);
    let takedown_reference_label =
        gtk::Label::new(Some(admin::nest_page::TAKEDOWN_REFERENCE_LABEL));
    takedown_reference_row.append(&takedown_reference_label);
    let takedown_reference_entry = gtk::Entry::builder()
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    crate::testid::set_test_id(
        &takedown_reference_entry,
        ids::ADMIN_NEST_TAKEDOWN_REFERENCE_INPUT,
    );
    takedown_reference_row.append(&takedown_reference_entry);
    takedown_section.append(&takedown_reference_row);

    let takedown_restore_checkbox =
        gtk::CheckButton::with_label(admin::nest_page::TAKEDOWN_RESTORE_LABEL);
    takedown_restore_checkbox.set_margin_start(12);
    takedown_restore_checkbox.set_margin_top(4);
    crate::testid::set_test_id(
        &takedown_restore_checkbox,
        ids::ADMIN_NEST_TAKEDOWN_RESTORE_CHECKBOX,
    );
    takedown_section.append(&takedown_restore_checkbox);

    // The disabled arm control owes its reason (walk I5's spirit) — decorative,
    // no test id (ui.yaml declares none for it; tui's twin is unregistered
    // `Element::chrome`).
    let takedown_reason = gtk::Label::new(None);
    takedown_reason.set_halign(gtk::Align::Start);
    takedown_reason.set_xalign(0.0);
    takedown_reason.set_wrap(true);
    takedown_reason.add_css_class("dim-label");
    takedown_reason.set_margin_start(12);
    takedown_reason.set_margin_top(4);
    takedown_reason.set_visible(false);
    takedown_section.append(&takedown_reason);

    let takedown_button = gtk::Button::builder()
        .label(admin::nest_page::TAKEDOWN_ARM_TAKEDOWN)
        .halign(gtk::Align::Start)
        .margin_start(12)
        .margin_top(8)
        .css_classes(["destructive-action"])
        .sensitive(false)
        .build();
    crate::testid::set_test_id(&takedown_button, ids::ADMIN_NEST_TAKEDOWN_BUTTON);
    crate::offline_gate::declare_wire_kind(&takedown_button, "fauna.moderation.legal_takedown");
    takedown_section.append(&takedown_button);

    let takedown_confirm_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    takedown_confirm_box.set_margin_start(12);
    takedown_confirm_box.set_margin_end(12);
    takedown_confirm_box.set_margin_top(4);
    takedown_confirm_box.set_visible(false);

    let takedown_confirm_summary = gtk::Label::new(None);
    takedown_confirm_summary.set_halign(gtk::Align::Start);
    takedown_confirm_summary.set_xalign(0.0);
    takedown_confirm_summary.set_wrap(true);
    crate::testid::set_test_id(
        &takedown_confirm_summary,
        ids::ADMIN_NEST_TAKEDOWN_CONFIRM_SUMMARY,
    );
    takedown_confirm_box.append(&takedown_confirm_summary);

    let takedown_confirm_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let takedown_confirm_button = gtk::Button::builder()
        .label(admin::nest_page::TAKEDOWN_CONFIRM_BUTTON_TAKEDOWN)
        .css_classes(["destructive-action"])
        .build();
    crate::testid::set_test_id(
        &takedown_confirm_button,
        ids::ADMIN_NEST_TAKEDOWN_CONFIRM_BUTTON,
    );
    crate::offline_gate::declare_wire_kind(
        &takedown_confirm_button,
        "fauna.moderation.legal_takedown",
    );
    takedown_confirm_buttons.append(&takedown_confirm_button);

    let takedown_cancel_button = gtk::Button::builder()
        .label(admin::nest_page::TAKEDOWN_CANCEL_BUTTON)
        .build();
    crate::testid::set_test_id(
        &takedown_cancel_button,
        ids::ADMIN_NEST_TAKEDOWN_CANCEL_BUTTON,
    );
    takedown_confirm_buttons.append(&takedown_cancel_button);
    takedown_confirm_box.append(&takedown_confirm_buttons);

    takedown_section.append(&takedown_confirm_box);

    let takedown_status = gtk::Label::new(None);
    takedown_status.set_halign(gtk::Align::Start);
    takedown_status.set_xalign(0.0);
    takedown_status.set_wrap(true);
    takedown_status.set_margin_start(12);
    takedown_status.set_visible(false);
    crate::testid::set_test_id(&takedown_status, ids::ADMIN_NEST_TAKEDOWN_STATUS);
    takedown_section.append(&takedown_status);

    outer.append(&takedown_section);

    // The user-reports queue (`admin-nest-reports-section`, moderation.md
    // § User-initiated reporting → *Where it lands*), directly after the
    // console whose inbox it is. *Open takedown* pre-fills that console with
    // the reported subject and NO citation — the arm stays disabled until the
    // admin types one — so it needs the console's own widgets.
    let reports_prefill: Rc<dyn Fn(&fauna_client_moderation::TakedownForm)> = {
        let content_id = takedown_content_id_entry.clone();
        let post_radio = takedown_type_post_radio.clone();
        let conversation_radio = takedown_type_conversation_radio.clone();
        let reference = takedown_reference_entry.clone();
        let restore = takedown_restore_checkbox.clone();
        let confirm_box = takedown_confirm_box.clone();
        let status = takedown_status.clone();
        Rc::new(move |form| {
            content_id.set_text(&form.content_id);
            match form.content_type {
                fauna_client_moderation::TakedownContentType::Post => post_radio.set_active(true),
                fauna_client_moderation::TakedownContentType::Conversation => {
                    conversation_radio.set_active(true)
                }
            }
            // A fresh draft: no citation, take-down not restore, and any armed
            // confirm disarmed — it named different content.
            reference.set_text("");
            restore.set_active(false);
            confirm_box.set_visible(false);
            status.set_visible(false);
        })
    };
    outer.append(&build_reports_section(client, reports_prefill));
    // The nest's published rules (`admin-nest-rules-section` — nest-rules.md
    // § The shared rule editor (a)), after the reports queue and its blocked
    // list, as on tui and web.
    outer.append(&build_nest_rules_section(client));

    // The armed confirm's captured form — `None` while un-armed. Mirrors
    // tui's `AdminState::takedown_confirm`: captured at arm time and never
    // re-derived while armed, so a field the admin keeps typing after arming
    // cannot silently change what the confirm named. Consumed (`take()`) by
    // the confirm click before dispatch — disarm-before-dispatch, so a double
    // click cannot dispatch a second compulsory act.
    let takedown_armed: Rc<RefCell<Option<fauna_client_moderation::TakedownForm>>> =
        Rc::new(RefCell::new(None));

    // Recompute the arm control's label/sensitivity + reason from the shared
    // fold — called on every field change, never a per-app guess (decisions
    // 1/2 in `takedown.rs`'s module doc: a citation-less takedown is never
    // armable, but a note-less restore is).
    refresh_takedown_arm(
        &takedown_content_id_entry,
        &takedown_type_conversation_radio,
        &takedown_reference_entry,
        &takedown_restore_checkbox,
        &takedown_button,
        &takedown_reason,
    ); // the initial empty-form state (button disabled, no reason shown yet)
    for widget in [&takedown_content_id_entry, &takedown_reference_entry] {
        let content_id = takedown_content_id_entry.clone();
        let conversation_radio = takedown_type_conversation_radio.clone();
        let reference = takedown_reference_entry.clone();
        let restore = takedown_restore_checkbox.clone();
        let button = takedown_button.clone();
        let reason = takedown_reason.clone();
        widget.connect_changed(move |_| {
            refresh_takedown_arm(
                &content_id,
                &conversation_radio,
                &reference,
                &restore,
                &button,
                &reason,
            );
        });
    }
    for widget in [
        &takedown_type_post_radio,
        &takedown_type_conversation_radio,
        &takedown_restore_checkbox,
    ] {
        let content_id = takedown_content_id_entry.clone();
        let conversation_radio = takedown_type_conversation_radio.clone();
        let reference = takedown_reference_entry.clone();
        let restore = takedown_restore_checkbox.clone();
        let button = takedown_button.clone();
        let reason = takedown_reason.clone();
        widget.connect_toggled(move |_| {
            refresh_takedown_arm(
                &content_id,
                &conversation_radio,
                &reference,
                &restore,
                &button,
                &reason,
            );
        });
    }

    // Arm — capture the form + fold now, so the confirm names exactly what a
    // later dispatch will send even if the admin keeps typing.
    {
        let content_id = takedown_content_id_entry.clone();
        let conversation_radio = takedown_type_conversation_radio.clone();
        let reference = takedown_reference_entry.clone();
        let restore = takedown_restore_checkbox.clone();
        let armed = Rc::clone(&takedown_armed);
        let confirm_box = takedown_confirm_box.clone();
        let confirm_summary = takedown_confirm_summary.clone();
        let confirm_button = takedown_confirm_button.clone();
        let status = takedown_status.clone();
        takedown_button.connect_clicked(move |_| {
            let form =
                current_takedown_form(&content_id, &conversation_radio, &reference, &restore);
            let view = fauna_client_moderation::takedown_form_view(&form);
            if !view.can_submit {
                // The button renders disabled with the fold's stated reason; a
                // driver-forced press must not arm what the guard refuses.
                return;
            }
            status.set_visible(false);
            confirm_summary.set_text(&view.confirm_summary.resolve(crate::i18n::strings::lookup));
            confirm_button.set_label(&view.confirm_label.resolve(crate::i18n::strings::lookup));
            *armed.borrow_mut() = Some(form);
            confirm_box.set_visible(true);
        });
    }

    // Cancel — disarms, touching nothing.
    {
        let armed = Rc::clone(&takedown_armed);
        let confirm_box = takedown_confirm_box.clone();
        takedown_cancel_button.connect_clicked(move |_| {
            *armed.borrow_mut() = None;
            confirm_box.set_visible(false);
        });
    }

    // Confirm — disarm FIRST (the seed-rotate discipline): a double click
    // must not dispatch a second compulsory act.
    {
        let client = Rc::clone(client);
        let armed = Rc::clone(&takedown_armed);
        let confirm_box = takedown_confirm_box.clone();
        let status = takedown_status.clone();
        takedown_confirm_button.connect_clicked(move |_| {
            let Some(form) = armed.borrow_mut().take() else {
                return;
            };
            confirm_box.set_visible(false);
            status.set_text(admin::nest_page::TAKEDOWN_WORKING);
            status.set_visible(true);
            client.submit_takedown(form);
        });
    }

    // ── Retire this server (`nest-retirement.md` § Layout & flow) ────────────
    // Beside Factory reset and worded sharply apart from it: reset wipes a box
    // the admin keeps, retire destroys the box.
    outer.append(&build_retire_section(client));

    // ── Danger zone — Factory reset (`fauna.admin.factory_reset`) ────────────
    // Moved off Settings (admin.md § Admin IA redesign): a nest-wide concern.
    outer.append(&build_factory_reset_section());

    let drafts = NestDraftGates {
        serving_port_entry: serving_port_entry.clone(),
        serving_port_save: serving_port_save.clone(),
        serving_port_fronted: Rc::new(std::cell::Cell::new(None)),
        region_entry: region_entry.clone(),
        region_save: region_save.clone(),
        region_read: Rc::new(std::cell::Cell::new(false)),
        pairing_toggle: pairing_toggle.clone(),
        pairing_read: Rc::clone(&pairing_read),
    };
    drafts.connect();

    // The reconnect re-read (`admin.md` § Errors & edge cases, *Controls wait
    // for their read*): with the page on screen and any of the reads its
    // controls wait for unanswered — the services list (pairing), the status
    // read (NAT mode, serving port) or the region — every one of them is
    // asked again, as an entry would; an answered page keeps its drafts.
    {
        let gates = drafts.clone();
        let client = Rc::clone(client);
        crate::admin_reread::register_widget(
            "admin-nest",
            &outer,
            move || {
                gates.pairing_read.get()
                    && gates.region_read.get()
                    && gates.serving_port_fronted.get().is_some()
                    && nat_machine.select_possibility().is_possible()
            },
            move || {
                client.fetch_admin_services();
                client.fetch_nest_serving_port();
                client.fetch_nest_region();
                nat_rehydrate();
            },
        );
    }

    // Serving-port save → the painted answer asked again (the shared
    // `serving_port_possibility`: a port in [1, 65535]; a refusal reads on
    // error-message, no dispatch), else `set_serving_port` (mirrors the
    // admin_calendar CalDAV-port save).
    {
        let client = Rc::clone(client);
        let gates = drafts.clone();
        let err = error_label.clone();
        serving_port_save.connect_clicked(move |_| {
            if crate::possible::refused_at_press(&gates.serving_port_answer(), &err) {
                return;
            }
            if let Some(port) = fauna_core::format::parse_port(&gates.serving_port_entry.text()) {
                err.set_visible(false);
                client.set_serving_port(port);
            }
        });
    }

    // Region save → the painted answer asked again (the shared
    // `region_possibility` over `parse_region_code`; declared, never detected —
    // no case-fold; region-blocking.md), a refusal on error-message, no
    // dispatch — the serving-port shape. Mirrors tui's `Action::SaveRegion`.
    {
        let client = Rc::clone(client);
        let gates = drafts.clone();
        let err = error_label.clone();
        region_save.connect_clicked(move |_| {
            if crate::possible::refused_at_press(&gates.region_answer(), &err) {
                return;
            }
            if let Ok(region) = fauna_client_admin::parse_region_code(&gates.region_entry.text()) {
                err.set_visible(false);
                client.set_region(Some(region));
            }
        });
    }

    // Region withdraw → `fauna.admin.region.set` with the region absent;
    // nothing to validate. Mirrors tui's `Action::WithdrawRegion`.
    {
        let client = Rc::clone(client);
        region_withdraw.connect_clicked(move |_| {
            client.set_region(None);
        });
    }

    outer.append(&error_label);

    NestPage {
        page: outer,
        pairing_toggle,
        pairing_status,
        pairing_guard,
        serving_port_entry,
        serving_port_hint,
        region_status,
        region_authority,
        region_staleness,
        region_entry,
        region_withdraw,
        drafts,
        web_origin: web_origin.clone(),
        web_origin_view,
        update_channel_radios,
        update_channel_descs,
        update_channel_status,
        update_channel_save,
        os_maintenance_status,
        os_updates_count,
        os_restart_now_button,
        seed_rotate_confirm_box,
        seed_rotate_roster_box,
        seed_rotate_reason,
        seed_rotate_confirm_button,
        seed_rotate_status,
        seed_rotate_confirm,
        oauth,
        takedown_status,
        error_label,
    }
}

/// Re-render the deployment-identity rotation confirm surface from `state`
/// (mirrors tui's `nest_elements` seed-rotate block, `apps/fauna-tui/src/admin/nest.rs`
/// — the reference leg). Called both synchronously from the arm/cancel/confirm
/// click handlers (`build_nest_page`, same-frame paint) and from the
/// `DataMessage::SeedRotateRosterLoaded` pump handler once the roster read
/// resolves.
fn render_seed_rotate(
    state: &Option<SeedRotateConfirmState>,
    confirm_box: &gtk::Box,
    roster_box: &gtk::Box,
    reason: &gtk::Label,
    confirm_button: &gtk::Button,
) {
    clear_box(roster_box);
    let Some(armed) = state else {
        confirm_box.set_visible(false);
        return;
    };
    confirm_box.set_visible(true);
    let (rows, reason_text, enabled): (
        &[fauna_client_admin::SeedRotationInheritor],
        Option<String>,
        bool,
    ) = match armed {
        SeedRotateConfirmState::Loading => (
            &[],
            Some(admin::nest_page::ROTATE_SEED_ROSTER_LOADING.to_string()),
            false,
        ),
        SeedRotateConfirmState::Failed(message) => (&[], Some(message.clone()), false),
        SeedRotateConfirmState::Ready(view) => (
            view.inheritors.as_slice(),
            view.blocked_reason
                .as_ref()
                .map(|r| r.clone().resolve(crate::i18n::strings::lookup)),
            view.can_confirm,
        ),
    };
    for inheritor in rows {
        let label = gtk::Label::new(Some(&inheritor.label));
        label.set_halign(gtk::Align::Start);
        crate::testid::set_test_id(&label, ids::ADMIN_NEST_SEED_ROTATE_ROSTER_ITEM);
        roster_box.append(&label);
    }
    match reason_text {
        Some(text) => {
            reason.set_text(&text);
            reason.set_visible(true);
        }
        None => {
            reason.set_text("");
            reason.set_visible(false);
        }
    }
    confirm_button.set_sensitive(enabled);
}

/// `DataMessage::SeedRotateRosterLoaded` handler — the roster read resolved
/// (or failed); repaint from the new state. Guarded on still being armed: a
/// cancel click before the read lands sets `seed_rotate_confirm` back to
/// `None`, and a late-arriving roster must not silently re-arm the confirm
/// the admin already dismissed (mirrors tui's `Outcome::SeedRotateRoster`
/// handler, `admin/mod.rs`).
pub fn set_seed_rotate_roster(handles: &AdminHandles, state: SeedRotateConfirmState) {
    if handles.seed_rotate_confirm.borrow().is_none() {
        return;
    }
    *handles.seed_rotate_confirm.borrow_mut() = Some(state);
    render_seed_rotate(
        &handles.seed_rotate_confirm.borrow(),
        &handles.seed_rotate_confirm_box,
        &handles.seed_rotate_roster_box,
        &handles.seed_rotate_reason,
        &handles.seed_rotate_confirm_button,
    );
}

/// `DataMessage::SeedRotated` handler — the ceremony's own verdict
/// (`fauna_client_config::seed_rotation_verdict`). Not `error-message`: the
/// outcome that matters most (`predecessor_marked: false`) is a *success with
/// a caveat*, which an error line would misreport.
pub fn set_seed_rotate_status(handles: &AdminHandles, status: String) {
    handles.seed_rotate_status.set_text(&status);
    handles.seed_rotate_status.set_visible(true);
}

/// How often a replaced key's countdown is re-counted while the page shows.
/// Its line says whole minutes rounded up, so a tick well under a minute keeps
/// it true to the minute; the tick repaints nothing unless a replaced key is
/// still counting down.
const OAUTH_COUNTDOWN_TICK_SECS: u32 = 15;

/// Build the `admin-nest-oauth-*` section's widgets, in tui's element order —
/// client-free, so a test can paint it without a nest; [`wire_oauth_section`]
/// attaches the gestures. Every control exists from construction: the three
/// buttons are disabled, never hidden, until the set has answered, and the
/// confirm trio lives in a box [`render_oauth`] reveals only while armed.
fn build_oauth_section() -> (gtk::Box, OauthWidgets) {
    let section = build_section(ids::ADMIN_NEST_OAUTH_SECTION, admin::nest_page::OAUTH_LABEL);
    let desc = gtk::Label::new(Some(admin::nest_page::OAUTH_DESC));
    desc.set_halign(gtk::Align::Start);
    desc.set_xalign(0.0);
    desc.set_wrap(true);
    desc.add_css_class("dim-label");
    desc.set_margin_start(12);
    desc.set_margin_end(12);
    section.append(&desc);

    // Key-row container — one label per served key, painted only from an
    // answered read (the seed-rotate roster's rule).
    let keys_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    keys_box.set_margin_start(12);
    keys_box.set_margin_end(12);
    keys_box.set_margin_top(4);
    section.append(&keys_box);

    let key_reason = gtk::Label::new(Some(admin::nest_page::OAUTH_KEYS_LOADING));
    key_reason.set_halign(gtk::Align::Start);
    key_reason.set_xalign(0.0);
    key_reason.set_wrap(true);
    key_reason.add_css_class("dim-label");
    key_reason.set_margin_start(12);
    key_reason.set_margin_end(12);
    key_reason.set_margin_top(4);
    crate::testid::set_test_id(&key_reason, ids::ADMIN_NEST_OAUTH_KEY_REASON);
    section.append(&key_reason);

    // The ordinary arm and its cost, side by side: it dispatches on the press
    // (nothing breaks — the outgoing key stays accepted for the horizon), so
    // its cost is stated beside it rather than in a confirm.
    let rotate_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    rotate_row.set_margin_start(12);
    rotate_row.set_margin_end(12);
    rotate_row.set_margin_top(8);
    let rotate_button = gtk::Button::builder()
        .label(admin::nest_page::OAUTH_ROTATE_BUTTON)
        .valign(gtk::Align::Center)
        .sensitive(false)
        .build();
    crate::testid::set_test_id(&rotate_button, ids::ADMIN_NEST_OAUTH_ROTATE_BUTTON);
    crate::offline_gate::declare_wire_kind(&rotate_button, "fauna.oauth.rotate_issuer_key");
    rotate_row.append(&rotate_button);
    let rotate_cost = gtk::Label::new(None);
    rotate_cost.set_halign(gtk::Align::Start);
    rotate_cost.set_xalign(0.0);
    rotate_cost.set_wrap(true);
    rotate_cost.set_hexpand(true);
    rotate_cost.add_css_class("dim-label");
    rotate_cost.set_visible(false);
    rotate_row.append(&rotate_cost);
    section.append(&rotate_row);

    // The two forced arms. Arming dispatches nothing, so neither declares a
    // wire kind (tui's `wire_kind` answers `None` for both) — the confirm
    // below carries the armed arm's.
    let arms_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    arms_row.set_margin_start(12);
    arms_row.set_margin_end(12);
    arms_row.set_margin_top(4);
    let force_rotate_button = gtk::Button::builder()
        .label(admin::nest_page::OAUTH_FORCE_ROTATE_BUTTON)
        .sensitive(false)
        .build();
    crate::testid::set_test_id(
        &force_rotate_button,
        ids::ADMIN_NEST_OAUTH_FORCE_ROTATE_BUTTON,
    );
    arms_row.append(&force_rotate_button);
    let secret_force_rotate_button = gtk::Button::builder()
        .label(admin::nest_page::OAUTH_SECRET_FORCE_ROTATE_BUTTON)
        .sensitive(false)
        .build();
    crate::testid::set_test_id(
        &secret_force_rotate_button,
        ids::ADMIN_NEST_OAUTH_SECRET_FORCE_ROTATE_BUTTON,
    );
    arms_row.append(&secret_force_rotate_button);
    section.append(&arms_row);

    // The one shared forced confirm — revealed only while an arm is armed.
    let confirm_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    confirm_box.set_margin_start(12);
    confirm_box.set_margin_end(12);
    confirm_box.set_margin_top(4);
    confirm_box.set_visible(false);

    let confirm_summary = gtk::Label::new(None);
    confirm_summary.set_halign(gtk::Align::Start);
    confirm_summary.set_xalign(0.0);
    confirm_summary.set_wrap(true);
    crate::testid::set_test_id(&confirm_summary, ids::ADMIN_NEST_OAUTH_CONFIRM_SUMMARY);
    confirm_box.append(&confirm_summary);

    let confirm_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let confirm_button = gtk::Button::builder()
        .css_classes(["destructive-action"])
        .build();
    crate::testid::set_test_id(&confirm_button, ids::ADMIN_NEST_OAUTH_CONFIRM_BUTTON);
    // Gated from construction on the key arm's kind; it is hidden until an arm
    // is armed, and every arm re-declares the kind it will actually dispatch
    // (`wire_oauth_section`).
    crate::offline_gate::declare_wire_kind(
        &confirm_button,
        fauna_client_admin::IssuerForcedArm::IssuerKey.kind(),
    );
    confirm_buttons.append(&confirm_button);
    let cancel_button = gtk::Button::builder()
        .label(admin::nest_page::OAUTH_CANCEL_BUTTON)
        .build();
    crate::testid::set_test_id(&cancel_button, ids::ADMIN_NEST_OAUTH_CANCEL_BUTTON);
    confirm_buttons.append(&cancel_button);
    confirm_box.append(&confirm_buttons);
    section.append(&confirm_box);

    let status = gtk::Label::new(None);
    status.set_halign(gtk::Align::Start);
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.set_margin_start(12);
    status.set_margin_end(12);
    status.set_margin_top(4);
    status.set_visible(false);
    crate::testid::set_test_id(&status, ids::ADMIN_NEST_OAUTH_STATUS);
    section.append(&status);

    (
        section,
        OauthWidgets {
            keys_box,
            key_reason,
            rotate_cost,
            rotate_button,
            force_rotate_button,
            secret_force_rotate_button,
            confirm_box,
            confirm_summary,
            confirm_button,
            cancel_button,
            status,
        },
    )
}

/// Attach the `admin-nest-oauth-*` section's four gestures and its countdown
/// tick. Each gesture runs its [`OauthSectionState`] transition and repaints
/// synchronously BEFORE it dispatches, so a disarmed confirm is gone from the
/// tree the moment the click returns. The closures hold the context WEAKLY:
/// [`AdminHandles::oauth`] owns it, and a strong capture would tie it into a
/// cycle with its own buttons that kept the tick alive past the page.
fn wire_oauth_section(ctx: &Rc<OauthSectionCtx>, client: &Rc<FaunaClient>) {
    let w = &ctx.widgets;
    {
        let client = Rc::clone(client);
        let ctx = Rc::downgrade(ctx);
        w.rotate_button.connect_clicked(move |_| {
            let Some(ctx) = ctx.upgrade() else {
                return;
            };
            let dispatch = ctx.state.borrow_mut().press_rotate();
            render_oauth(&ctx);
            if dispatch {
                client.rotate_oauth_issuer_key();
            }
        });
    }
    for (button, arm) in [
        (
            &w.force_rotate_button,
            fauna_client_admin::IssuerForcedArm::IssuerKey,
        ),
        (
            &w.secret_force_rotate_button,
            fauna_client_admin::IssuerForcedArm::SessionSecret,
        ),
    ] {
        let ctx = Rc::downgrade(ctx);
        button.connect_clicked(move |_| {
            let Some(ctx) = ctx.upgrade() else {
                return;
            };
            ctx.state.borrow_mut().arm(arm);
            // The one confirm button dispatches whichever arm is armed, so the
            // offline gate must decide on THAT arm's kind: re-declare once the
            // arm has decided (`offline_gate::declare_wire_kind`'s
            // persistent-tree form of tui's `Action::wire_kind`).
            let armed_kind = ctx.state.borrow().confirm.as_ref().map(|a| a.arm.kind());
            if let Some(kind) = armed_kind {
                crate::offline_gate::declare_wire_kind(&ctx.widgets.confirm_button, kind);
            }
            render_oauth(&ctx);
        });
    }
    {
        let ctx = Rc::downgrade(ctx);
        w.cancel_button.connect_clicked(move |_| {
            let Some(ctx) = ctx.upgrade() else {
                return;
            };
            ctx.state.borrow_mut().cancel();
            render_oauth(&ctx);
        });
    }
    {
        let client = Rc::clone(client);
        let ctx = Rc::downgrade(ctx);
        w.confirm_button.connect_clicked(move |_| {
            let Some(ctx) = ctx.upgrade() else {
                return;
            };
            // Disarm first (inside `press_confirm`), then repaint, THEN
            // dispatch: a double click finds no confirm left to press, so it
            // cannot drop the very key the first press minted.
            let arm = ctx.state.borrow_mut().press_confirm();
            render_oauth(&ctx);
            if let Some(arm) = arm {
                client.force_rotate_oauth_issuer(arm);
            }
        });
    }
    // A replaced key's line counts down against the wall clock at paint (tui
    // repaints every frame); a GTK label is painted once, so re-count it on a
    // tick — only while the page shows and a replaced key is still counting.
    // Breaks itself once the section is gone.
    {
        let ctx = Rc::downgrade(ctx);
        glib::timeout_add_seconds_local(OAUTH_COUNTDOWN_TICK_SECS, move || {
            let Some(ctx) = ctx.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let counting = ctx.widgets.keys_box.is_mapped()
                && ctx
                    .state
                    .borrow()
                    .answered()
                    .is_some_and(|view| view.keys.iter().any(|k| !k.signing));
            if counting {
                render_oauth(&ctx);
            }
            glib::ControlFlow::Continue
        });
    }
}

/// Repaint the whole `admin-nest-oauth-*` section from its state (mirrors
/// tui's `oauth_elements`, `apps/fauna-tui/src/admin/nest.rs` — the reference
/// leg). Paint only: every sentence is a shared `fauna_client_admin` fold
/// resolved here, and the enabled flags read the same `controls_live` test
/// the gestures refuse on.
fn render_oauth(ctx: &OauthSectionCtx) {
    let state = ctx.state.borrow();
    let w = &ctx.widgets;
    let lookup = crate::i18n::strings::lookup;

    // The key rows, painted ONLY from an answered read (the seed-rotate
    // roster's rule): "not asked yet" and "couldn't find out" get the reason
    // line instead, never an empty list that would read as "no keys".
    clear_box(&w.keys_box);
    let reason = match &state.keys {
        OauthKeysRead::Ready(view) => {
            // The countdown is the point of a replaced key's line, so it is
            // counted against the wall clock at paint; the instant it counts
            // to is the nest's own.
            let now = fauna_core::data::Timestamp::now_secs_or_zero();
            for row in &view.keys {
                let label = gtk::Label::new(Some(
                    &fauna_client_admin::issuer_key_row_label(row, now).resolve(lookup),
                ));
                label.set_halign(gtk::Align::Start);
                label.set_xalign(0.0);
                label.set_wrap(true);
                crate::testid::set_test_id(&label, ids::ADMIN_NEST_OAUTH_KEY_ITEM);
                w.keys_box.append(&label);
            }
            None
        }
        OauthKeysRead::Failed(reason) => Some(reason.clone()),
        OauthKeysRead::Unread => Some(admin::nest_page::OAUTH_KEYS_LOADING.to_string()),
    };
    match reason {
        Some(text) => {
            w.key_reason.set_text(&text);
            w.key_reason.set_visible(true);
        }
        None => {
            w.key_reason.set_text("");
            w.key_reason.set_visible(false);
        }
    }

    // The ordinary arm states its cost beside itself (it has no confirm) —
    // once there is a set for the cost to be about.
    match state.answered() {
        Some(view) => {
            w.rotate_cost
                .set_text(&fauna_client_admin::issuer_key_rotate_cost(view).resolve(lookup));
            w.rotate_cost.set_visible(true);
        }
        None => {
            w.rotate_cost.set_text("");
            w.rotate_cost.set_visible(false);
        }
    }

    // All three controls are live exactly when the set has answered and no
    // call is in flight — disabled, never hidden, beside the reason otherwise.
    let live = state.controls_live();
    w.rotate_button.set_sensitive(live);
    w.force_rotate_button.set_sensitive(live);
    w.secret_force_rotate_button.set_sensitive(live);

    // The armed confirm renders the CAPTURED fold — never a re-fold of a set
    // that landed after arming.
    match &state.confirm {
        Some(armed) => {
            w.confirm_summary
                .set_text(&armed.view.summary.resolve(lookup));
            w.confirm_button
                .set_label(&armed.view.confirm_label.resolve(lookup));
            w.confirm_box.set_visible(true);
        }
        None => w.confirm_box.set_visible(false),
    }

    // The verdict, its own element — not `error-message`: every success here
    // has consequences worth words, and a failure must not claim nothing
    // changed.
    match &state.status {
        Some(status) => {
            w.status.set_text(status);
            w.status.set_visible(true);
        }
        None => {
            w.status.set_text("");
            w.status.set_visible(false);
        }
    }
}

/// `DataMessage::OauthKeysLoaded` handler — the page's entry/refresh read of
/// the issuer key set landed (rows, or the worded reason line).
pub fn set_oauth_keys(handles: &AdminHandles, keys: OauthKeysRead) {
    handles.oauth.state.borrow_mut().keys_loaded(keys);
    render_oauth(&handles.oauth);
}

/// `DataMessage::OauthDone` handler — a sign-in key control's verdict and the
/// key set re-read after it, painted together (tui's `Outcome::OauthDone`).
pub fn set_oauth_done(handles: &AdminHandles, status: String, keys: OauthKeysRead) {
    handles.oauth.state.borrow_mut().done(status, keys);
    render_oauth(&handles.oauth);
}

/// Read the legal-takedown console's current widget values into the shared
/// draft type (`moderation.md` § Legal takedown → Invocation surface) — the
/// single read point both the live-refresh handlers and the arm click share,
/// so they cannot disagree about what "the form" currently holds.
/// The reports queue (`admin-nest-reports-section` — `moderation.md`
/// § User-initiated reporting → *Where it lands*), beside the takedown console
/// whose inbox it is. Paint only: every word is the shared `queue_row_view`
/// fold (`crate::report::queue_row_text`), and a row's three verbs are exactly
/// the levers the goal doc names — a door to the console
/// (`admin-nest-report-open-takedown-button`, posts and messages only, per
/// `can_open_takedown`) and two records (`-acted-button`, `-dismiss-button`).
/// Rows paint flat and indexed, the Moderation-page convention, so the e2e
/// counts and clicks them by index. The queue is read each time the page
/// arrives (the section maps), and its `loaded` bit keeps a read still in
/// flight from claiming "No open reports".
fn build_reports_section(
    client: &Rc<FaunaClient>,
    prefill: Rc<dyn Fn(&fauna_client_moderation::TakedownForm)>,
) -> gtk::Box {
    struct Queue {
        rows: gtk::Box,
        loading: gtk::Label,
        empty: gtk::Label,
        status: gtk::Label,
        client: Rc<FaunaClient>,
        prefill: Rc<dyn Fn(&fauna_client_moderation::TakedownForm)>,
        // The admin block (`moderation.md` § Admin block of a reported item):
        // the blocked list below the queue, and the one armed confirm Block and
        // Unblock share. `armed` is the captured `(report_id, restore)` — `None`
        // while un-armed — and the summary is folded once, at arm time.
        blocked_rows: gtk::Box,
        blocked_loading: gtk::Label,
        blocked_empty: gtk::Label,
        confirm_box: gtk::Box,
        confirm_summary: gtk::Label,
        confirm_button: gtk::Button,
        block_status: gtk::Label,
        armed: RefCell<Option<(String, bool)>>,
    }

    fn reload(queue: &Rc<Queue>) {
        let nest = std::sync::Arc::clone(queue.client.nest_rpc());
        let queue_for_paint = Rc::clone(queue);
        crate::async_helper::spawn_with_snapshot(
            &queue.client.runtime_handle(),
            move || crate::report::read_queue(nest),
            move |read| paint(&queue_for_paint, read, None),
        );
        let nest = std::sync::Arc::clone(queue.client.nest_rpc());
        let queue = Rc::clone(queue);
        crate::async_helper::spawn_with_snapshot(
            &queue.client.runtime_handle(),
            move || crate::report::read_blocked(nest),
            move |read| paint_blocked(&queue, read),
        );
    }

    /// Arm the shared confirm for one report (`restore` false = Block, true =
    /// Unblock): capture the target, fold the summary over the row the admin is
    /// looking at, show the confirm.
    fn arm(
        queue: &Rc<Queue>,
        report_id: &str,
        summary: String,
        confirm_label: &str,
        restore: bool,
    ) {
        *queue.armed.borrow_mut() = Some((report_id.to_string(), restore));
        queue.confirm_summary.set_text(&summary);
        queue.confirm_button.set_label(confirm_label);
        queue.confirm_box.set_visible(true);
        queue.block_status.set_visible(false);
    }

    fn paint_blocked(
        queue: &Rc<Queue>,
        read: Result<Vec<fauna_protocol::moderation::AdminBlockEntry>, String>,
    ) {
        let entries = match read {
            Ok(entries) => entries,
            Err(e) => {
                // A refused read never paints "Nothing is blocked."
                queue.blocked_loading.set_visible(false);
                crate::report::show_error(Some(&e));
                return;
            }
        };
        queue.blocked_loading.set_visible(false);
        queue.blocked_empty.set_visible(entries.is_empty());
        while let Some(child) = queue.blocked_rows.first_child() {
            queue.blocked_rows.remove(&child);
        }
        for entry in &entries {
            let row = fauna_client_moderation::block::blocked_row_view(entry);
            let line = gtk::Box::new(gtk::Orientation::Vertical, 4);
            line.set_margin_start(12);
            line.set_margin_end(12);
            line.set_margin_top(8);

            let when = if row.blocked_at == 0 {
                String::new()
            } else {
                fauna_core::format::relative_time_text(
                    fauna_core::data::Timestamp::now_millis_or_zero() as i64,
                    row.blocked_at / 1_000,
                    crate::i18n::strings::lookup,
                )
            };
            let text = gtk::Label::new(Some(&format!(
                "{} · {} {} · {}",
                crate::report::resolve_nested(&row.reason),
                row.subject_kind,
                row.subject_id,
                when,
            )));
            text.set_halign(gtk::Align::Start);
            text.set_xalign(0.0);
            text.set_wrap(true);
            crate::testid::set_test_id(&text, ids::ADMIN_NEST_BLOCKED_ITEM);
            crate::testid::set_test_attr(&text, "subject", &row.subject_id);
            crate::testid::set_test_attr(&text, "kind", &row.subject_kind);
            line.append(&text);

            let unblock =
                gtk::Button::with_label(&crate::report::resolve_nested(&row.unblock.arm_label));
            unblock.set_halign(gtk::Align::Start);
            unblock.set_sensitive(row.unblock.can_submit);
            crate::testid::set_test_id(&unblock, ids::ADMIN_NEST_BLOCKED_UNBLOCK_BUTTON);
            let weak = Rc::downgrade(queue);
            let report_id = entry.report_id.clone();
            let summary = crate::report::block_confirm_text(&entry.subject, entry.reason, true);
            let confirm_label = crate::report::resolve_nested(&row.unblock.confirm_label);
            unblock.connect_clicked(move |_| {
                if let Some(queue) = weak.upgrade() {
                    arm(&queue, &report_id, summary.clone(), &confirm_label, true);
                }
            });
            line.append(&unblock);
            queue.blocked_rows.append(&line);
        }
    }

    fn paint(
        queue: &Rc<Queue>,
        read: Result<Vec<fauna_protocol::moderation::AbuseReportQueueEntry>, String>,
        status: Option<String>,
    ) {
        use fauna_protocol::moderation::AbuseReportOutcome;
        let entries = match read {
            Ok(entries) => entries,
            Err(e) => {
                // A refused read never paints "No open reports".
                queue.loading.set_visible(false);
                crate::report::show_error(Some(&e));
                return;
            }
        };
        queue.loading.set_visible(false);
        queue.empty.set_visible(entries.is_empty());
        while let Some(child) = queue.rows.first_child() {
            queue.rows.remove(&child);
        }
        for entry in &entries {
            let view = fauna_client_moderation::report::queue_row_view(entry);
            let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
            row.set_margin_start(12);
            row.set_margin_end(12);
            row.set_margin_top(8);

            let text = gtk::Label::new(Some(&crate::report::queue_row_text(entry)));
            text.set_halign(gtk::Align::Start);
            text.set_xalign(0.0);
            text.set_wrap(true);
            crate::testid::set_test_id(&text, ids::ADMIN_NEST_REPORT_ITEM);
            crate::testid::set_test_attr(&text, "subject", &view.subject_id);
            crate::testid::set_test_attr(&text, "kind", &view.subject_kind);
            row.append(&text);

            let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            if view.can_open_takedown {
                let open = gtk::Button::with_label(admin::nest_page::REPORTS_OPEN_TAKEDOWN);
                crate::testid::set_test_id(&open, ids::ADMIN_NEST_REPORT_OPEN_TAKEDOWN_BUTTON);
                let subject = entry.subject.clone();
                let weak = Rc::downgrade(queue);
                open.connect_clicked(move |_| {
                    let Some(queue) = weak.upgrade() else {
                        return;
                    };
                    if let Some(form) = fauna_client_moderation::report::takedown_prefill(&subject)
                    {
                        (queue.prefill)(&form);
                    }
                });
                buttons.append(&open);
            }
            for (id, label, outcome) in [
                (
                    ids::ADMIN_NEST_REPORT_ACTED_BUTTON,
                    admin::nest_page::REPORTS_ACTED,
                    AbuseReportOutcome::Acted,
                ),
                (
                    ids::ADMIN_NEST_REPORT_DISMISS_BUTTON,
                    admin::nest_page::REPORTS_DISMISS,
                    AbuseReportOutcome::Dismissed,
                ),
            ] {
                let button = gtk::Button::with_label(label);
                crate::testid::set_test_id(&button, id);
                crate::offline_gate::declare_wire_kind(
                    &button,
                    "fauna.moderation.abuse_report.resolve",
                );
                let weak = Rc::downgrade(queue);
                let report_id = entry.report_id.clone();
                button.connect_clicked(move |b| {
                    let Some(queue) = weak.upgrade() else {
                        return;
                    };
                    b.set_sensitive(false);
                    let nest = std::sync::Arc::clone(queue.client.nest_rpc());
                    let report_id = report_id.clone();
                    crate::async_helper::spawn_with_snapshot(
                        &queue.client.runtime_handle(),
                        move || crate::report::resolve_and_read(nest, report_id, outcome),
                        move |(verdict, read)| paint(&queue, read, Some(verdict)),
                    );
                });
                buttons.append(&button);
            }
            // The admin block: rendered only for an item subject (the shared
            // `can_block`), so it is indexed over the rows that carry it.
            if view.can_block {
                let form = fauna_client_moderation::block::block_form_view(&entry.subject, false);
                let block =
                    gtk::Button::with_label(&crate::report::resolve_nested(&form.arm_label));
                crate::testid::set_test_id(&block, ids::ADMIN_NEST_REPORT_BLOCK_BUTTON);
                let weak = Rc::downgrade(queue);
                let report_id = entry.report_id.clone();
                let summary =
                    crate::report::block_confirm_text(&entry.subject, entry.reason, false);
                let confirm_label = crate::report::resolve_nested(&form.confirm_label);
                block.connect_clicked(move |_| {
                    if let Some(queue) = weak.upgrade() {
                        arm(&queue, &report_id, summary.clone(), &confirm_label, false);
                    }
                });
                buttons.append(&block);
            }
            row.append(&buttons);
            queue.rows.append(&row);
        }
        match status {
            Some(line) => {
                queue.status.set_text(&line);
                queue.status.set_visible(true);
            }
            None => queue.status.set_visible(false),
        }
    }

    let section = build_section(
        ids::ADMIN_NEST_REPORTS_SECTION,
        admin::nest_page::REPORTS_LABEL,
    );
    let desc = gtk::Label::new(Some(admin::nest_page::REPORTS_DESC));
    desc.set_halign(gtk::Align::Start);
    desc.set_xalign(0.0);
    desc.set_wrap(true);
    desc.add_css_class("dim-label");
    desc.set_margin_start(12);
    desc.set_margin_end(12);
    section.append(&desc);

    let loading = gtk::Label::new(Some(admin::nest_page::REPORTS_LOADING));
    loading.set_halign(gtk::Align::Start);
    loading.set_margin_start(12);
    section.append(&loading);
    let empty = gtk::Label::new(Some(admin::nest_page::REPORTS_EMPTY));
    empty.set_halign(gtk::Align::Start);
    empty.set_margin_start(12);
    empty.set_visible(false);
    section.append(&empty);

    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    section.append(&rows);

    let status = gtk::Label::new(None);
    status.set_halign(gtk::Align::Start);
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.set_margin_start(12);
    status.set_visible(false);
    section.append(&status);

    // The blocked list (`admin-nest-blocked-section`), directly below the queue:
    // a blocked item's report has left the open queue, so Unblock acts from here.
    let blocked_section = build_section(
        ids::ADMIN_NEST_BLOCKED_SECTION,
        admin::nest_page::BLOCKED_LABEL,
    );
    let blocked_desc = gtk::Label::new(Some(admin::nest_page::BLOCKED_DESC));
    blocked_desc.set_halign(gtk::Align::Start);
    blocked_desc.set_xalign(0.0);
    blocked_desc.set_wrap(true);
    blocked_desc.add_css_class("dim-label");
    blocked_desc.set_margin_start(12);
    blocked_desc.set_margin_end(12);
    blocked_section.append(&blocked_desc);
    let blocked_loading = gtk::Label::new(Some(admin::nest_page::BLOCKED_LOADING));
    blocked_loading.set_halign(gtk::Align::Start);
    blocked_loading.set_margin_start(12);
    blocked_section.append(&blocked_loading);
    let blocked_empty = gtk::Label::new(Some(admin::nest_page::BLOCKED_EMPTY));
    blocked_empty.set_halign(gtk::Align::Start);
    blocked_empty.set_margin_start(12);
    blocked_empty.set_visible(false);
    blocked_section.append(&blocked_empty);
    let blocked_rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    blocked_section.append(&blocked_rows);

    // The one armed confirm Block and Unblock share: summary naming verb + item
    // + reason, the confirm (`OnlineOnly`), cancel.
    let confirm_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    confirm_box.set_margin_start(12);
    confirm_box.set_margin_end(12);
    confirm_box.set_margin_top(4);
    confirm_box.set_visible(false);
    let confirm_summary = gtk::Label::new(None);
    confirm_summary.set_halign(gtk::Align::Start);
    confirm_summary.set_xalign(0.0);
    confirm_summary.set_wrap(true);
    crate::testid::set_test_id(
        &confirm_summary,
        ids::ADMIN_NEST_REPORT_BLOCK_CONFIRM_SUMMARY,
    );
    confirm_box.append(&confirm_summary);
    let confirm_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let confirm_button = gtk::Button::builder()
        .label(admin::nest_page::BLOCK_CONFIRM_BUTTON_BLOCK)
        .css_classes(["destructive-action"])
        .build();
    crate::testid::set_test_id(&confirm_button, ids::ADMIN_NEST_REPORT_BLOCK_CONFIRM_BUTTON);
    crate::offline_gate::declare_wire_kind(&confirm_button, "fauna.moderation.admin_block");
    confirm_buttons.append(&confirm_button);
    let cancel_button = gtk::Button::with_label(admin::nest_page::BLOCK_CANCEL_BUTTON);
    crate::testid::set_test_id(&cancel_button, ids::ADMIN_NEST_REPORT_BLOCK_CANCEL_BUTTON);
    confirm_buttons.append(&cancel_button);
    confirm_box.append(&confirm_buttons);
    blocked_section.append(&confirm_box);

    let block_status = gtk::Label::new(None);
    block_status.set_halign(gtk::Align::Start);
    block_status.set_xalign(0.0);
    block_status.set_wrap(true);
    block_status.set_margin_start(12);
    block_status.set_visible(false);
    blocked_section.append(&block_status);
    section.append(&blocked_section);

    let queue = Rc::new(Queue {
        rows,
        loading,
        empty,
        status,
        client: Rc::clone(client),
        prefill,
        blocked_rows,
        blocked_loading,
        blocked_empty,
        confirm_box,
        confirm_summary,
        confirm_button: confirm_button.clone(),
        block_status,
        armed: RefCell::new(None),
    });
    {
        let weak = Rc::downgrade(&queue);
        cancel_button.connect_clicked(move |_| {
            if let Some(queue) = weak.upgrade() {
                queue.armed.borrow_mut().take();
                queue.confirm_box.set_visible(false);
            }
        });
    }
    {
        let weak = Rc::downgrade(&queue);
        confirm_button.connect_clicked(move |_| {
            let Some(queue) = weak.upgrade() else {
                return;
            };
            // Disarm before dispatch: a double click must not repeat the act.
            let Some((report_id, restore)) = queue.armed.borrow_mut().take() else {
                return;
            };
            queue.confirm_box.set_visible(false);
            let nest = std::sync::Arc::clone(queue.client.nest_rpc());
            crate::async_helper::spawn_with_snapshot(
                &queue.client.runtime_handle(),
                move || crate::report::block_and_read(nest, report_id, restore),
                move |(verdict, queue_read, blocked_read)| {
                    paint(&queue, queue_read, None);
                    paint_blocked(&queue, blocked_read);
                    queue.block_status.set_text(&verdict);
                    queue.block_status.set_visible(true);
                },
            );
        });
    }
    {
        let queue = Rc::clone(&queue);
        section.connect_map(move |_| reload(&queue));
    }
    section
}

/// One read of the nest's rules, as the admin's mounting takes it: the nest's
/// domain (the publisher the rules are written under) and the document in
/// force, `None` before the admin has written one — tui's `admin::RulesRead`.
type NestRulesRead = Result<
    (
        String,
        Option<fauna_core::content_policy::ContentPolicyDocument>,
    ),
    String,
>;

/// The rules read (`fauna.admin.content_policy.get`, Admin) beside the
/// self-description's domain (the connection's one `fauna.nest.info`).
async fn read_nest_rules(nest: std::sync::Arc<fauna_client::NestClient>) -> NestRulesRead {
    let domain = fauna_protocol::read_nest_info(nest.as_ref())
        .await
        .map_err(|e| format!("load nest rules: {e}"))?
        .domain;
    let reply = fauna_client_admin::AdminClient::new(nest)
        .content_policy()
        .await
        .map_err(|e| format!("load nest rules: {e}"))?;
    let document = reply
        .policy
        .map(|signed| fauna_core::content_policy::decode_document(&signed.document))
        .transpose()
        .map_err(|e| format!("load nest rules: {e:?}"))?;
    Ok((domain, document))
}

/// The admin's mounting of the shared `rule-editor` (`admin-nest-rules-section`
/// — `nest-rules.md` § The shared rule editor (a); `admin.md` § N. Nest →
/// *Nest rules*): loaded each time the page arrives (the section maps), its
/// labeler picker over the admin's subscriptions, written whole by its save
/// through `fauna.admin.content_policy.set` — the status names the version in
/// force, or the nest's named defect. tui's `admin::apply_rules{,_saved}`.
fn build_nest_rules_section(client: &Rc<FaunaClient>) -> gtk::Box {
    use crate::i18n::strings::rule_editor as t;
    let section = build_section(ids::ADMIN_NEST_RULES_SECTION, t::NEST_SECTION);
    let panel = crate::rule_editor::RuleEditorPanel::new("fauna.admin.content_policy.set");
    section.append(panel.widget());
    crate::rule_editor::bind_labeler_fetch(&panel, client);
    {
        let client = Rc::clone(client);
        panel.connect_save(move |panel| {
            // The button is enabled only while the crate's `can_save` holds;
            // the guard keeps an agent click on a disabled button inert too.
            let Some(document) = panel.saveable_document() else {
                return;
            };
            panel.set_status(Some(t::SAVING.to_string()));
            let nest = std::sync::Arc::clone(client.nest_rpc());
            let panel = panel.clone();
            crate::async_helper::spawn_with_snapshot(
                &client.runtime_handle(),
                move || async move {
                    fauna_client_admin::AdminClient::new(nest)
                        .set_content_policy(document)
                        .await
                        .map_err(|e| format!("save nest rules: {e}"))
                },
                move |saved| match saved {
                    Err(e) => panel.set_status(Some(e)),
                    Ok(reply) => {
                        if let Some(defect) = reply.defect {
                            panel.set_status(Some(defect));
                            return;
                        }
                        let Some(signed) = reply.policy else {
                            panel.set_status(Some(t::SAVED.to_string()));
                            return;
                        };
                        // The stored record re-seeds the editor.
                        if let (Ok(document), Some(publisher)) = (
                            fauna_core::content_policy::decode_document(&signed.document),
                            panel.publisher(),
                        ) {
                            panel.load(fauna_client_policy::RuleEditor::load(
                                Some(document),
                                publisher,
                            ));
                        }
                        panel.set_status(Some(t::saved_version(&signed.sequence.to_string())));
                    }
                },
            );
        });
    }
    {
        let client = Rc::clone(client);
        let panel = panel.clone();
        section.connect_map(move |_| {
            panel.unload();
            let nest = std::sync::Arc::clone(client.nest_rpc());
            let p = panel.clone();
            crate::async_helper::spawn_with_snapshot(
                &client.runtime_handle(),
                move || read_nest_rules(nest),
                move |read| match read {
                    Ok((domain, document)) => {
                        p.load(fauna_client_policy::RuleEditor::load(
                            document,
                            fauna_core::content_policy::Publisher::Nest(domain),
                        ));
                    }
                    // A failure lands on the editor's status line, never
                    // blanking the rest of the page.
                    Err(e) => p.set_status(Some(e)),
                },
            );
            let nest = std::sync::Arc::clone(client.nest_rpc());
            let p = panel.clone();
            crate::async_helper::spawn_with_snapshot(
                &client.runtime_handle(),
                move || crate::rule_editor::read_labelers(nest),
                move |labelers| p.set_labelers(labelers),
            );
        });
    }
    section
}

fn current_takedown_form(
    content_id: &gtk::Entry,
    conversation_radio: &gtk::CheckButton,
    reference: &gtk::Entry,
    restore: &gtk::CheckButton,
) -> fauna_client_moderation::TakedownForm {
    fauna_client_moderation::TakedownForm {
        content_id: content_id.text().to_string(),
        content_type: if conversation_radio.is_active() {
            fauna_client_moderation::TakedownContentType::Conversation
        } else {
            fauna_client_moderation::TakedownContentType::Post
        },
        legal_reference: reference.text().to_string(),
        restore: restore.is_active(),
    }
}

/// Re-fold the takedown console's arm control from the current widget values
/// (mirrors tui's `nest_elements` takedown block, `apps/fauna-tui/src/admin/nest.rs`
/// — the reference leg). Called from every field-change handler in
/// `build_nest_page`; the shared `takedown_form_view` is pure, so there is no
/// async intermediate to gate on (unlike the seed-rotation roster above).
fn refresh_takedown_arm(
    content_id: &gtk::Entry,
    conversation_radio: &gtk::CheckButton,
    reference: &gtk::Entry,
    restore: &gtk::CheckButton,
    button: &gtk::Button,
    reason: &gtk::Label,
) {
    let form = current_takedown_form(content_id, conversation_radio, reference, restore);
    let view = fauna_client_moderation::takedown_form_view(&form);
    button.set_label(&view.arm_label.resolve(crate::i18n::strings::lookup));
    button.set_sensitive(view.can_submit);
    match view.blocked_reason {
        Some(text) => {
            reason.set_text(&text.resolve(crate::i18n::strings::lookup));
            reason.set_visible(true);
        }
        None => {
            reason.set_text("");
            reason.set_visible(false);
        }
    }
}

/// `DataMessage::TakedownSubmitted` handler — the dispatch's own verdict
/// (`fauna_client_moderation::takedown_verdict`). Not `error-message`: success
/// is the common case and the two verbs earn different sentences.
pub fn set_takedown_status(handles: &AdminHandles, status: String) {
    handles.takedown_status.set_text(&status);
    handles.takedown_status.set_visible(true);
}

/// Reflectively set a service switch's active state + status badge from a
/// fetched flag, guarding the programmatic `set_active` so its `active-notify`
/// handler doesn't re-dispatch a `services.update`.
fn sync_service_toggle(
    toggle: &gtk::Switch,
    status: &gtk::Label,
    guard: &Rc<std::cell::Cell<bool>>,
    enabled: bool,
) {
    guard.set(true);
    toggle.set_active(enabled);
    guard.set(false);
    status.set_text(if enabled {
        admin::services_page::ENABLED
    } else {
        admin::services_page::DISABLED
    });
}

/// Sync the admin `admin-service-pairing-toggle` + its status badge from a
/// `fauna.admin.services.list` reply (admin.md § N Nest). Post the per-page-
/// services redesign (2026-06-04) this is the **only** service toggle linux
/// renders: the `bridge` toggle was dropped (vestigial) and the `algorithm` flag
/// left the wire with its sidecar (2026-10-01),
/// and the dns master switch is synced separately from the `DnsSnapshot`
/// (`render_admin_dns` → `admin-dns-manage-all-toggle`). The reply still carries
/// `services.bridge` — it is simply no longer surfaced.
pub fn update_services(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminServicesListReply,
) {
    sync_service_toggle(
        &handles.svc_pairing_toggle,
        &handles.svc_pairing_status,
        &handles.svc_pairing_guard,
        reply.services.pairing,
    );
    handles.nest_drafts.pairing_read.set(true);
    handles.nest_drafts.paint_pairing();
}

// ── admin Logs page (`admin-logs`) — the nest's fauna-log ring over WS-RPC ────
// observability.md § Surfaces: an admin sees the NEST's log ring, rendered with
// the SAME widget as the client's own Settings → Logs page. The shared render
// lives in `crate::logs_view`, so this page is a thin fetch + client-side-filter
// shell over it — the only difference from the Settings page is the source (a
// fetched `Vec` here vs. the local process ring there) and no Clear (there is no
// admin RPC to wipe the nest ring). Redaction binds the nest call sites.

/// Render state for the admin Logs page, `Rc`-shared into its filter/copy
/// closures and held in `AdminHandles` so `update_admin_logs` can refresh it.
/// Public name, opaque fields — app.rs only ever passes it back to the render.
pub struct AdminLogsCtx {
    filter: gtk::DropDown,
    copy_button: gtk::Button,
    error_label: gtk::Label,
    list_group: adw::PreferencesGroup,
    placeholder_row: adw::ActionRow,
    rows: RefCell<Vec<adw::ActionRow>>,
    /// The last-fetched nest ring (oldest-first). The filter narrows THIS in
    /// memory — the admin view has no local ring to re-query — exactly mirroring
    /// the Settings page's `snapshot_at_least` over the client's own ring.
    source: RefCell<Vec<LogEntry>>,
}

struct AdminLogsPage {
    page: adw::PreferencesPage,
    ctx: Rc<AdminLogsCtx>,
    audit: Rc<AdminAuditCtx>,
    error_label: gtk::Label,
}

/// The admin audit log section's widgets and the shared fold it paints
/// (`admin.md` § The admin audit log on `admin-logs`). Rows, the chain-check
/// line and the more cursor are all `fauna_client_admin::AuditLog::view`'s;
/// this page adds only the local time ahead of each row.
pub struct AdminAuditCtx {
    group: adw::PreferencesGroup,
    rows: RefCell<Vec<adw::ActionRow>>,
    status: gtk::Label,
    more: gtk::Button,
    log: RefCell<fauna_client_admin::AuditLog>,
}

/// Rebuild the section from the held fold: one `admin-audit-entry` per row
/// (newest first), the integrity line, and `admin-audit-more-button` painted
/// from the shared `audit_more_possibility` (blocked, saying so, once the
/// whole record is shown).
fn render_admin_audit(ctx: &AdminAuditCtx) {
    let view = ctx.log.borrow().view();
    let mut rows = ctx.rows.borrow_mut();
    for row in rows.drain(..) {
        ctx.group.remove(&row);
    }
    for r in &view.rows {
        let when = fauna_core::format::format_unix_local_ms(r.ts_ms);
        let text = r.text.resolve(crate::i18n::strings::lookup);
        let row = adw::ActionRow::builder()
            .title(&text)
            .subtitle(&when)
            .build();
        row.set_use_markup(false);
        row.add_prefix(&crate::settings::value_marker(
            ids::ADMIN_AUDIT_ENTRY,
            &format!("{when}  {text}"),
        ));
        ctx.group.add(&row);
        rows.push(row);
    }
    ctx.status
        .set_text(&view.integrity_text.resolve(crate::i18n::strings::lookup));
    crate::possible::paint(
        &ctx.more,
        None,
        fauna_client_admin::audit_more_possibility(&view),
    );
}

/// Re-render the list from the held source at the active filter (client-side).
fn render_admin_logs(ctx: &Rc<AdminLogsCtx>) {
    let entries = admin_logs_shown(ctx);
    logs_view::populate(&ctx.list_group, &ctx.placeholder_row, &ctx.rows, &entries);
    // Copy acts only on what the filter shows; the page's own empty line is
    // the reason when it shows nothing.
    logs_view::paint_ring_actions(
        &[&ctx.copy_button],
        entries.len(),
        logs_view::ADMIN_EMPTY_KEY,
    );
}

/// The fetched entries the active filter shows (oldest-first).
fn admin_logs_shown(ctx: &AdminLogsCtx) -> Vec<LogEntry> {
    let min = fauna_log::format::level_for_index(ctx.filter.selected());
    fauna_log::format::filter_entries(&ctx.source.borrow(), min)
}

fn build_admin_logs_page(client: &Rc<FaunaClient>) -> AdminLogsPage {
    let page = adw::PreferencesPage::builder()
        .title(admin::logs_page::TITLE)
        .icon_name("utilities-system-monitor-symbolic")
        .build();

    let top_group = adw::PreferencesGroup::builder()
        .title(admin::logs_page::TITLE)
        .description(admin::logs_page::DESCRIPTION)
        .build();
    // admin-logs-heading — the page-visible marker the e2e waits on (mirrors
    // admin-dashboard-heading); the stack child name "admin-logs" is the nav id.
    let heading = gtk::Label::new(Some(admin::logs_page::TITLE));
    heading.set_height_request(1);
    heading.set_overflow(gtk::Overflow::Hidden);
    crate::testid::set_test_id(&heading, ids::ADMIN_LOGS_HEADING);
    top_group.set_header_suffix(Some(&heading));

    // error-message (cross-app Rule 2) — hidden until a fetch fails.
    let error_label = build_error_label();
    top_group.add(&error_label);

    // Severity filter (client-side over the fetched source) — reuses the shared
    // Logs filter labels so admin + Settings offer the identical severity set.
    let filter = gtk::DropDown::from_strings(&logs_view::filter_labels());
    filter.set_valign(gtk::Align::Center);
    crate::testid::set_test_id(&filter, ids::LOG_LEVEL_FILTER);
    let filter_row = adw::ActionRow::builder()
        .title(crate::i18n::strings::logs::FILTER_LABEL)
        .activatable(false)
        .build();
    filter_row.add_suffix(&filter);
    top_group.add(&filter_row);

    // Copy the currently-visible lines (no Clear — there is no RPC to wipe the
    // nest ring).
    let copy_button = gtk::Button::builder()
        .label(crate::i18n::strings::logs::COPY_BUTTON)
        .valign(gtk::Align::Center)
        .build();
    crate::testid::set_test_id(&copy_button, ids::LOG_COPY_BUTTON);
    let copy_row = adw::ActionRow::builder().activatable(false).build();
    copy_row.add_suffix(&copy_button);
    top_group.add(&copy_row);

    page.add(&top_group);

    let list_group = adw::PreferencesGroup::new();
    let placeholder_row = adw::ActionRow::builder()
        .title(admin::logs_page::EMPTY)
        .build();
    list_group.add(&placeholder_row);
    page.add(&list_group);

    // The audit log section, below the log lines.
    let audit_group = adw::PreferencesGroup::builder()
        .title(admin::logs_page::AUDIT_TITLE)
        .build();
    crate::testid::set_test_id(&audit_group, ids::ADMIN_AUDIT_SECTION);
    let audit_status = gtk::Label::new(None);
    audit_status.set_wrap(true);
    audit_status.set_xalign(0.0);
    crate::testid::set_test_id(&audit_status, ids::ADMIN_AUDIT_INTEGRITY_STATUS);
    audit_group.add(&audit_status);
    let audit_more = gtk::Button::builder()
        .label(admin::logs_page::AUDIT_MORE)
        .halign(gtk::Align::Start)
        .build();
    crate::testid::set_test_id(&audit_more, ids::ADMIN_AUDIT_MORE_BUTTON);
    audit_group.add(&audit_more);
    page.add(&audit_group);
    let audit = Rc::new(AdminAuditCtx {
        group: audit_group,
        rows: RefCell::new(Vec::new()),
        status: audit_status,
        more: audit_more.clone(),
        log: RefCell::new(fauna_client_admin::AuditLog::default()),
    });
    render_admin_audit(&audit);
    {
        let audit = Rc::clone(&audit);
        let client = Rc::clone(client);
        audit_more.connect_clicked(move |_| {
            let view = audit.log.borrow().view();
            if !fauna_client_admin::audit_more_possibility(&view).is_possible() {
                return;
            }
            if let Some(id) = view.more_before_id {
                client.fetch_admin_audit(Some(id));
            }
        });
    }

    let ctx = Rc::new(AdminLogsCtx {
        filter: filter.clone(),
        copy_button: copy_button.clone(),
        error_label: error_label.clone(),
        list_group,
        placeholder_row,
        rows: RefCell::new(Vec::new()),
        source: RefCell::new(Vec::new()),
    });

    render_admin_logs(&ctx);

    {
        let ctx = Rc::clone(&ctx);
        filter.connect_selected_notify(move |_| render_admin_logs(&ctx));
    }
    {
        let ctx = Rc::clone(&ctx);
        copy_button.connect_clicked(move |btn| {
            logs_view::copy_shown(
                btn,
                &ctx.error_label,
                &admin_logs_shown(&ctx),
                logs_view::ADMIN_EMPTY_KEY,
                crate::clipboard::try_copy_text,
            );
        });
    }

    AdminLogsPage {
        page,
        ctx,
        audit,
        error_label,
    }
}

/// Fold one `audit_log_page` read into the section. A failed read lands on the
/// page's `error-message` and keeps the rows already shown.
pub fn update_admin_audit(
    handles: &AdminHandles,
    result: &Result<fauna_client_admin::AuditLogPage, String>,
) {
    match result {
        Ok(page) => {
            render_page_error(&handles.admin_logs_error, None);
            handles
                .admin_audit_ctx
                .log
                .borrow_mut()
                .absorb(page.clone());
            render_admin_audit(&handles.admin_audit_ctx);
        }
        Err(e) => render_page_error(&handles.admin_logs_error, Some(e)),
    }
}

/// Populate the admin Logs page from a `fauna.admin.logs` reply: store the
/// nest's ring as the page source + re-render at the active filter.
pub fn update_admin_logs(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminLogsReply,
) {
    render_page_error(&handles.admin_logs_error, None);
    *handles.admin_logs_ctx.source.borrow_mut() = reply
        .entries
        .iter()
        .map(fauna_client_admin::log_entry_from_wire)
        .collect();
    render_admin_logs(&handles.admin_logs_ctx);
}

/// Build the `admin-bridges-pending` sub-page: a heading + a boxed list of
/// approval cards. The cards are rebuilt on every `AdminPendingBridgesLoaded`
/// (interactive — unlike the display-only email-domains list — so the buttons
/// dispatch through the shared `BridgeApprovalMachine`). Mirrors the
/// email-domains section's structure.
/// One section subheading inside the bridges page ("Pending approval" /
/// "Approved bridges") separating the two rosters.
fn bridges_section_label(text: &str, id: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    crate::testid::set_test_id(&label, id);
    label.add_css_class("heading");
    label.set_halign(gtk::Align::Start);
    label.set_margin_start(12);
    label.set_margin_top(8);
    label.set_margin_bottom(4);
    label
}

/// A boxed-list [`gtk::ListBox`] with a `StatusPage` placeholder for one bridge
/// roster (pending or approved).
fn bridges_roster_list(placeholder: &adw::StatusPage) -> gtk::ListBox {
    let list_box = gtk::ListBox::new();
    list_box.set_selection_mode(gtk::SelectionMode::None);
    list_box.add_css_class("boxed-list");
    list_box.set_margin_start(8);
    list_box.set_margin_end(8);
    list_box.set_margin_bottom(8);
    list_box.set_placeholder(Some(placeholder));
    list_box
}

/// The bridges page's read gate (`admin.md` § Errors & edge cases, *Controls
/// wait for their read*, Bridges): until the pending-and-approved list read
/// resolves, each section's placeholder says it is loading — or that the read
/// failed — instead of its empty text, and each section heading publishes the
/// same reason as its `reason` automation attr (none once read; tui's
/// `admin/bridges.rs`, apple's `AdminBridgesPendingView.sectionHeader`). An
/// unread list is not an empty one.
#[derive(Clone)]
pub struct BridgesReadGate {
    /// Where the list read stands across reads (a failure after a success
    /// keeps the earlier answer) — what the reconnect re-read asks.
    read: Rc<std::cell::Cell<fauna_core::possibility::ReadState>>,
    pending_section: gtk::Label,
    approved_section: gtk::Label,
    pending_placeholder: adw::StatusPage,
    approved_placeholder: adw::StatusPage,
}

impl BridgesReadGate {
    fn paint(&self, read: fauna_core::possibility::ReadState) {
        self.read.set(
            self.read
                .get()
                .after(read == fauna_core::possibility::ReadState::Resolved),
        );
        let reason = crate::possible::reason_text(&Possibility::from_read(read));
        for section in [&self.pending_section, &self.approved_section] {
            crate::testid::set_test_attr_text(section, "reason", reason.as_deref().unwrap_or(""));
        }
        match reason.as_deref() {
            Some(text) => {
                for placeholder in [&self.pending_placeholder, &self.approved_placeholder] {
                    placeholder.set_title(text);
                    placeholder.set_description(None);
                }
            }
            None => {
                self.pending_placeholder
                    .set_title(admin::bridges_pending::EMPTY);
                self.pending_placeholder
                    .set_description(Some(admin::bridges_pending::EMPTY_DESC));
                self.approved_placeholder
                    .set_title(admin::bridges_pending::APPROVED_EMPTY);
                self.approved_placeholder.set_description(None);
            }
        }
    }
}

fn build_bridges_pending_page() -> (
    gtk::Box,
    gtk::ListBox,
    gtk::ListBox,
    gtk::Label,
    BridgesReadGate,
) {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let heading = gtk::Label::new(Some(admin::bridges_pending::TITLE));
    heading.add_css_class("title-2");
    heading.set_margin_top(16);
    heading.set_margin_bottom(4);
    heading.set_margin_start(12);
    heading.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&heading, ids::PAGE_HEADING);
    outer.append(&heading);

    let desc = gtk::Label::new(Some(admin::bridges_pending::DESCRIPTION));
    desc.add_css_class("dim-label");
    desc.set_halign(gtk::Align::Start);
    desc.set_margin_start(12);
    desc.set_margin_bottom(8);
    outer.append(&desc);

    // Both sections (pending cards + the approved-bridge roster) stack inside one
    // scroll (admin.md § Approved-bridges roster).
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let pending_section = bridges_section_label(
        admin::bridges_pending::PENDING_SECTION,
        ids::ADMIN_BRIDGES_PENDING_SECTION,
    );
    content.append(&pending_section);
    let pending_placeholder = adw::StatusPage::builder()
        .title(admin::bridges_pending::EMPTY)
        .description(admin::bridges_pending::EMPTY_DESC)
        .icon_name("network-server-symbolic")
        .build();
    let pending_list = bridges_roster_list(&pending_placeholder);
    content.append(&pending_list);

    let approved_section = bridges_section_label(
        admin::bridges_pending::APPROVED_SECTION,
        ids::ADMIN_BRIDGES_APPROVED_SECTION,
    );
    content.append(&approved_section);
    let approved_placeholder = adw::StatusPage::builder()
        .title(admin::bridges_pending::APPROVED_EMPTY)
        .icon_name("network-server-symbolic")
        .build();
    let approved_list = bridges_roster_list(&approved_placeholder);
    content.append(&approved_list);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&content)
        .build();
    outer.append(&scrolled);

    // Per-page `error-message` (rule #2). Shows `BridgeApprovalSnapshot.error`
    // (a failed list/approve/reject/rotate) via `update_pending_bridges`.
    let error_label = build_error_label();
    outer.append(&error_label);

    let read_gate = BridgesReadGate {
        read: Rc::new(std::cell::Cell::new(
            fauna_core::possibility::ReadState::Pending,
        )),
        pending_section,
        approved_section,
        pending_placeholder,
        approved_placeholder,
    };
    // Unread until the first `AdminPendingBridgesLoaded`.
    read_gate.paint(fauna_core::possibility::ReadState::Pending);

    (outer, pending_list, approved_list, error_label, read_gate)
}

/// One labelled field row inside an approval card. The testid sits on the value
/// label so the e2e bridge reads the value text directly (the same convention as
/// `admin-settings-email-domain-item`); the caption carries no testid.
fn pending_field_row(caption: &str, value: &str, value_testid: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_start(12);
    row.set_margin_end(12);
    row.set_margin_top(2);
    row.set_margin_bottom(2);

    let cap = gtk::Label::new(Some(caption));
    cap.add_css_class("dim-label");
    cap.set_halign(gtk::Align::Start);
    cap.set_width_chars(12);
    cap.set_xalign(0.0);
    row.append(&cap);

    let val = gtk::Label::new(Some(value));
    val.set_halign(gtk::Align::Start);
    val.set_hexpand(true);
    val.set_xalign(0.0);
    val.set_selectable(true);
    val.set_wrap(true);
    val.add_css_class("monospace");
    crate::testid::set_test_id(&val, value_testid);
    row.append(&val);

    row
}

/// Format an epoch-millis timestamp for the `first-seen-at` field: the shared
/// minute-precision local render ([`fauna_core::format::format_unix_local`]),
/// adapted once here from this wire field's milliseconds.
fn format_first_seen(epoch_millis: u64) -> String {
    fauna_core::format::format_unix_local((epoch_millis / 1000) as i64)
}

/// Build one `admin-bridges-pending-card` from a [`PendingBridgeView`]. The
/// approve/reject buttons dispatch through the client (→ shared
/// `BridgeApprovalMachine`), capturing the card's hex pubkey + role.
fn build_pending_bridge_card(
    view: &PendingBridgeView,
    client: &Rc<FaunaClient>,
    error_label: &gtk::Label,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    crate::testid::set_test_id(&row, ids::ADMIN_BRIDGES_PENDING_CARD);

    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.set_margin_top(8);
    card.set_margin_bottom(8);

    // Friendly per-role display name atop the card (admin.md § Bridge display
    // naming; bridges.md § Active bridges). The MDA serves IMAP + CalDAV, the MTA
    // serves SMTP only — so only the MDA names calendar. The technical role still
    // renders below (it drives the per-role allowlist applied on approve).
    let name = fauna_client_mail_settings::bridge_display_name(&view.requested_role)
        .resolve(crate::i18n::strings::lookup);
    let name_label = gtk::Label::new(Some(&name));
    name_label.set_halign(gtk::Align::Start);
    name_label.set_xalign(0.0);
    name_label.set_margin_start(12);
    name_label.set_margin_end(12);
    name_label.set_margin_bottom(4);
    name_label.add_css_class("heading");
    crate::testid::set_test_id(&name_label, ids::ADMIN_BRIDGES_PENDING_CARD_NAME);
    card.append(&name_label);

    card.append(&pending_field_row(
        admin::bridges_pending::ROLE,
        &view.requested_role,
        "admin-bridges-pending-requested-role",
    ));
    card.append(&pending_field_row(
        admin::bridges_pending::PUBKEY,
        &view.pubkey_hex,
        "admin-bridges-pending-pubkey-hex",
    ));
    // `source_ip` is a nest-side wire gap today (`ServiceUserInfo` carries none)
    // → render a placeholder dash; the ID stays so ui.yaml conforms.
    card.append(&pending_field_row(
        admin::bridges_pending::SOURCE_IP,
        view.source_ip
            .as_deref()
            .unwrap_or(admin::bridges_pending::SOURCE_IP_UNKNOWN),
        "admin-bridges-pending-source-ip",
    ));
    card.append(&pending_field_row(
        admin::bridges_pending::FIRST_SEEN,
        &format_first_seen(view.first_seen_at),
        "admin-bridges-pending-first-seen-at",
    ));

    // Action buttons.
    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btn_box.set_margin_start(12);
    btn_box.set_margin_end(12);
    btn_box.set_margin_top(8);
    btn_box.set_halign(gtk::Align::End);

    let reject_btn = gtk::Button::with_label(admin::bridges_pending::REJECT);
    reject_btn.add_css_class("destructive-action");
    crate::testid::set_test_id(&reject_btn, ids::ADMIN_BRIDGES_PENDING_REJECT_BUTTON);
    // The click only opens the confirm dialog, but the ceremony behind it ends
    // in exactly one kind (`open_bridge_confirm` → the machine's `Confirm` →
    // `reject_pending_bridge`), so the ENTRY declares (as the rotate button
    // does). tui's `admin::Action::OpenBridgeConfirm`.
    crate::offline_gate::declare_wire_kind(&reject_btn, "fauna.bridges.reject_pending_bridge");
    {
        let client_ref = Rc::clone(client);
        let pubkey_hex = view.pubkey_hex.clone();
        let err = error_label.clone();
        reject_btn.connect_clicked(move |btn| {
            open_bridge_confirm(
                btn,
                &client_ref,
                &err,
                BridgeConfirm::Reject {
                    pubkey_hex: pubkey_hex.clone(),
                },
            );
        });
    }

    let approve_btn = gtk::Button::with_label(admin::bridges_pending::APPROVE);
    approve_btn.add_css_class("suggested-action");
    crate::testid::set_test_id(&approve_btn, ids::ADMIN_BRIDGES_PENDING_APPROVE_BUTTON);
    // tui's `admin::Action::ApproveBridge`.
    crate::offline_gate::declare_wire_kind(&approve_btn, "fauna.bridges.approve_pending_bridge");
    {
        let client_ref = Rc::clone(client);
        let pubkey_hex = view.pubkey_hex.clone();
        let role = view.requested_role.clone();
        approve_btn.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            client_ref.approve_pending_bridge(pubkey_hex.clone(), role.clone());
        });
    }

    btn_box.append(&reject_btn);
    btn_box.append(&approve_btn);
    card.append(&btn_box);

    row.set_child(Some(&card));
    row
}

/// Build one `admin-bridges-approved-card` from an [`ApprovedBridgeView`]. The
/// rotate button opens the `admin-bridges-rotate-confirm` dialog, which on
/// confirm dispatches the rotation through the client (→ shared
/// `BridgeApprovalMachine` `Rotate` → `revoke_service_user`).
fn build_approved_bridge_card(
    view: &ApprovedBridgeView,
    client: &Rc<FaunaClient>,
    error_label: &gtk::Label,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    crate::testid::set_test_id(&row, ids::ADMIN_BRIDGES_APPROVED_CARD);

    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.set_margin_top(8);
    card.set_margin_bottom(8);

    // Same friendly per-role display name as the pending card (shared
    // `bridge_display_name`).
    let name = fauna_client_mail_settings::bridge_display_name(&view.role)
        .resolve(crate::i18n::strings::lookup);
    let name_label = gtk::Label::new(Some(&name));
    name_label.set_halign(gtk::Align::Start);
    name_label.set_xalign(0.0);
    name_label.set_margin_start(12);
    name_label.set_margin_end(12);
    name_label.set_margin_bottom(4);
    name_label.add_css_class("heading");
    crate::testid::set_test_id(&name_label, ids::ADMIN_BRIDGES_APPROVED_CARD_NAME);
    card.append(&name_label);

    card.append(&pending_field_row(
        admin::bridges_pending::ROLE,
        &view.role,
        "admin-bridges-approved-role",
    ));
    card.append(&pending_field_row(
        admin::bridges_pending::PUBKEY,
        &view.pubkey_hex,
        "admin-bridges-approved-pubkey-hex",
    ));
    // `approved_at` is optional (None on a non-conforming reply; pending rows carry none) → dash placeholder.
    card.append(&pending_field_row(
        admin::bridges_pending::APPROVED_AT,
        &view
            .approved_at
            .map(format_first_seen)
            .unwrap_or_else(|| admin::bridges_pending::SOURCE_IP_UNKNOWN.to_string()),
        "admin-bridges-approved-approved-at",
    ));

    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btn_box.set_margin_start(12);
    btn_box.set_margin_end(12);
    btn_box.set_margin_top(8);
    btn_box.set_halign(gtk::Align::End);

    let rotate_btn = gtk::Button::with_label(admin::bridges_pending::ROTATE);
    rotate_btn.add_css_class("destructive-action");
    crate::testid::set_test_id(&rotate_btn, ids::ADMIN_BRIDGES_APPROVED_ROTATE_BUTTON);
    // The click only opens the confirm dialog, but the ceremony behind it ends
    // in exactly one kind (`open_bridge_confirm` → `Confirm` → `revoke_service_user`), so
    // the ENTRY declares — same reasoning as the factory-reset button (the
    // dialog's own confirm response button is materialized post-present and
    // cannot be `declare_wire_kind`d directly). tui's `admin::Action::ConfirmRotate`.
    crate::offline_gate::declare_wire_kind(&rotate_btn, "fauna.bridges.revoke_service_user");
    {
        let client_ref = Rc::clone(client);
        let pubkey_hex = view.pubkey_hex.clone();
        let err = error_label.clone();
        rotate_btn.connect_clicked(move |btn| {
            open_bridge_confirm(
                btn,
                &client_ref,
                &err,
                BridgeConfirm::Rotate {
                    pubkey_hex: pubkey_hex.clone(),
                },
            );
        });
    }
    btn_box.append(&rotate_btn);
    card.append(&btn_box);

    row.set_child(Some(&card));
    row
}

/// The `admin-bridges-reject-confirm` / `admin-bridges-rotate-confirm` dialog.
/// One shape for both: the shared machine holds which act is open
/// (`BridgeApprovalMachine::arm`, sync, before the dialog presents), the confirm
/// button runs its `Confirm`, and a decline `disarm`s it — the page keeps no
/// confirm state of its own. The rotate dialog shows the rotation warning for
/// every role (no DKIM warning: the nest holds every DKIM key —
/// `mail-bridge-lifecycle.md` § Service-user re-keying); the reject dialog says
/// the bridge cannot connect again until an admin re-approves a fresh keypair
/// (§ Pending approval).
fn open_bridge_confirm(
    anchor: &gtk::Button,
    client: &Rc<FaunaClient>,
    error_label: &gtk::Label,
    confirm: BridgeConfirm,
) {
    let (warning_text, warning_id, title, confirm_label, cancel_label, ids3) = match confirm {
        BridgeConfirm::Reject { .. } => (
            admin::bridges_reject::WARNING,
            ids::ADMIN_BRIDGES_REJECT_WARNING_TEXT,
            admin::bridges_reject::TITLE,
            admin::bridges_reject::CONFIRM,
            admin::bridges_reject::CANCEL,
            (
                ids::ADMIN_BRIDGES_REJECT_CONFIRM,
                ids::ADMIN_BRIDGES_REJECT_CONFIRM_BUTTON,
                ids::ADMIN_BRIDGES_REJECT_CANCEL_BUTTON,
            ),
        ),
        BridgeConfirm::Rotate { .. } => (
            admin::bridges_rotate::WARNING,
            ids::ADMIN_BRIDGES_ROTATE_WARNING_TEXT,
            admin::bridges_rotate::TITLE,
            admin::bridges_rotate::CONFIRM,
            admin::bridges_rotate::CANCEL,
            (
                ids::ADMIN_BRIDGES_ROTATE_CONFIRM,
                ids::ADMIN_BRIDGES_ROTATE_CONFIRM_BUTTON,
                ids::ADMIN_BRIDGES_ROTATE_CANCEL_BUTTON,
            ),
        ),
    };
    let (dialog_id, confirm_id, cancel_id) = ids3;
    // The warning is a `Child` body (not a plain string) so it can carry its
    // own test id.
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let warning = gtk::Label::new(Some(warning_text));
    warning.set_wrap(true);
    warning.set_xalign(0.0);
    crate::testid::set_test_id(&warning, warning_id);
    body.append(&warning);

    client.arm_bridge_confirm(confirm);
    let confirm_client = Rc::clone(client);
    let decline_client = Rc::clone(client);
    let err = error_label.clone();
    crate::confirm_dialog::present_confirm(
        anchor,
        crate::confirm_dialog::ConfirmSpec::new(
            title,
            crate::confirm_dialog::ConfirmBody::Child(body.upcast_ref::<gtk::Widget>()),
            "confirm",
            confirm_label,
            cancel_label,
        )
        .with_dialog_id(dialog_id)
        .with_confirm_id(confirm_id)
        .with_cancel_id(cancel_id)
        .with_declined(move || decline_client.disarm_bridge_confirm()),
        // The press takes the armed act at once (`begin_confirm`); a press
        // while an act is on its way is refused with the machine's answer
        // (`common.in_flight`) on `error-message`, never its raw
        // invalid-state error, and nothing reaches the nest.
        move || {
            if let Err(answer) = confirm_client.confirm_bridge() {
                crate::possible::refused_at_press(&answer, &err);
            }
        },
    );
}

/// The confirm press's synchronous half (`admin.md` § Errors & edge cases,
/// *Controls wait for their read*, Bridges): claim the armed act through the
/// shared `begin_confirm`, so the confirm answers *still saving* from this
/// moment; refused — an act already on its way, or nothing armed — the
/// machine's own `confirm_possibility` answer comes back for the page's error
/// line, never the dispatch's raw invalid-state error.
pub(crate) fn begin_bridge_confirm(
    machine: &fauna_client_mail_settings::BridgeApprovalMachine,
) -> Result<(), Possibility> {
    if machine.begin_confirm() {
        Ok(())
    } else {
        Err(machine.confirm_possibility())
    }
}

/// Render the bridge rosters from a [`BridgeApprovalSnapshot`]: the pending
/// approval cards (`admin-bridges-pending-card`) above and the approved roster
/// (`admin-bridges-approved-card`, each with a rotate button) below. Rebuilt on
/// every load (approve/reject/rotate re-read the feed, so both lists reflect the
/// post-mutation state).
pub fn update_pending_bridges(
    handles: &AdminHandles,
    snapshot: &BridgeApprovalSnapshot,
    read: fauna_core::possibility::ReadState,
    client: &Rc<FaunaClient>,
) {
    render_page_error(&handles.pending_bridges_error, snapshot.error.as_deref());
    handles.bridges_read_gate.paint(read);
    clear_list_box(&handles.pending_bridges_list);
    for view in &snapshot.pending {
        let row = build_pending_bridge_card(view, client, &handles.pending_bridges_error);
        handles.pending_bridges_list.append(&row);
    }
    clear_list_box(&handles.approved_bridges_list);
    for view in &snapshot.approved {
        let row = build_approved_bridge_card(view, client, &handles.pending_bridges_error);
        handles.approved_bridges_list.append(&row);
    }
}

// ---------------------------------------------------------------------------
// Custody-hosting sub-page (`admin-custody-hosting`) — the nest-wide
// held-for-others registry (account-data-plane.md § Two-sided bounds). Reference: `apps/fauna-tui/src/admin/
// custody_hosting.rs`.
// ---------------------------------------------------------------------------

/// The budget in force. `0` is not "no bytes allowed" — it means the row
/// carries no cap and the pump substitutes the hard-coded default, so
/// *Default* is the honest rendering and a printed `0 B` would be a lie.
fn custody_hosting_budget_text(cap: u64) -> String {
    fauna_client_capabilities::view_model::custody_hosting_budget_text(
        cap,
        crate::i18n::strings::lookup,
    )
}

/// Widget handles + shared state for the `admin-custody-hosting` page,
/// bundled so row click closures can re-render the list from the cached
/// snapshot without a network round trip. `Clone` is cheap: GTK widgets are
/// themselves reference-counted, and the other two fields are `Rc`.
#[derive(Clone)]
struct CustodyHostingHandles {
    list: gtk::ListBox,
    header: gtk::Label,
    error: gtk::Label,
    status: gtk::Label,
    /// The armed remove-confirm's `(host_actor_id, grant_id)` pair — mirrors
    /// [`AdminHandles::custody_hosting_confirm`] (the SAME `Rc`, threaded
    /// through by [`update_custody_hosting`]).
    confirm_state: Rc<RefCell<Option<CustodyHostingRowKey>>>,
    /// The last landed read, cached so arm/disarm/remove can repaint without
    /// re-fetching — mirrors [`AdminHandles::custody_hosting_last`] (the SAME
    /// `Rc`).
    last_snapshot: Rc<RefCell<Option<AdminHostingSnapshot>>>,
}

/// Build one `admin-custody-hosting-row` card — every card repeats the same
/// ids (`indexed: true`, convention 1: a driver addresses row `n` by index or
/// scope, never by an index baked into the id). `armed` is whether THIS row's
/// `(host, grant)` pair is the one `h.confirm_state` currently names — the
/// confirm names ONE row, so a second arm must retarget it rather than stack.
fn build_custody_hosting_row(
    row: &fauna_client_capabilities::view_model::AdminHostingRowView,
    armed: bool,
    client: &Rc<FaunaClient>,
    h: &CustodyHostingHandles,
) -> gtk::ListBoxRow {
    let list_row = gtk::ListBoxRow::new();
    list_row.set_selectable(false);
    crate::testid::set_test_id(&list_row, ids::ADMIN_CUSTODY_HOSTING_ROW);

    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.set_margin_top(8);
    card.set_margin_bottom(8);

    let host_label = pending_field_row(
        admin::custody_hosting::HOST,
        &fauna_core::format::short_id(&row.host_actor_id),
        ids::ADMIN_CUSTODY_HOSTING_HOST,
    );
    card.append(&host_label);
    card.append(&pending_field_row(
        admin::custody_hosting::OWNER,
        &fauna_core::format::short_id(&row.owner_actor_id),
        ids::ADMIN_CUSTODY_HOSTING_OWNER,
    ));
    // Verbatim, never prettified: an admin reading this page is looking for
    // exactly the address the pump dials.
    card.append(&pending_field_row(
        admin::custody_hosting::URL,
        &row.owner_nest_url,
        ids::ADMIN_CUSTODY_HOSTING_URL,
    ));
    card.append(&pending_field_row(
        admin::custody_hosting::BUDGET,
        &custody_hosting_budget_text(row.retained_bytes_cap),
        ids::ADMIN_CUSTODY_HOSTING_BUDGET,
    ));
    card.append(&pending_field_row(
        admin::custody_hosting::HELD,
        &crate::i18n::byte_size(row.held_bytes),
        ids::ADMIN_CUSTODY_HOSTING_HELD,
    ));
    // Paused is a real, distinct state from Active — a stopped row still
    // holds its bytes, which is the whole reason remove exists beside stop.
    card.append(&pending_field_row(
        "",
        if row.stopped {
            admin::custody_hosting::STOPPED
        } else {
            admin::custody_hosting::ACTIVE
        },
        ids::ADMIN_CUSTODY_HOSTING_STOPPED,
    ));
    card.append(&pending_field_row(
        "",
        fauna_client_capabilities::view_model::receipt_text(row.receipt_state),
        ids::ADMIN_CUSTODY_HOSTING_RECEIPT,
    ));

    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btn_box.set_margin_start(12);
    btn_box.set_margin_end(12);
    btn_box.set_margin_top(8);
    btn_box.set_halign(gtk::Align::End);

    let remove_btn = gtk::Button::with_label(admin::custody_hosting::REMOVE);
    remove_btn.add_css_class("destructive-action");
    remove_btn.set_sensitive(!armed);
    crate::testid::set_test_id(&remove_btn, ids::ADMIN_CUSTODY_HOSTING_REMOVE_BUTTON);
    {
        let h = h.clone();
        let client = Rc::clone(client);
        let host = row.host_actor_id.clone();
        let grant = row.grant_id.clone();
        remove_btn.connect_clicked(move |_| {
            *h.confirm_state.borrow_mut() = Some((host.clone(), grant.clone()));
            rerender_custody_hosting(&h, &client);
        });
    }
    btn_box.append(&remove_btn);
    card.append(&btn_box);

    if armed {
        let confirm_title = gtk::Label::new(Some(admin::custody_hosting::REMOVE_CONFIRM_TITLE));
        confirm_title.set_halign(gtk::Align::Start);
        confirm_title.set_margin_start(12);
        confirm_title.add_css_class("heading");
        card.append(&confirm_title);

        let confirm_body = gtk::Label::new(Some(admin::custody_hosting::REMOVE_CONFIRM_BODY));
        confirm_body.set_halign(gtk::Align::Start);
        confirm_body.set_margin_start(12);
        confirm_body.set_margin_end(12);
        confirm_body.set_wrap(true);
        confirm_body.add_css_class("dim-label");
        card.append(&confirm_body);

        let confirm_btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        confirm_btn_box.set_margin_start(12);
        confirm_btn_box.set_margin_end(12);
        confirm_btn_box.set_margin_top(8);
        confirm_btn_box.set_halign(gtk::Align::End);

        let confirm_btn = gtk::Button::with_label(admin::custody_hosting::REMOVE_CONFIRM);
        confirm_btn.add_css_class("destructive-action");
        crate::testid::set_test_id(
            &confirm_btn,
            ids::ADMIN_CUSTODY_HOSTING_REMOVE_CONFIRM_BUTTON,
        );
        // The row rebuilds fresh on arm/disarm (`rerender_custody_hosting`), so
        // this confirm button is a fresh widget per armed render — declare
        // directly on it, not the arming `remove_btn` above (which is local).
        // tui's `admin::Action::ConfirmCustodyHostingRemove`.
        crate::offline_gate::declare_wire_kind(&confirm_btn, "fauna.admin.custody_hosting.remove");
        {
            let h = h.clone();
            let client = Rc::clone(client);
            confirm_btn.connect_clicked(move |_| {
                // Disarm-before-dispatch: a double click cannot chain a second
                // remove onto the first.
                if let Some((host, grant)) = h.confirm_state.borrow_mut().take() {
                    client.remove_custody_hosting(host, grant);
                }
                rerender_custody_hosting(&h, &client);
            });
        }
        confirm_btn_box.append(&confirm_btn);

        let cancel_btn = gtk::Button::with_label(admin::custody_hosting::REMOVE_CANCEL);
        crate::testid::set_test_id(&cancel_btn, ids::ADMIN_CUSTODY_HOSTING_REMOVE_CANCEL_BUTTON);
        {
            let h = h.clone();
            let client = Rc::clone(client);
            cancel_btn.connect_clicked(move |_| {
                *h.confirm_state.borrow_mut() = None;
                rerender_custody_hosting(&h, &client);
            });
        }
        confirm_btn_box.append(&cancel_btn);
        card.append(&confirm_btn_box);
    }

    list_row.set_child(Some(&card));
    list_row
}

/// Re-render the list from `h`'s cached snapshot — the arm/disarm/remove
/// click path, which must not cost a network round trip just to toggle a
/// confirm.
fn rerender_custody_hosting(h: &CustodyHostingHandles, client: &Rc<FaunaClient>) {
    let Some(snapshot) = h.last_snapshot.borrow().clone() else {
        return;
    };
    render_custody_hosting_list(h, &snapshot, client);
}

/// The list-painting half of [`update_custody_hosting`] — shared with the
/// arm/disarm re-render, which repaints from the cache rather than a fresh
/// network read.
fn render_custody_hosting_list(
    h: &CustodyHostingHandles,
    snapshot: &AdminHostingSnapshot,
    client: &Rc<FaunaClient>,
) {
    render_page_error(&h.error, snapshot.error.as_deref());
    match &snapshot.status {
        Some(s) if !s.is_empty() => {
            h.status.set_text(s);
            h.status.set_visible(true);
        }
        _ => {
            h.status.set_text("");
            h.status.set_visible(false);
        }
    }

    clear_list_box(&h.list);
    // A read that landed without an answer (it failed) is the same unknown as
    // pre-hydrate: the error rides `error-message`, the header stays hidden.
    let Some(rows) = snapshot.rows.as_ref() else {
        h.header.set_visible(false);
        return;
    };
    h.header.set_visible(true);
    if rows.is_empty() {
        h.header.set_text(admin::custody_hosting::EMPTY);
        crate::testid::set_test_id(&h.header, ids::ADMIN_CUSTODY_HOSTING_EMPTY);
    } else {
        h.header
            .set_text(&admin::custody_hosting::count(&rows.len().to_string()));
        crate::testid::set_test_id(&h.header, ids::ADMIN_CUSTODY_HOSTING_COUNT);
    }

    let armed_pair = h.confirm_state.borrow().clone();
    for row in rows {
        let armed = armed_pair
            .as_ref()
            .is_some_and(|(host, grant)| host == &row.host_actor_id && grant == &row.grant_id);
        let card = build_custody_hosting_row(row, armed, client, h);
        h.list.append(&card);
    }
}

/// Build the `admin-custody-hosting` sub-page: a heading + description + a
/// boxed list of hosting-row cards (mirrors `build_bridges_pending_page`'s
/// shape). Pre-hydrate the header stays hidden — "nobody asked this nest to
/// hold anything" and "the read has not answered yet" are different facts,
/// and this page must never render the reassuring one for the unknown one.
fn build_custody_hosting_page() -> (gtk::Box, gtk::ListBox, gtk::Label, gtk::Label, gtk::Label) {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let heading = gtk::Label::new(Some(admin::custody_hosting::TITLE));
    heading.add_css_class("title-2");
    heading.set_margin_top(16);
    heading.set_margin_bottom(4);
    heading.set_margin_start(12);
    heading.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&heading, ids::PAGE_HEADING);
    outer.append(&heading);

    let desc = gtk::Label::new(Some(admin::custody_hosting::DESCRIPTION));
    desc.add_css_class("dim-label");
    desc.set_halign(gtk::Align::Start);
    desc.set_margin_start(12);
    desc.set_margin_bottom(8);
    desc.set_wrap(true);
    outer.append(&desc);

    // Pre-hydrate: no count, no empty state. Hidden until the first read
    // lands — see the module doc above.
    let header = gtk::Label::new(None);
    header.set_halign(gtk::Align::Start);
    header.set_margin_start(12);
    header.set_margin_bottom(4);
    header.set_visible(false);
    outer.append(&header);

    let placeholder = adw::StatusPage::builder()
        .title(admin::custody_hosting::EMPTY)
        .icon_name("network-server-symbolic")
        .build();
    let list = bridges_roster_list(&placeholder);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&list)
        .build();
    outer.append(&scrolled);

    // The remove's own verdict, present only once one has been attempted.
    // Not `error-message`: `removed: false` on a row someone else already
    // dropped is an honest no-op, not a failure.
    let status = gtk::Label::new(None);
    status.set_visible(false);
    status.set_halign(gtk::Align::Start);
    status.set_margin_start(12);
    status.set_margin_bottom(4);
    outer.append(&status);

    let error_label = build_error_label();
    outer.append(&error_label);

    (outer, list, header, error_label, status)
}

/// Repaint the `admin-custody-hosting` page from a fresh
/// `AdminCustodyHostingLoaded` read — caches the snapshot so the confirm
/// arm/disarm/remove buttons can re-render without a network round trip, and
/// always disarms first: the rows may have re-ordered, so a confirm armed
/// against the old surface must not survive into the new one.
pub fn update_custody_hosting(
    handles: &AdminHandles,
    snapshot: AdminHostingSnapshot,
    client: &Rc<FaunaClient>,
) {
    *handles.custody_hosting_confirm.borrow_mut() = None;
    let h = CustodyHostingHandles {
        list: handles.custody_hosting_list.clone(),
        header: handles.custody_hosting_header.clone(),
        error: handles.custody_hosting_error.clone(),
        status: handles.custody_hosting_status.clone(),
        confirm_state: Rc::clone(&handles.custody_hosting_confirm),
        last_snapshot: Rc::clone(&handles.custody_hosting_last),
    };
    render_custody_hosting_list(&h, &snapshot, client);
    *handles.custody_hosting_last.borrow_mut() = Some(snapshot);
}

// ---------------------------------------------------------------------------
// Aliases sub-page (`admin-aliases`) — admin external forwarders (admin.md § 4)
// ---------------------------------------------------------------------------

/// Handles for the `admin-aliases` page, threaded into [`AdminHandles`].
struct AdminAliasesPage {
    page: gtk::Box,
    forwarders_list: gtk::ListBox,
    forwarder_add_domain: gtk::DropDown,
    forwarders_action_error: gtk::Label,
    forwarder_form: ForwarderForm,
}

/// The forwarder add form's gate (`admin.md` § 4, *A forwarder needs a hosted
/// domain*; `ui/README.md` § Offer only what is possible, rules 2–4): the
/// domain picker and the two text fields are painted from the shared
/// `forwarder_form_possibility`, the submit from `forwarder_create_possibility`
/// over the picked domain, each over the hosted local domains the last read
/// holds; with none hosted the reason names DNS and the step that opens it
/// (`admin-aliases-forwarder-add-domains-step`) is offered. Before the first
/// read resolves the whole form is blocked with *still loading* (or *failed to
/// load*) — an unread list is not an empty one — and the submit asks again
/// before it creates, so an empty `local_domain` never reaches the nest.
#[derive(Clone)]
pub struct ForwarderForm {
    domain: gtk::DropDown,
    pattern: gtk::Entry,
    target: gtk::Entry,
    submit: gtk::Button,
    domains_step: gtk::Button,
    /// The form's reason line, under it (the fields keep their own
    /// descriptive tooltips).
    reason: gtk::Label,
    /// The last read's hosted local domains; `None` until it resolves.
    local_domains: Rc<RefCell<Option<Vec<String>>>>,
    /// Where the forwarder and local-domain read stands (`admin.md` § Errors
    /// & edge cases, *Controls wait for their read*); a re-read that fails
    /// after one succeeded keeps the earlier answer (`ReadState::after`).
    read: Rc<std::cell::Cell<fauna_core::possibility::ReadState>>,
    /// A create sent and its reply not back yet (still saving).
    busy: Rc<std::cell::Cell<bool>>,
}

impl ForwarderForm {
    /// The submit's answer now: pending before a read, then the picked domain
    /// against the hosted ones, then the drafts (`admin.md` § Errors & edge
    /// cases, draft validity — a domain picked and a non-blank local part and
    /// destination, the shared `ForwarderMachine::create_draft_possibility`).
    fn create_answer(&self) -> Possibility {
        let domain = dropdown_selected_string(&self.domain).unwrap_or_default();
        self.add_answer()
            .and(match self.local_domains.borrow().as_deref() {
                Some(domains) => {
                    fauna_client_mail_settings::forwarders::forwarder_create_possibility(
                        domains, &domain,
                    )
                    .and(
                        fauna_client_mail_settings::ForwarderMachine::create_draft_possibility(
                            &domain,
                            &self.pattern.text(),
                            &self.target.text(),
                        ),
                    )
                }
                None => Possibility::from_read(fauna_core::possibility::ReadState::Pending),
            })
    }

    /// The whole form's read gate (`admin.md` § Errors & edge cases,
    /// *Controls wait for their read*): still loading before the forwarder and
    /// local-domain read, failed to load after it failed, still saving while a
    /// create is on its way — the shape of the shared
    /// `ForwarderMachine::add_possibility`, over this page's own copy of the
    /// read (linux reads through a fresh machine per call).
    fn add_answer(&self) -> Possibility {
        Possibility::for_write(self.read.get(), !self.busy.get())
    }

    /// Repaint the submit alone (a pick or a keystroke).
    fn repaint_submit(&self) {
        crate::possible::paint(&self.submit, Some(&self.reason), self.create_answer());
    }

    /// A create was sent: the form paints still saving until its reply.
    fn begin_create(&self) {
        self.busy.set(true);
        self.repaint();
    }

    /// Paint the form from a read's `local_domains` and where that read
    /// stands. A failed read keeps the domains an earlier read resolved.
    fn paint(&self, local_domains: &[String], read: fauna_core::possibility::ReadState) {
        use fauna_core::possibility::ReadState;
        self.busy.set(false);
        self.read
            .set(self.read.get().after(read == ReadState::Resolved));
        if read == ReadState::Resolved {
            *self.local_domains.borrow_mut() = Some(local_domains.to_vec());
        }
        self.repaint();
    }

    /// Paint every control of the form from the state held now: the read gate
    /// first, then (once read) whether a hosted domain exists.
    fn repaint(&self) {
        let gate = self.add_answer();
        let domains = self.local_domains.borrow().clone();
        let form = gate.clone().and(match domains.as_deref() {
            Some(domains) => {
                fauna_client_mail_settings::forwarders::forwarder_form_possibility(domains)
            }
            None => Possibility::from_read(fauna_core::possibility::ReadState::Pending),
        });
        // The DNS step unblocks only a resolved read with no hosted domain.
        self.domains_step
            .set_visible(gate.is_possible() && !form.is_possible());
        let line = Some(&self.reason);
        crate::possible::paint(&self.domain, line, form.clone());
        crate::possible::paint(&self.pattern, line, form.clone());
        crate::possible::paint(&self.target, line, form);
        crate::possible::paint(&self.submit, line, self.create_answer());
    }
}

/// The selected display string of a plain `gtk::DropDown` (its `StringObject`),
/// or `None` on an empty model. Used for the forwarder domain picker (the
/// hosted-domain options are populated async from `ForwardersSnapshot`).
fn dropdown_selected_string(dd: &gtk::DropDown) -> Option<String> {
    dd.selected_item()
        .and_then(|o| o.downcast::<gtk::StringObject>().ok())
        .map(|s| s.string().to_string())
}

/// Build the `admin-aliases` sub-page (admin.md § 4): the external-forwarders
/// section — an add form (hosted-domain picker + local-part + external target)
/// above the indexed forwarder list. The catch-all-designation section is a
/// deferred slice (needs a `set_catch_all_actor` nest RPC). The add form is
/// built once; the list + the domain picker's options are repopulated on every
/// `AdminForwardersLoaded` (`set_forwarders_snapshot`).
fn build_admin_aliases_page(client: &Rc<FaunaClient>, stack: &gtk::Stack) -> AdminAliasesPage {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let heading = gtk::Label::new(Some(admin::aliases_page::TITLE));
    heading.add_css_class("title-2");
    heading.set_margin_top(16);
    heading.set_margin_bottom(4);
    heading.set_margin_start(12);
    heading.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&heading, ids::ADMIN_ALIASES_HEADING);
    outer.append(&heading);

    // ── Forwarders section ──
    // `accessible_role(Group)` so the container Box reliably surfaces its id to
    // AT-SPI (a plain Box defaults to role Generic, which the bridge may omit —
    // same idiom as the DNS page's credential list).
    let forwarders_section = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    forwarders_section.set_margin_start(12);
    forwarders_section.set_margin_end(12);
    forwarders_section.set_margin_top(8);
    crate::testid::set_test_id(&forwarders_section, ids::ADMIN_ALIASES_FORWARDERS_SECTION);

    let section_title = gtk::Label::new(Some(admin::aliases_page::FORWARDERS_TITLE));
    section_title.add_css_class("title-4");
    section_title.set_halign(gtk::Align::Start);
    forwarders_section.append(&section_title);

    let section_desc = gtk::Label::new(Some(admin::aliases_page::FORWARDERS_DESC));
    section_desc.add_css_class("dim-label");
    section_desc.set_wrap(true);
    section_desc.set_halign(gtk::Align::Start);
    section_desc.set_margin_bottom(4);
    forwarders_section.append(&section_desc);

    // Add form: domain picker + local-part + target + submit. A single row.
    let add_form = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    add_form.set_margin_bottom(8);

    // Hosted-domain picker — options populated from the snapshot's
    // `local_domains` (a forwarder must live on a hosted domain). Empty until the
    // first `AdminForwardersLoaded`.
    let domain_select = gtk::DropDown::from_strings(&[]);
    domain_select.set_tooltip_text(Some(admin::aliases_page::FORWARDER_DOMAIN));
    crate::testid::set_test_id(
        &domain_select,
        ids::ADMIN_ALIASES_FORWARDER_ADD_DOMAIN_SELECT,
    );
    add_form.append(&domain_select);

    let pattern_entry = gtk::Entry::builder()
        .placeholder_text(admin::aliases_page::FORWARDER_LOCAL_PART_PLACEHOLDER)
        .build();
    pattern_entry.set_tooltip_text(Some(admin::aliases_page::FORWARDER_LOCAL_PART));
    crate::testid::set_test_id(
        &pattern_entry,
        ids::ADMIN_ALIASES_FORWARDER_ADD_PATTERN_INPUT,
    );
    add_form.append(&pattern_entry);

    let target_entry = gtk::Entry::builder()
        .placeholder_text(admin::aliases_page::FORWARDER_TARGET_PLACEHOLDER)
        .hexpand(true)
        .build();
    target_entry.set_tooltip_text(Some(admin::aliases_page::FORWARDER_TARGET));
    crate::testid::set_test_id(&target_entry, ids::ADMIN_ALIASES_FORWARDER_ADD_TARGET_INPUT);
    add_form.append(&target_entry);

    let submit_btn = gtk::Button::with_label(admin::aliases_page::CREATE_FORWARDER);
    submit_btn.add_css_class("suggested-action");
    crate::testid::set_test_id(&submit_btn, ids::ADMIN_ALIASES_FORWARDER_ADD_SUBMIT_BUTTON);
    // tui's `admin::Action::CreateForwarder`.
    crate::offline_gate::declare_wire_kind(&submit_btn, "fauna.bridges.create_forwarder");
    add_form.append(&submit_btn);

    // The one step that unblocks the form: the jump to the DNS page, where a
    // domain is added — offered only once the read resolved with none hosted
    // (tui's `Action::Open(AdminPage::Dns)`).
    let domains_step = gtk::Button::with_label(admin::aliases_page::OPEN_DOMAINS);
    domains_step.set_halign(gtk::Align::Start);
    domains_step.set_visible(false);
    crate::testid::set_test_id(&domains_step, ids::ADMIN_ALIASES_FORWARDER_ADD_DOMAINS_STEP);
    {
        let stack = stack.downgrade();
        domains_step.connect_clicked(move |_| {
            if let Some(stack) = stack.upgrade() {
                crate::views::nav_rail::set_visible_child_forced(&stack, "admin-dns");
            }
        });
    }

    let form_reason = gtk::Label::new(None);
    form_reason.add_css_class("dim-label");
    form_reason.set_wrap(true);
    form_reason.set_halign(gtk::Align::Start);
    form_reason.set_visible(false);

    let forwarder_form = ForwarderForm {
        domain: domain_select.clone(),
        pattern: pattern_entry.clone(),
        target: target_entry.clone(),
        submit: submit_btn.clone(),
        domains_step: domains_step.clone(),
        reason: form_reason.clone(),
        local_domains: Rc::new(RefCell::new(None)),
        read: Rc::new(std::cell::Cell::new(
            fauna_core::possibility::ReadState::Pending,
        )),
        busy: Rc::new(std::cell::Cell::new(false)),
    };
    // Painted before the first read: an unread form says it is loading.
    forwarder_form.repaint();
    {
        // The submit's answer follows the picked domain and both drafts.
        let form = forwarder_form.clone();
        domain_select.connect_selected_notify(move |_| form.repaint_submit());
        let form = forwarder_form.clone();
        pattern_entry.connect_changed(move |_| form.repaint_submit());
        let form = forwarder_form.clone();
        target_entry.connect_changed(move |_| form.repaint_submit());
    }

    // Per-page generic `error-message` (cross-app rule #2), built here so the
    // submit's draft refusal can target it; appended below the action error.
    let error_label = build_error_label();

    {
        let client = Rc::clone(client);
        let domain_dd = domain_select.clone();
        let pattern = pattern_entry.clone();
        let target = target_entry.clone();
        let form = forwarder_form.clone();
        let err = error_label.clone();
        submit_btn.connect_clicked(move |_| {
            // The painted answer, asked again: never a create on an empty or
            // unhosted `local_domain` or a blank draft — the refusal reads on
            // `error-message` and the drafts stay.
            if crate::possible::refused_at_press(&form.create_answer(), &err) {
                return;
            }
            err.set_visible(false);
            let local_domain = match dropdown_selected_string(&domain_dd) {
                Some(d) => d,
                None => return,
            };
            let pat = pattern.text().to_string().trim().to_string();
            let tgt = target.text().to_string().trim().to_string();
            if pat.is_empty() || tgt.is_empty() {
                return;
            }
            form.begin_create();
            client.create_forwarder(local_domain, pat, tgt);
            // Clear the inputs; the refetched snapshot re-renders the list with
            // the new forwarder (or surfaces an error to the action-error label).
            pattern.set_text("");
            target.set_text("");
        });
    }

    forwarders_section.append(&add_form);
    forwarders_section.append(&form_reason);
    forwarders_section.append(&domains_step);
    outer.append(&forwarders_section);

    // Dedicated action-error label (admin.md § Errors — forwarder action
    // failures route here, e.g. `conflicts_with_existing_alias`). Placed above
    // the vexpanding list so it gets a natural height and shows reliably (the
    // same allocation gotcha the DNS page documents).
    let action_error = gtk::Label::new(None);
    action_error.set_wrap(true);
    action_error.set_halign(gtk::Align::Start);
    action_error.set_margin_start(12);
    action_error.set_margin_end(12);
    action_error.add_css_class("error");
    action_error.set_visible(false);
    crate::testid::set_test_id(&action_error, ids::ADMIN_ALIASES_ACTION_ERROR);
    outer.append(&action_error);

    // Per-page generic `error-message` (cross-app rule #2): the add form's
    // draft refusal; the dedicated action-error carries forwarder failures.
    outer.append(&error_label);

    let forwarders_list = gtk::ListBox::new();
    forwarders_list.set_selection_mode(gtk::SelectionMode::None);
    forwarders_list.add_css_class("boxed-list");
    forwarders_list.set_margin_start(8);
    forwarders_list.set_margin_end(8);
    forwarders_list.set_margin_bottom(8);
    crate::testid::set_test_id(&forwarders_list, ids::ADMIN_ALIASES_FORWARDER_LIST);

    let placeholder = adw::StatusPage::builder()
        .title(admin::aliases_page::NO_FORWARDERS)
        .icon_name("mail-forward-symbolic")
        .build();
    forwarders_list.set_placeholder(Some(&placeholder));

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&forwarders_list)
        .build();
    outer.append(&scrolled);

    AdminAliasesPage {
        page: outer,
        forwarders_list,
        forwarder_add_domain: domain_select,
        forwarders_action_error: action_error,
        forwarder_form,
    }
}

/// One forwarder row (`admin-aliases-forwarder-list[i]`): the source address +
/// the external target + a delete button. The indexed `admin-aliases-forwarder-
/// row-*` ids ride the labels/button (a bare row Box wouldn't surface them).
fn build_forwarder_row(
    view: &fauna_client_mail_settings::forwarders::ForwarderView,
    client: &Rc<FaunaClient>,
) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&view.address);
    row.set_subtitle(&view.forward_target);

    let address_label = gtk::Label::new(Some(&view.address));
    address_label.add_css_class("monospace");
    address_label.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&address_label, ids::ADMIN_ALIASES_FORWARDER_ROW_ADDRESS);
    row.add_prefix(&address_label);

    let target_label = gtk::Label::new(Some(&view.forward_target));
    target_label.add_css_class("monospace");
    target_label.add_css_class("fauna-muted");
    target_label.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&target_label, ids::ADMIN_ALIASES_FORWARDER_ROW_TARGET);
    row.add_suffix(&target_label);

    let delete_btn = gtk::Button::with_label(admin::aliases_page::DELETE_FORWARDER);
    delete_btn.add_css_class("destructive-action");
    delete_btn.set_valign(gtk::Align::Center);
    crate::testid::set_test_id(&delete_btn, ids::ADMIN_ALIASES_FORWARDER_ROW_DELETE_BUTTON);
    // tui's `admin::Action::DeleteForwarder`.
    crate::offline_gate::declare_wire_kind(&delete_btn, "fauna.bridges.delete_forwarder");
    row.add_suffix(&delete_btn);

    {
        let client = Rc::clone(client);
        let alias_id_hex = view.alias_id_hex.clone();
        delete_btn.connect_clicked(move |_| {
            client.delete_forwarder(alias_id_hex.clone());
        });
    }

    row
}

/// Re-render the `admin-aliases` forwarder section from a [`ForwardersSnapshot`]
/// (`AdminForwardersLoaded`): rebuild the indexed forwarder list, repopulate the
/// add-form's hosted-domain picker, and route any action error to
/// `admin-aliases-action-error`.
pub fn set_forwarders_snapshot(
    handles: &AdminHandles,
    snapshot: &fauna_client_mail_settings::forwarders::ForwardersSnapshot,
    read: fauna_core::possibility::ReadState,
    client: &Rc<FaunaClient>,
) {
    // Rebuild the forwarder list.
    clear_list_box(&handles.forwarders_list);
    for view in &snapshot.forwarders {
        handles
            .forwarders_list
            .append(&build_forwarder_row(view, client));
    }

    // Repopulate the hosted-domain picker, preserving the prior selection if it
    // still exists (so a refetch mid-edit doesn't reset the admin's choice).
    let prev = dropdown_selected_string(&handles.forwarder_add_domain);
    let refs: Vec<&str> = snapshot.local_domains.iter().map(String::as_str).collect();
    let model = gtk::StringList::new(&refs);
    handles.forwarder_add_domain.set_model(Some(&model));
    if let Some(prev) = prev
        && let Some(i) = snapshot.local_domains.iter().position(|d| *d == prev)
    {
        handles.forwarder_add_domain.set_selected(i as u32);
    }
    handles.forwarder_form.paint(&snapshot.local_domains, read);

    render_page_error(&handles.forwarders_action_error, snapshot.error.as_deref());
}

// ---------------------------------------------------------------------------
// DNS sub-page (`admin-dns` — unified DNS-management page, manual-mode read+verify)
// ---------------------------------------------------------------------------

/// The `admin-dns` forms a successful save closes (`dns-management.md`
/// § Errors & edge cases, *Forms close only once saved*) — tui's
/// `admin::DnsForm`. The client reports one through
/// `DataMessage::AdminDnsFormSaved` only once its dispatch succeeded, and
/// [`close_dns_form`] is the only place a form closes after a submit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsForm {
    AddDomain,
    AddCredential,
    RenameSheet,
}

/// The `admin-dns` page's refusal (`docs/goal/ui/README.md` § Offer only what
/// is possible): an action whose answer is not possible puts that answer's
/// reason on the page's `error-message` and does nothing — tui's
/// `admin::refuse_dns`. The reason is held so a render that follows keeps it
/// on screen; an action that passes its answer clears it.
#[derive(Clone)]
pub struct DnsRefusal {
    label: gtk::Label,
    reason: Rc<RefCell<Option<String>>>,
}

impl DnsRefusal {
    /// `true` (and the reason painted) when `answer` refuses the action.
    fn refuse(&self, answer: &Possibility) -> bool {
        if answer.is_possible() {
            return false;
        }
        let text = answer
            .reason()
            .map(|r| r.resolve(crate::i18n::strings::lookup));
        render_page_error(&self.label, text.as_deref());
        *self.reason.borrow_mut() = text;
        true
    }

    /// The action passed its answer: drop a held refusal.
    fn clear(&self) {
        self.reason.borrow_mut().take();
    }
}

/// The `admin-dns` page-level widgets painted from the shared answers on every
/// render ([`render_admin_dns`]): the add-domain and add-credential submits,
/// the master switch, the empty-state placeholder, and the [`DnsRefusal`].
/// Built once by [`build_dns_page`]; every field is a cheap ref-clone.
#[derive(Clone)]
pub struct DnsPageUi {
    refusal: DnsRefusal,
    add_domain_submit: gtk::Button,
    add_domain_input: gtk::Entry,
    /// Close the add-domain form and drop what was typed.
    add_domain_close: Rc<dyn Fn()>,
    credential_submit: gtk::Button,
    /// The add-credential submit's answer over the form's live draft.
    credential_answer: Rc<dyn Fn() -> Possibility>,
    /// Close the add-credential form and drop the typed secrets.
    credential_close: Rc<dyn Fn()>,
    /// `admin-dns-manage-all-toggle`, repainted with the page.
    manage_all: gtk::ToggleButton,
    /// The records list's empty-state placeholder: "loading" until the domains
    /// read resolved, "no domains yet" only after.
    placeholder: adw::StatusPage,
}

/// One domain row's answers (`dns-management.md` § Errors & edge cases),
/// folded by [`render_admin_dns`] from the page's two reads and handed to
/// [`build_domain_section`], which paints each control from its answer and
/// has its action ask the same one.
struct DnsRowAnswers {
    /// `admin-dns-domain-mode`, switching to managed (back is always possible).
    mode_to_managed: Possibility,
    remove: Possibility,
    rename: Possibility,
    promote: Possibility,
    cert_issue: Possibility,
}

/// The `admin-dns-rename-submit-button` answer over the sheet's live draft.
fn rename_draft_answer(rename_ui: &RenameUi, ld: Option<&LocalDomainsSnapshot>) -> Possibility {
    let idx = rename_ui.select.selected() as usize;
    let target = rename_ui
        .targets
        .borrow()
        .get(idx)
        .map(|(name, _)| name.clone())
        .unwrap_or_default();
    fauna_client_mail_settings::domain_forms::rename_draft_possibility(
        ld,
        &target,
        &rename_ui.grace_input.text(),
    )
}

/// Close a form whose save succeeded and drop what was typed into it — the
/// only place an `admin-dns` form closes after a submit (tui's
/// `admin::close_dns_form`).
pub fn close_dns_form(handles: &AdminHandles, form: DnsForm) {
    match form {
        DnsForm::AddDomain => (handles.dns_page_ui.add_domain_close)(),
        DnsForm::AddCredential => (handles.dns_page_ui.credential_close)(),
        DnsForm::RenameSheet => {
            handles.dns_rename.grace_input.set_text("");
            handles.dns_rename.sheet.set_visible(false);
        }
    }
}

/// Handles for the primary-domain-rename UX on `admin-dns`
/// (mail-primary-domain-rename.md § UX surface). Built once by [`build_rename_ui`];
/// the per-row rename/promote buttons (rebuilt each render in
/// [`build_domain_section`]) reveal the `sheet`, and [`render_admin_dns`]
/// repopulates the target `select` (+ its parallel `targets` name→id map) and
/// rebuilds the deployment-wide `banner` from the snapshot's `active_rename`.
/// Every field is a cheap ref-clone (GTK object / `Rc`), so it's passed by value
/// into `build_domain_section`.
/// Parallel `(display name, 16-byte domain_id)` picker targets, shared by
/// [`RenameUi::targets`] and its build site.
type RenameTargets = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

#[derive(Clone)]
pub struct RenameUi {
    /// Deployment-wide in-flight banner container (page-level; cleared +
    /// repopulated each render — empty ⟺ no active rename, so
    /// `count(admin-dns-rename-banner) == 0`).
    pub banner: gtk::Box,
    /// The start-a-rename wizard sheet (built once; visibility-toggled by the
    /// per-row rename/promote buttons + its own Cancel — the add-domain-form
    /// idiom, so it survives the list's per-render rebuilds).
    pub sheet: gtk::Box,
    /// The sheet's new-primary target picker; its string model + `targets` are
    /// repopulated from the active non-primary domains each render.
    pub select: gtk::DropDown,
    /// The sheet's optional grace-days override entry (blank → nest default 7).
    pub grace_input: gtk::Entry,
    /// The sheet's submit, painted from [`rename_draft_answer`].
    pub submit: gtk::Button,
    /// Parallel `(display name, 16-byte domain_id)` for the picker options, so
    /// submit/promote map the selected name → its id for `StartPrimaryRename`.
    /// Repopulated alongside the picker each render.
    pub targets: RenameTargets,
    /// The rename whose Abort was revealed to its confirm step (tui's
    /// `dns_rename_aborting`). The banner is rebuilt each render, so the armed
    /// state lives here and the rebuilt banner re-reveals the confirm for the
    /// same rename id; a different (or no) rename shows the plain Abort.
    pub abort_armed: Rc<RefCell<Option<Vec<u8>>>>,
    /// The same carried reveal state for Complete now's confirm step.
    pub complete_armed: Rc<RefCell<Option<Vec<u8>>>>,
}

/// Build the `admin-dns` sub-page: a heading + the add-domain form + a boxed
/// list of per-domain DNS sections (and the soft-deleted group). The list is
/// rebuilt on every snapshot update (`render_admin_dns`), which merges the
/// `LocalDomainsSnapshot` (domain set + `is_primary` + soft-deleted) with the
/// `DnsSnapshot` record matrix by domain name. Mirrors the bridges-pending
/// sub-page's structure; the add-form is built once (not rebuilt per render).
///
/// This is the unified domain-management surface (decided 2026-05-25): domain
/// add/remove/restore live here, not in a separate settings section. The
/// managed-mode controls are all client-held (`client-holds-provider-keys-not-nest`):
/// the `admin-dns-manage-all-toggle` deployment master switch + the held
/// DNS-provider credential block (`admin-dns-credentials-list` + the write-only
/// add-credential form) drive the shared `DnsManagementMachine`, which seals the
/// credential into `fauna.state.dns` and publishes via `fauna-provisioning` —
/// the nest never sees the key. Returns the page root, the records `ListBox`, the
/// page `error-message` label, the held-credential `Box`, the manage-all
/// `ToggleButton`, and the guard that suppresses spurious dispatches when
/// `render_admin_dns` syncs the toggle's reflective state.
#[allow(clippy::type_complexity)]
/// The open `admin-dns` page's background re-check (`dns-management.md`
/// § Manual + live verification — the slow cadence): every
/// `fauna_client_dns::record_recheck_secs()` the shared
/// `DnsManagementMachine::background_recheck` runs, but only while `page` is on
/// screen (`is_mapped` — a `gtk::Stack` maps only its visible child). The first
/// fire is a full period out: opening the page already verifies once. The cadence
/// and the tick are the shared crate's; this owns only the timer's gate — tui's
/// `admin::dns_recheck_op`. The timer ends with the page.
fn arm_dns_background_recheck(page: &gtk::Box, client: &Rc<FaunaClient>) {
    let page = page.downgrade();
    let client = Rc::clone(client);
    gtk::glib::timeout_add_local(
        std::time::Duration::from_secs(fauna_client_dns::record_recheck_secs()),
        move || {
            let Some(page) = page.upgrade() else {
                return gtk::glib::ControlFlow::Break;
            };
            if page.is_mapped() {
                client.dns_background_recheck();
            }
            gtk::glib::ControlFlow::Continue
        },
    );
}

#[allow(clippy::type_complexity)]
fn build_dns_page(
    client: &Rc<FaunaClient>,
    last_local_domains: &Rc<RefCell<Option<LocalDomainsSnapshot>>>,
    last_dns: &Rc<RefCell<Option<DnsSnapshot>>>,
) -> (
    gtk::Box,
    gtk::ListBox,
    gtk::Label,
    gtk::Box,
    gtk::ToggleButton,
    Rc<std::cell::Cell<bool>>,
    RenameUi,
    gtk::Label,
    gtk::Box,
    Rc<std::cell::Cell<bool>>,
    DnsPageUi,
) {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    arm_dns_background_recheck(&outer, client);
    // Built first so every action below can refuse onto it; placed in the
    // page further down (see the `error_label` comment there).
    let error_label = build_error_label();
    let refusal = DnsRefusal {
        label: error_label.clone(),
        reason: Rc::new(RefCell::new(None)),
    };

    let heading = gtk::Label::new(Some(admin::dns::TITLE));
    heading.add_css_class("title-2");
    heading.set_margin_top(16);
    heading.set_margin_bottom(4);
    heading.set_margin_start(12);
    heading.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&heading, ids::PAGE_HEADING);
    outer.append(&heading);

    let desc = gtk::Label::new(Some(admin::dns::DESCRIPTION));
    desc.add_css_class("dim-label");
    desc.set_wrap(true);
    desc.set_halign(gtk::Align::Start);
    desc.set_margin_start(12);
    desc.set_margin_end(12);
    desc.set_margin_bottom(8);
    outer.append(&desc);

    // Primary-domain-rename UX (mail-primary-domain-rename.md § UX surface): the
    // deployment-wide in-flight banner + the start-a-rename wizard sheet. Both are
    // page-level singletons built once here (near the top, mirroring web); the
    // banner starts empty + the sheet starts hidden — `render_admin_dns` fills
    // them from the snapshot's `active_rename`.
    let rename_ui = build_rename_ui(client, &refusal, last_local_domains);
    outer.append(&rename_ui.banner);
    outer.append(&rename_ui.sheet);

    let add_domain = build_add_domain_form(client, &refusal, last_local_domains);
    let (add_domain_form, dns_add_domain_warning, dns_add_domain_form, dns_adding_first_domain) = (
        add_domain.container.clone(),
        add_domain.warning.clone(),
        add_domain.form.clone(),
        Rc::clone(&add_domain.warning_shown_for),
    );
    outer.append(&add_domain_form);

    // Deployment "Fauna controls all domains" master switch: opts every active
    // domain into Fauna-managed DNS at once (dns-management.md § The two modes;
    // the stored state stays per-domain). A labelled `ToggleButton` (not a bare
    // Switch) to match web's labelled `admin-dns-manage-all-toggle` button — the
    // uniform cross-app shape. Its active state is *reflective* (active ⟺ ≥1
    // domain and all are effectively managed) and re-synced by `render_admin_dns`;
    // the shared `manage_all_guard` Cell makes that programmatic `set_active` skip
    // the toggled handler so it doesn't re-dispatch `dns_set_all_managed`.
    let manage_all = gtk::ToggleButton::with_label(admin::dns::MANAGE_ALL);
    manage_all.set_halign(gtk::Align::Start);
    manage_all.set_margin_start(12);
    manage_all.set_margin_end(12);
    manage_all.set_margin_bottom(8);
    crate::testid::set_test_id(&manage_all, ids::ADMIN_DNS_MANAGE_ALL_TOGGLE);
    crate::testid::set_test_attr(&manage_all, "state", "off");
    let manage_all_guard = Rc::new(std::cell::Cell::new(false));
    {
        let client = Rc::clone(client);
        let guard = Rc::clone(&manage_all_guard);
        let refusal = refusal.clone();
        let last_local_domains = Rc::clone(last_local_domains);
        let last_dns = Rc::clone(last_dns);
        manage_all.connect_toggled(move |btn| {
            if guard.get() {
                return; // reflective state sync from render_admin_dns, not a user click
            }
            // The same answer the switch is painted from; a refusal snaps the
            // switch back (guarded, so the snap dispatches nothing).
            let managed = btn.is_active();
            let answer =
                manage_all_answer(&last_dns.borrow(), &last_local_domains.borrow(), managed);
            if refusal.refuse(&answer) {
                guard.set(true);
                btn.set_active(!managed);
                guard.set(false);
                return;
            }
            refusal.clear();
            client.dns_set_all_managed(managed);
        });
    }
    outer.append(&manage_all);

    // --- Managed-mode DNS-provider credentials section + page refresh.
    // The "Fauna controls DNS" credential store is client-held (`fauna.state.dns`,
    // never on the nest — `client-holds-provider-keys-not-nest`); the held list is
    // rebuilt from `DnsSnapshot.credentials` in `render_admin_dns`. The refresh
    // button re-runs the full fetch (records + verify + credential reload). ---
    let creds_section = gtk::Box::new(gtk::Orientation::Vertical, 4);
    creds_section.set_margin_start(12);
    creds_section.set_margin_end(12);
    creds_section.set_margin_bottom(8);

    let creds_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let creds_title = gtk::Label::new(Some(admin::dns::CREDENTIALS_TITLE));
    creds_title.add_css_class("title-4");
    creds_title.set_halign(gtk::Align::Start);
    creds_title.set_hexpand(true);
    creds_title.set_xalign(0.0);
    creds_header.append(&creds_title);

    let refresh_btn = gtk::Button::with_label(admin::dns::REFRESH);
    refresh_btn.set_halign(gtk::Align::End);
    crate::testid::set_test_id(&refresh_btn, ids::ADMIN_DNS_REFRESH_BUTTON);
    {
        let client = Rc::clone(client);
        // Re-reads the domain rows too, so a change made outside this page (a
        // succession clearing a catch-all) shows without a reload.
        refresh_btn.connect_clicked(move |_| {
            client.fetch_local_domains();
            client.fetch_dns_records();
        });
    }
    creds_header.append(&refresh_btn);
    creds_section.append(&creds_header);

    // Held-credential list (indexed `admin-dns-credential-item` rows). Always
    // present (container carries the test id); empty until a credential is held.
    // `accessible_role(Group)` so the container Box is reliably discoverable by
    // ID in the AT-SPI tree (a plain Box defaults to role Generic, which the
    // Linux AT-SPI bridge may omit — same pattern as onboarding's
    // `dns-provider-row`).
    let credentials_list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    crate::testid::set_test_id(&credentials_list, ids::ADMIN_DNS_CREDENTIALS_LIST);
    creds_section.append(&credentials_list);

    // Write-only add-credential form (reveal → provider buttons → field entries
    // → verify+store). Built once so it keeps state across list refreshes.
    let credential = build_add_credential_form(client, &refusal);
    creds_section.append(&credential.container);

    outer.append(&creds_section);

    // Per-page `error-message` (rule #2). Shows `LocalDomainsSnapshot.error`
    // (add/remove/restore feedback, e.g. `cannot_remove_primary_domain`) or
    // `DnsSnapshot.error` (list_records / verify_records / PutCredentials verify)
    // via `render_admin_dns`. **Placed ABOVE the vexpand records list:** as the
    // last child after a `vexpand(true)` ScrolledWindow the label is allocated
    // zero height (the scrolled window eats all vertical space), so although it
    // is mapped with text set, AT-SPI never marks it SHOWING and the e2e
    // `is_visible("error-message")` reads false. Above the expanding region it
    // gets its natural height and shows reliably.
    outer.append(&error_label);

    let list_box = gtk::ListBox::new();
    list_box.set_selection_mode(gtk::SelectionMode::None);
    list_box.add_css_class("boxed-list");
    list_box.set_margin_start(8);
    list_box.set_margin_end(8);
    list_box.set_margin_bottom(8);

    // "Loading" until the domains read resolves — never "No domains yet"
    // before it (`dns-management.md` § Errors & edge cases, *Loading is not
    // empty*); `render_admin_dns` switches it once the read is in.
    let placeholder = adw::StatusPage::builder()
        .title(common::LOADING)
        .icon_name("network-server-symbolic")
        .build();
    list_box.set_placeholder(Some(&placeholder));

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&list_box)
        .build();
    outer.append(&scrolled);

    (
        outer,
        list_box,
        error_label,
        credentials_list,
        manage_all.clone(),
        manage_all_guard,
        rename_ui,
        dns_add_domain_warning,
        dns_add_domain_form,
        dns_adding_first_domain,
        DnsPageUi {
            refusal,
            add_domain_submit: add_domain.submit,
            add_domain_input: add_domain.input,
            add_domain_close: add_domain.close,
            credential_submit: credential.submit,
            credential_answer: credential.answer,
            credential_close: credential.close,
            manage_all,
            placeholder,
        },
    )
}

/// `admin-dns-manage-all-toggle`, switching to `managed`, over the page's two
/// reads (tui's `dns::manage_all_answer`).
fn manage_all_answer(
    dns: &Option<DnsSnapshot>,
    ld: &Option<LocalDomainsSnapshot>,
    managed: bool,
) -> Possibility {
    let active: Option<Vec<String>> = ld
        .as_ref()
        .map(|s| s.active.iter().map(|d| d.domain.clone()).collect());
    fauna_client_dns::affordances::manage_all_possibility(dns.as_ref(), active.as_deref(), managed)
}

/// Build the page-level primary-domain-rename widgets (built once; see
/// [`RenameUi`]). The `banner` container starts empty (`render_admin_dns` fills
/// it from `active_rename`); the `sheet` starts hidden (the per-row rename/promote
/// buttons reveal it — the add-domain-form idiom, so it keeps state across the
/// list's per-render rebuilds). Submit maps the picker's selection → its parallel
/// `domain_id` in `targets` + the optional grace override, dispatches
/// `StartPrimaryRename`, and hides the sheet; Cancel just hides it. The nest
/// validates every precondition (single-active-rename / new-primary-is-additional
/// / cert-mode / TLS-posture / SAN-cap) — a refusal surfaces via the page
/// error-message (the "guard is the nest's" pattern).
fn build_rename_ui(
    client: &Rc<FaunaClient>,
    refusal: &DnsRefusal,
    last_local_domains: &Rc<RefCell<Option<LocalDomainsSnapshot>>>,
) -> RenameUi {
    // Deployment-wide in-flight banner container: page-level, cleared +
    // repopulated each render (empty ⟺ no active rename). `accessible_role(Group)`
    // so the container is reliably discoverable in the AT-SPI tree even while
    // empty (same reason as `admin-dns-credentials-list`).
    let banner = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    banner.set_margin_start(12);
    banner.set_margin_end(12);

    // The start-a-rename wizard sheet — built once, hidden until a row's
    // rename/promote button reveals it.
    let sheet = gtk::Box::new(gtk::Orientation::Vertical, 4);
    sheet.set_margin_start(12);
    sheet.set_margin_end(12);
    sheet.set_margin_bottom(8);
    sheet.set_visible(false);
    crate::testid::set_test_id(&sheet, ids::ADMIN_DNS_RENAME_SHEET);

    let title = gtk::Label::new(Some(admin::dns::rename::SHEET_TITLE));
    title.add_css_class("title-4");
    title.set_halign(gtk::Align::Start);
    sheet.append(&title);

    let new_primary_label = gtk::Label::new(Some(admin::dns::rename::NEW_PRIMARY_LABEL));
    new_primary_label.add_css_class("dim-label");
    new_primary_label.set_halign(gtk::Align::Start);
    sheet.append(&new_primary_label);

    // Target picker: an empty DropDown; `render_admin_dns` fills its string model
    // + the parallel `targets` map from the active non-primary domains (the
    // two-step rule — the wizard never adds a domain).
    let select = gtk::DropDown::from_strings(&[]);
    select.add_css_class("flat");
    select.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&select, ids::ADMIN_DNS_RENAME_NEW_PRIMARY_SELECT);
    sheet.append(&select);

    let grace_label = gtk::Label::new(Some(admin::dns::rename::GRACE_DAYS_LABEL));
    grace_label.add_css_class("dim-label");
    grace_label.set_halign(gtk::Align::Start);
    sheet.append(&grace_label);

    let grace_input = gtk::Entry::new();
    grace_input.set_input_purpose(gtk::InputPurpose::Digits);
    grace_input.set_halign(gtk::Align::Start);
    grace_input.set_max_width_chars(4);
    crate::testid::set_test_id(&grace_input, ids::ADMIN_DNS_RENAME_GRACE_DAYS_INPUT);
    sheet.append(&grace_input);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);

    let submit = gtk::Button::with_label(admin::dns::rename::SUBMIT);
    submit.add_css_class("suggested-action");
    crate::testid::set_test_id(&submit, ids::ADMIN_DNS_RENAME_SUBMIT_BUTTON);
    // tui's `admin::Action::SubmitDnsRename`.
    crate::offline_gate::declare_wire_kind(&submit, "fauna.bridges.start_primary_domain_rename");
    actions.append(&submit);

    let cancel = gtk::Button::with_label(admin::dns::rename::CANCEL);
    crate::testid::set_test_id(&cancel, ids::ADMIN_DNS_RENAME_CANCEL_BUTTON);
    actions.append(&cancel);

    sheet.append(&actions);

    let targets: RenameTargets = Rc::new(RefCell::new(Vec::new()));

    let rename_ui = RenameUi {
        banner,
        sheet,
        select,
        grace_input,
        submit,
        targets,
        abort_armed: Rc::new(RefCell::new(None)),
        complete_armed: Rc::new(RefCell::new(None)),
    };

    // The submit is painted from the shared draft answer (an active
    // non-primary pick, a grace blank or 1–30, no rename in flight) on every
    // edit of the sheet and every render.
    let repaint: Rc<dyn Fn()> = {
        let rename_ui = rename_ui.clone();
        let ld = Rc::clone(last_local_domains);
        Rc::new(move || {
            crate::possible::paint(
                &rename_ui.submit,
                None,
                rename_draft_answer(&rename_ui, ld.borrow().as_ref()),
            );
        })
    };
    {
        let repaint = Rc::clone(&repaint);
        rename_ui.grace_input.connect_changed(move |_| repaint());
    }
    {
        let repaint = Rc::clone(&repaint);
        rename_ui.select.connect_selected_notify(move |_| repaint());
    }
    repaint();

    // Submit: ask the same answer (a refusal goes on `error-message`), map the
    // picker's selection → its parallel domain_id, take the grace draft (blank
    // → `None` = the nest default; an invalid one was refused above, never
    // replaced by the default) and dispatch StartPrimaryRename. The sheet stays
    // open until the save succeeded ([`close_dns_form`]).
    {
        let client = Rc::clone(client);
        let rename = rename_ui.clone();
        let refusal = refusal.clone();
        let ld = Rc::clone(last_local_domains);
        rename_ui.submit.connect_clicked(move |_| {
            let answer = rename_draft_answer(&rename, ld.borrow().as_ref());
            if refusal.refuse(&answer) {
                return;
            }
            let idx = rename.select.selected() as usize;
            let Some((_, domain_id)) = rename.targets.borrow().get(idx).cloned() else {
                return;
            };
            let Ok(grace_days) = fauna_client_mail_settings::domain_forms::parse_rename_days(
                &rename.grace_input.text(),
            ) else {
                return;
            };
            refusal.clear();
            client.start_primary_rename(domain_id, grace_days);
        });
    }

    // Cancel: hide without starting a rename.
    {
        let sheet = rename_ui.sheet.clone();
        cancel.connect_clicked(move |_| sheet.set_visible(false));
    }

    rename_ui
}

/// Build the deployment-wide in-flight primary-domain-rename banner
/// (`admin-dns-rename-banner`; mail-primary-domain-rename.md § UX surface) — a
/// dumb render of the projected [`PrimaryDomainRenameView`]. Complete/Abort are
/// reveal-then-confirm (the confirm copy names the cache-flush / inverse-re-flip
/// cost); Extend pushes the grace window out by N days. Every action is gated on
/// the view's `can_*` flags — the nest owns state advancement + validation, so a
/// refusal surfaces via the page error-message. Rebuilt each render, so the
/// Abort and Complete reveal state is carried in `RenameUi` across the re-render.
///
/// [`PrimaryDomainRenameView`]: fauna_client_mail_settings::PrimaryDomainRenameView
fn build_rename_banner(
    view: &fauna_client_mail_settings::PrimaryDomainRenameView,
    ui: &RenameUi,
    client: &Rc<FaunaClient>,
) -> gtk::Box {
    let banner = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    banner.add_css_class("card");
    banner.set_margin_top(8);
    banner.set_margin_bottom(8);
    crate::testid::set_test_id(&banner, ids::ADMIN_DNS_RENAME_BANNER);

    // Head: title + old → new.
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::new(Some(admin::dns::rename::BANNER_TITLE));
    title.add_css_class("title-4");
    title.set_halign(gtk::Align::Start);
    head.append(&title);
    let arrow = gtk::Label::new(Some(&format!(
        "{} → {}",
        view.old_primary_domain, view.new_primary_domain
    )));
    arrow.add_css_class("monospace");
    head.append(&arrow);
    banner.append(&head);

    // Meta: state + (post-flip) grace countdown.
    let meta = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let state = gtk::Label::new(Some(&format!(
        "{} {}",
        admin::dns::rename::STATE_LABEL,
        view.state
    )));
    state.add_css_class("dim-label");
    meta.append(&state);
    if view.is_post_flip_active
        && let Some(ends_at) = view.grace_ends_at
    {
        let grace = gtk::Label::new(Some(&format!(
            "{} {}",
            admin::dns::rename::GRACE_ENDS,
            grace_remaining(ends_at)
        )));
        grace.add_css_class("dim-label");
        meta.append(&grace);
    }
    banner.append(&meta);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);

    // Each control is the shared rename view's answer (`dns-management.md`
    // § Errors & edge cases): absent outside the states that take it, and the
    // dispatching confirm asks it again. Possible-or-absent only, so the
    // reveal → confirm swap keeps its own visibility.
    // Complete (reveal → confirm). `force` iff can_force_complete (still in
    // `grace`, before the window elapses).
    let complete = view.complete_possibility();
    if complete.is_shown() {
        let complete_btn = gtk::Button::with_label(admin::dns::rename::COMPLETE);
        crate::testid::set_test_id(&complete_btn, ids::ADMIN_DNS_RENAME_COMPLETE_BUTTON);
        let confirm_btn = gtk::Button::with_label(admin::dns::rename::COMPLETE_CONFIRM);
        confirm_btn.add_css_class("suggested-action");
        let armed = ui.complete_armed.borrow().as_deref() == Some(view.rename_id.as_slice());
        complete_btn.set_visible(!armed);
        confirm_btn.set_visible(armed);
        crate::testid::set_test_id(&confirm_btn, ids::ADMIN_DNS_RENAME_COMPLETE_CONFIRM_BUTTON);
        // The reveal-only `complete_btn` arms this; the confirm is the dispatch
        // (tui's `admin::Action::ConfirmDnsRenameComplete`).
        crate::offline_gate::declare_wire_kind(
            &confirm_btn,
            "fauna.bridges.complete_primary_domain_rename",
        );
        // Early-complete warning, revealed alongside the confirm (force only).
        let warn = gtk::Label::new(Some(admin::dns::rename::COMPLETE_FORCE_WARNING));
        warn.add_css_class("warning");
        warn.set_wrap(true);
        warn.set_visible(armed && view.can_force_complete);
        {
            let confirm_btn = confirm_btn.clone();
            let warn = warn.clone();
            let force = view.can_force_complete;
            let complete_armed = Rc::clone(&ui.complete_armed);
            let rename_id = view.rename_id.clone();
            complete_btn.connect_clicked(move |btn| {
                *complete_armed.borrow_mut() = Some(rename_id.clone());
                btn.set_visible(false);
                confirm_btn.set_visible(true);
                if force {
                    warn.set_visible(true);
                }
            });
        }
        {
            let client = Rc::clone(client);
            let rename_id = view.rename_id.clone();
            let force = view.can_force_complete;
            confirm_btn.connect_clicked(move |_| {
                if complete.is_possible() {
                    client.complete_primary_rename(rename_id.clone(), force);
                }
            });
        }
        actions.append(&complete_btn);
        actions.append(&confirm_btn);
        actions.append(&warn);
    }

    // Extend (input + button) — push grace_ends_at out by N days.
    let extend = view.extend_possibility();
    if extend.is_shown() {
        let extend_input = gtk::Entry::new();
        extend_input.set_input_purpose(gtk::InputPurpose::Digits);
        extend_input.set_text("7");
        extend_input.set_max_width_chars(3);
        crate::testid::set_test_id(&extend_input, ids::ADMIN_DNS_RENAME_EXTEND_DAYS_INPUT);
        let extend_btn = gtk::Button::with_label(admin::dns::rename::EXTEND);
        crate::testid::set_test_id(&extend_btn, ids::ADMIN_DNS_RENAME_EXTEND_BUTTON);
        // tui's `admin::Action::ExtendDnsRenameGrace`.
        crate::offline_gate::declare_wire_kind(
            &extend_btn,
            "fauna.bridges.extend_primary_domain_rename_grace",
        );
        // The button: the view's extend answer, then the shared draft
        // predicate over the typed days — painted on every keystroke, and
        // asked again at the press.
        let extend_answer = {
            let extend = extend.clone();
            move |entry: &gtk::Entry| {
                extend.clone().and(
                    fauna_client_mail_settings::domain_forms::extend_draft_possibility(
                        &entry.text(),
                    ),
                )
            }
        };
        crate::possible::paint(&extend_btn, None, extend_answer(&extend_input));
        {
            let extend_btn = extend_btn.clone();
            let extend_answer = extend_answer.clone();
            extend_input.connect_changed(move |entry| {
                crate::possible::paint(&extend_btn, None, extend_answer(entry));
            });
        }
        {
            let client = Rc::clone(client);
            let rename_id = view.rename_id.clone();
            let extend_input = extend_input.clone();
            extend_btn.connect_clicked(move |_| {
                if !extend_answer(&extend_input).is_possible() {
                    return;
                }
                if let Ok(n) = extend_input.text().trim().parse::<i64>() {
                    client.extend_primary_rename_grace(rename_id.clone(), n);
                }
            });
        }
        actions.append(&extend_input);
        actions.append(&extend_btn);
    }

    // Abort (reveal → confirm). The post-flip confirm names the inverse-re-flip
    // cost; pre-flip abort is cheap (nothing to unwind).
    let abort = view.abort_possibility();
    if abort.is_shown() {
        let abort_btn = gtk::Button::with_label(admin::dns::rename::ABORT);
        abort_btn.add_css_class("destructive-action");
        crate::testid::set_test_id(&abort_btn, ids::ADMIN_DNS_RENAME_ABORT_BUTTON);
        let confirm_btn = gtk::Button::with_label(admin::dns::rename::ABORT_CONFIRM);
        confirm_btn.add_css_class("destructive-action");
        let armed = ui.abort_armed.borrow().as_deref() == Some(view.rename_id.as_slice());
        abort_btn.set_visible(!armed);
        confirm_btn.set_visible(armed);
        crate::testid::set_test_id(&confirm_btn, ids::ADMIN_DNS_RENAME_ABORT_CONFIRM_BUTTON);
        // The reveal-only `abort_btn` arms this; the confirm is the dispatch
        // (tui's `admin::Action::ConfirmDnsRenameAbort`).
        crate::offline_gate::declare_wire_kind(
            &confirm_btn,
            "fauna.bridges.abort_primary_domain_rename",
        );
        let warn = gtk::Label::new(Some(admin::dns::rename::ABORT_POSTFLIP_WARNING));
        warn.add_css_class("warning");
        warn.set_wrap(true);
        warn.set_visible(armed && !view.is_pre_flip);
        {
            let confirm_btn = confirm_btn.clone();
            let warn = warn.clone();
            let post_flip = !view.is_pre_flip;
            let abort_armed = Rc::clone(&ui.abort_armed);
            let rename_id = view.rename_id.clone();
            abort_btn.connect_clicked(move |btn| {
                *abort_armed.borrow_mut() = Some(rename_id.clone());
                btn.set_visible(false);
                confirm_btn.set_visible(true);
                if post_flip {
                    warn.set_visible(true);
                }
            });
        }
        {
            let client = Rc::clone(client);
            let rename_id = view.rename_id.clone();
            confirm_btn.connect_clicked(move |_| {
                if abort.is_possible() {
                    client.abort_primary_rename(rename_id.clone(), None);
                }
            });
        }
        actions.append(&abort_btn);
        actions.append(&confirm_btn);
        actions.append(&warn);
    }

    banner.append(&actions);
    banner
}

/// Client-rendered countdown to a rename's `grace_ends_at` (epoch-millis). The
/// rename *state* is nest-authoritative; only this *display* is client-side.
/// Routes through the shared `fauna_core::format::grace_countdown`
/// (value-formatting.md § Grace countdown); `None` means past the deadline,
/// render the elapsed label.
fn grace_remaining(ends_at_ms: i64) -> String {
    let now_ms = fauna_core::data::Timestamp::now_millis_or_zero() as i64;
    crate::i18n::grace_countdown(ends_at_ms, now_ms)
        .unwrap_or_else(|| admin::dns::rename::GRACE_ELAPSED.to_string())
}

/// Build the always-present add-domain form: a reveal button
/// (`admin-dns-add-domain-button`) that toggles an inline row with the
/// domain-name entry (`admin-dns-add-domain-input`) + submit/cancel buttons.
/// Submit dispatches `add_local_domain` (the shared `LocalDomainMachine`), then
/// clears + hides the form; the resulting `AdminLocalDomainsLoaded` re-renders
/// the list with the new domain. Built once (not rebuilt per render), so it
/// keeps focus/state across list refreshes.
/// The add-domain form's widgets ([`build_add_domain_form`]).
struct AddDomainForm {
    container: gtk::Box,
    warning: gtk::Label,
    form: gtk::Box,
    warning_shown_for: Rc<std::cell::Cell<bool>>,
    input: gtk::Entry,
    submit: gtk::Button,
    /// Clear + hide the form, restoring the add button.
    close: Rc<dyn Fn()>,
}

fn build_add_domain_form(
    client: &Rc<FaunaClient>,
    refusal: &DnsRefusal,
    last_local_domains: &Rc<RefCell<Option<LocalDomainsSnapshot>>>,
) -> AddDomainForm {
    let container = gtk::Box::new(gtk::Orientation::Vertical, 4);
    container.set_margin_start(12);
    container.set_margin_end(12);
    container.set_margin_bottom(8);

    let add_btn = gtk::Button::with_label(admin::dns::ADD_DOMAIN);
    add_btn.add_css_class("suggested-action");
    add_btn.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&add_btn, ids::ADMIN_DNS_ADD_DOMAIN_BUTTON);
    container.append(&add_btn);

    // A domainless nest's first add is a one-way door — say so before the
    // submit that makes it irreversible (`deployment-home-with-public-relay.md`
    // § MUA reach; `mail-multidomain.md` § Wizard steps, step 7).
    // `adding_first_domain` is cached in `warning_shown_for` at each
    // `render_admin_dns` so the reveal click (below) can decide visibility
    // without re-reading the snapshot.
    let warning = gtk::Label::new(Some(admin::dns::ADD_DOMAIN_PRIMARY_WARNING));
    crate::testid::set_test_id(&warning, ids::ADMIN_DNS_ADD_DOMAIN_PRIMARY_WARNING);
    warning.set_wrap(true);
    warning.set_halign(gtk::Align::Start);
    warning.set_visible(false);
    container.append(&warning);
    let warning_shown_for = Rc::new(std::cell::Cell::new(false));

    // Inline form, hidden until the add button is clicked.
    let form = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    form.set_visible(false);

    let input = gtk::Entry::new();
    input.set_hexpand(true);
    input.set_placeholder_text(Some(admin::dns::ADD_DOMAIN_PLACEHOLDER));
    crate::testid::set_test_id(&input, ids::ADMIN_DNS_ADD_DOMAIN_INPUT);
    form.append(&input);

    let submit = gtk::Button::with_label(admin::dns::ADD_DOMAIN_SUBMIT);
    submit.add_css_class("suggested-action");
    crate::testid::set_test_id(&submit, ids::ADMIN_DNS_ADD_DOMAIN_SUBMIT_BUTTON);
    // tui's `admin::Action::SubmitDnsAddDomain`.
    crate::offline_gate::declare_wire_kind(&submit, "fauna.bridges.add_local_domain");
    form.append(&submit);

    let cancel = gtk::Button::with_label(common::CANCEL);
    crate::testid::set_test_id(&cancel, ids::ADMIN_DNS_ADD_DOMAIN_CANCEL_BUTTON);
    form.append(&cancel);

    container.append(&form);

    // Add button reveals the form (and hides itself). The warning follows the
    // form's open state, shown only when the cached snapshot says this add
    // would be the first (`render_admin_dns` keeps `warning_shown_for` current).
    {
        let form_ref = form.clone();
        let input_ref = input.clone();
        let warning_ref = warning.clone();
        let shown_for = Rc::clone(&warning_shown_for);
        add_btn.connect_clicked(move |btn| {
            btn.set_visible(false);
            form_ref.set_visible(true);
            warning_ref.set_visible(shown_for.get());
            input_ref.grab_focus();
        });
    }

    // Close clears + hides the form, restoring the add button — the Cancel
    // press, and [`close_dns_form`] once an add succeeded.
    let close: Rc<dyn Fn()> = {
        let form_ref = form.clone();
        let input_ref = input.clone();
        let add_ref = add_btn.clone();
        let warning_ref = warning.clone();
        Rc::new(move || {
            input_ref.set_text("");
            form_ref.set_visible(false);
            warning_ref.set_visible(false);
            add_ref.set_visible(true);
        })
    };
    {
        let close = Rc::clone(&close);
        cancel.connect_clicked(move |_| close());
    }

    // The submit is painted from the shared answer (the domains read in, a
    // well-formed name not already active) on every keystroke and render.
    {
        let submit = submit.clone();
        let ld = Rc::clone(last_local_domains);
        input.connect_changed(move |entry| {
            crate::possible::paint(
                &submit,
                None,
                fauna_client_mail_settings::domain_forms::add_domain_possibility(
                    ld.borrow().as_ref(),
                    &entry.text(),
                ),
            );
        });
    }

    // Submit asks the same answer (a refusal goes on `error-message`) and
    // dispatches add_local_domain with the typed (trimmed, lowercased) domain.
    // The form stays open, with what was typed, until the add succeeded
    // ([`close_dns_form`]). `Rc<dyn Fn()>` so both the submit click and the
    // entry's `activate` (Enter) share one body.
    let do_submit: Rc<dyn Fn()> = {
        let client = Rc::clone(client);
        let input_ref = input.clone();
        let refusal = refusal.clone();
        let ld = Rc::clone(last_local_domains);
        Rc::new(move || {
            let draft = input_ref.text();
            let answer = fauna_client_mail_settings::domain_forms::add_domain_possibility(
                ld.borrow().as_ref(),
                &draft,
            );
            if refusal.refuse(&answer) {
                return;
            }
            refusal.clear();
            client.add_local_domain(draft.trim().to_lowercase());
        })
    };
    {
        let do_submit = Rc::clone(&do_submit);
        submit.connect_clicked(move |_| do_submit());
    }
    // Enter in the entry submits too.
    {
        let do_submit = Rc::clone(&do_submit);
        input.connect_activate(move |_| do_submit());
    }

    crate::possible::paint(
        &submit,
        None,
        fauna_client_mail_settings::domain_forms::add_domain_possibility(
            last_local_domains.borrow().as_ref(),
            "",
        ),
    );

    AddDomainForm {
        container,
        warning,
        form,
        warning_shown_for,
        input,
        submit,
        close,
    }
}

/// Build the always-present write-only add-credential form: a reveal button
/// (`admin-dns-add-credential-button`) toggling a form with per-provider buttons
/// (`admin-dns-add-credential-provider-row[<pid>]`, one per DNS-capable provider),
/// a dynamic field-entry container (`admin-dns-add-credential-form`, rebuilt on
/// provider-select from the provider's `Capability::Dns` fields), and
/// submit/cancel buttons. Submit collects the typed fields into a
/// `Vec<DnsCredentialField>` and dispatches `client.dns_put_credentials` (the
/// shared `DnsManagementMachine` verifies the credential then seals it into
/// `fauna.state.dns`). On a failed verify the page `error-message` shows the
/// rejection and nothing is stored.
///
/// Mirrors onboarding's `dns_config` provider-row + per-field-entry pattern
/// (priority #3 — same concepts) but is self-contained (no `OnboardingMachine`).
/// Like `build_add_domain_form` it is built once (not rebuilt per render), so it
/// keeps half-typed state across credential-list refreshes. `accessible_role(Group)`
/// on the container Boxes so AT-SPI exposes them headless (plain Box → role
/// Generic, which the Linux bridge may omit); the provider buttons + field
/// entries have definite roles regardless.
/// The add-credential form's widgets ([`build_add_credential_form`]).
struct CredentialForm {
    container: gtk::Box,
    submit: gtk::Button,
    answer: Rc<dyn Fn() -> Possibility>,
    close: Rc<dyn Fn()>,
}

fn build_add_credential_form(client: &Rc<FaunaClient>, refusal: &DnsRefusal) -> CredentialForm {
    use fauna_provisioning::{Capability, PROVIDERS};

    let container = gtk::Box::new(gtk::Orientation::Vertical, 4);
    container.set_margin_top(4);

    let add_btn = gtk::Button::with_label(admin::dns::ADD_CREDENTIAL);
    add_btn.add_css_class("suggested-action");
    add_btn.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&add_btn, ids::ADMIN_DNS_ADD_CREDENTIAL_BUTTON);
    container.append(&add_btn);

    // Inline form, hidden until the reveal button is clicked. GTK4 AT-SPI only
    // exposes *visible* widgets, so the provider buttons / field entries enter
    // the tree on reveal — the e2e flow clicks the reveal button first.
    let form = gtk::Box::new(gtk::Orientation::Vertical, 8);
    form.set_visible(false);

    // Per-provider buttons (one per DNS-capable provider), keyed [<pid>] exactly
    // like onboarding's `dns-provider-row`.
    let provider_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    crate::testid::set_test_id(&provider_row, ids::ADMIN_DNS_ADD_CREDENTIAL_PROVIDER_ROW);
    form.append(&provider_row);

    // Field-entry container, rebuilt on provider-select (mirrors onboarding's
    // `dns-credentials-form`). Empty until a provider is chosen.
    let fields_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    crate::testid::set_test_id(&fields_box, ids::ADMIN_DNS_ADD_CREDENTIAL_FORM);
    form.append(&fields_box);

    // Selected provider id + the live (field_id, Entry) pairs the submit reads.
    let selected: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let entries: Rc<RefCell<Vec<(String, gtk::Entry)>>> = Rc::new(RefCell::new(Vec::new()));

    // The submit's answer over the live draft (a provider picked, every one of
    // its DNS fields typed) — the shared `credential_draft_possibility`.
    let answer: Rc<dyn Fn() -> Possibility> = {
        let selected = Rc::clone(&selected);
        let entries = Rc::clone(&entries);
        Rc::new(move || {
            let typed: Vec<(String, String)> = entries
                .borrow()
                .iter()
                .map(|(id, e)| (id.clone(), e.text().to_string()))
                .collect();
            let fields: Vec<(&str, &str)> = typed
                .iter()
                .map(|(id, v)| (id.as_str(), v.as_str()))
                .collect();
            fauna_client_dns::affordances::credential_draft_possibility(
                selected.borrow().is_some(),
                &fields,
            )
        })
    };
    // Laid out below; the repaint is wired into each provider click and field.
    let submit = gtk::Button::with_label(admin::dns::ADD_CREDENTIAL_SUBMIT);
    let repaint: Rc<dyn Fn()> = {
        let submit = submit.clone();
        let answer = Rc::clone(&answer);
        Rc::new(move || crate::possible::paint(&submit, None, answer()))
    };

    for p in PROVIDERS
        .iter()
        .filter(|p| p.capabilities.contains(&Capability::Dns))
    {
        let btn = gtk::Button::with_label(&resolve_i18n(p.display_name_key));
        let pid = p.id.as_str().to_string();
        crate::testid::set_test_id(
            &btn,
            &format!("admin-dns-add-credential-provider-row[{pid}]"),
        );
        {
            let fields_box = fields_box.clone();
            let entries = Rc::clone(&entries);
            let selected = Rc::clone(&selected);
            let pid_for_click = pid.clone();
            let repaint = Rc::clone(&repaint);
            btn.connect_clicked(move |_| {
                *selected.borrow_mut() = Some(pid_for_click.clone());
                rebuild_credential_fields(&fields_box, &entries, &pid_for_click, &repaint);
                repaint();
            });
        }
        provider_row.append(&btn);
    }

    // Submit + cancel row.
    let btn_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    submit.add_css_class("suggested-action");
    crate::testid::set_test_id(&submit, ids::ADMIN_DNS_ADD_CREDENTIAL_SUBMIT_BUTTON);
    btn_row.append(&submit);
    let cancel = gtk::Button::with_label(common::CANCEL);
    crate::testid::set_test_id(&cancel, ids::ADMIN_DNS_ADD_CREDENTIAL_CANCEL_BUTTON);
    btn_row.append(&cancel);
    form.append(&btn_row);

    container.append(&form);

    // Reveal: hide the add button, show the form.
    {
        let form_ref = form.clone();
        add_btn.connect_clicked(move |btn| {
            btn.set_visible(false);
            form_ref.set_visible(true);
        });
    }

    // Reset: clear selection + fields, hide the form, restore the add button.
    let reset: Rc<dyn Fn()> = {
        let form_ref = form.clone();
        let add_ref = add_btn.clone();
        let fields_box = fields_box.clone();
        let selected = Rc::clone(&selected);
        let entries = Rc::clone(&entries);
        let repaint = Rc::clone(&repaint);
        Rc::new(move || {
            *selected.borrow_mut() = None;
            entries.borrow_mut().clear();
            clear_box(&fields_box);
            form_ref.set_visible(false);
            add_ref.set_visible(true);
            repaint();
        })
    };

    {
        let reset = Rc::clone(&reset);
        cancel.connect_clicked(move |_| reset());
    }

    // Submit: ask the same answer (no provider, or a blank field, is refused
    // on `error-message` with its reason), collect (field_id, value) and
    // dispatch PutCredentials. The form — and the secrets typed into it — stays
    // until the provider verified the credential and it was sealed
    // ([`close_dns_form`]); a rejection leaves it open to correct, the
    // error-message saying why.
    {
        let client = Rc::clone(client);
        let selected = Rc::clone(&selected);
        let entries = Rc::clone(&entries);
        let answer = Rc::clone(&answer);
        let refusal = refusal.clone();
        submit.connect_clicked(move |_| {
            if refusal.refuse(&answer()) {
                return;
            }
            let Some(pid) = selected.borrow().clone() else {
                return;
            };
            let fields: Vec<fauna_client_dns::DnsCredentialField> = entries
                .borrow()
                .iter()
                .map(|(id, e)| fauna_client_dns::DnsCredentialField {
                    id: id.clone(),
                    value: e.text().to_string().into(),
                })
                .collect();
            // No label input on the add-form, so the provider's translated
            // display name is the label (same as Apple, web, android, tui).
            let label = PROVIDERS
                .iter()
                .find(|p| p.id.as_str() == pid)
                .map_or_else(|| pid.clone(), |p| resolve_i18n(p.display_name_key));
            refusal.clear();
            client.dns_put_credentials(pid, fields, label);
        });
    }
    repaint();

    CredentialForm {
        container,
        submit,
        answer,
        close: reset,
    }
}

/// Rebuild the add-credential form's field entries for the selected provider:
/// one labeled `gtk::Entry` per `Capability::Dns` field (Secret fields masked),
/// the entry's test id being the raw `providers.yaml` field id (e.g. Cloudflare
/// `api-token`) — the same convention onboarding's `generic_provider_form` uses,
/// so the e2e bridge types into `api-token` directly. Records each `(field_id,
/// Entry)` into `entries` for the submit handler to read at dispatch time.
fn rebuild_credential_fields(
    fields_box: &gtk::Box,
    entries: &Rc<RefCell<Vec<(String, gtk::Entry)>>>,
    provider_id: &str,
    on_change: &Rc<dyn Fn()>,
) {
    use fauna_provisioning::{Capability, FieldType, PROVIDERS};

    clear_box(fields_box);
    entries.borrow_mut().clear();

    let Some(provider) = PROVIDERS.iter().find(|p| p.id.as_str() == provider_id) else {
        return;
    };
    for field in provider
        .fields
        .iter()
        .filter(|f| f.kinds.contains(&Capability::Dns))
    {
        // role(Group) on the row Box so AT-SPI walks into it (plain Box → Generic).
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .accessible_role(gtk::AccessibleRole::Group)
            .build();

        let label = gtk::Label::new(Some(&resolve_i18n(field.label_key)));
        label.add_css_class("dim-label");
        label.set_halign(gtk::Align::Start);
        label.set_xalign(0.0);
        row.append(&label);

        let entry = gtk::Entry::builder().hexpand(true).build();
        if matches!(field.field_type, FieldType::Secret | FieldType::HostedAuth) {
            entry.set_visibility(false);
        }
        crate::testid::set_test_id(&entry, field.id);
        {
            let on_change = Rc::clone(on_change);
            entry.connect_changed(move |_| on_change());
        }
        row.append(&entry);

        fields_box.append(&row);
        entries.borrow_mut().push((field.id.to_string(), entry));
    }
}

/// Map a record's optional verify verdict to its display text + CSS class. A
/// missing verdict (verify not yet returned, or didn't cover this row) reads as
/// "checking" — the neutral no-verdict state, never a false green/red. The
/// verdict → label **key** decision is single-sourced in
/// `fauna_core::format::dns_verdict_label` (passing this record's `VerifyStatus`
/// serde variant name plus what public DNS actually served, resolved through
/// linux's i18n — so a `Mismatch` reads "found 1.2.3.4" rather than dead-ending);
/// the red/green CSS class stays an idiomatic per-app render.
/// value-formatting.md § DNS verdict label.
fn verdict_text_and_class(verdict: Option<&RecordVerdict>) -> (String, &'static str) {
    let (variant, css) = match verdict.map(|v| v.status) {
        Some(VerifyStatus::Ok) => ("Ok", "success"),
        Some(VerifyStatus::Missing) => ("Missing", "error"),
        Some(VerifyStatus::Mismatch) => ("Mismatch", "error"),
        Some(VerifyStatus::Checking) | None => ("Checking", "dim-label"),
    };
    let observed = verdict.map(|v| v.observed.as_slice()).unwrap_or(&[]);
    let text = fauna_core::format::dns_verdict_label(variant, observed)
        .resolve(crate::i18n::strings::lookup);
    (text, css)
}

/// One labelled field row inside a DNS record card. The testid sits on the value
/// label so the e2e bridge reads the text directly (same convention as the
/// bridges-pending card fields).
fn dns_field_row(caption: &str, value: &str, value_testid: &str, monospace: bool) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_start(12);
    row.set_margin_end(12);
    row.set_margin_top(2);
    row.set_margin_bottom(2);

    let cap = gtk::Label::new(Some(caption));
    cap.add_css_class("dim-label");
    cap.set_halign(gtk::Align::Start);
    cap.set_width_chars(8);
    cap.set_xalign(0.0);
    row.append(&cap);

    let val = gtk::Label::new(Some(value));
    val.set_halign(gtk::Align::Start);
    val.set_hexpand(true);
    val.set_xalign(0.0);
    val.set_selectable(true);
    val.set_wrap(true);
    if monospace {
        val.add_css_class("monospace");
    }
    crate::testid::set_test_id(&val, value_testid);
    row.append(&val);

    row
}

/// Render the unified admin-dns page, merging the cached [`LocalDomainsSnapshot`]
/// (the domain set + `is_primary` + soft-deleted, authoritative for the CRUD
/// list) with the [`DnsSnapshot`] record matrix (overlaid per domain by name).
/// One indexed `admin-dns-domain` section per active domain (name + mode +
/// primary-badge / remove-button + its `admin-dns-record` rows), then the
/// soft-deleted `admin-dns-removed-domain` group. Rebuilt on every snapshot
/// update; the add-form is separate (built once in `build_dns_page`).
///
/// Until the local-domains snapshot arrives (both fetches fire on nav), falls
/// back to rendering the DNS snapshot's domains read-only so records appear ASAP.
pub fn render_admin_dns(handles: &AdminHandles, client: &Rc<FaunaClient>) {
    let ld = handles.last_local_domains.borrow();
    let dns = handles.last_dns.borrow();

    // Error: prefer CRUD feedback (local_domains, e.g. cannot_remove_primary),
    // then list/verify (dns).
    // A refusal the page just said stays on screen across the renders that
    // follow (`DnsRefusal`); then CRUD feedback, then list/verify.
    let ui = &handles.dns_page_ui;
    let refused = ui.refusal.reason.borrow().clone();
    let error = refused
        .as_deref()
        .or_else(|| ld.as_ref().and_then(|s| s.error.as_deref()))
        .or_else(|| dns.as_ref().and_then(|s| s.error.as_deref()));
    render_page_error(&handles.dns_records_error, error);

    // Page-level controls, painted from the shared answers over the two reads
    // (`dns-management.md` § Errors & edge cases): the add-domain, add-credential
    // and rename submits, and the master switch for the flip it would make.
    crate::possible::paint(
        &ui.add_domain_submit,
        None,
        fauna_client_mail_settings::domain_forms::add_domain_possibility(
            ld.as_ref(),
            &ui.add_domain_input.text(),
        ),
    );
    crate::possible::paint(&ui.credential_submit, None, (ui.credential_answer)());
    crate::possible::paint(
        &handles.dns_rename.submit,
        None,
        rename_draft_answer(&handles.dns_rename, ld.as_ref()),
    );
    // Loading is not empty: the placeholder says "No domains yet" only once
    // the domains read resolved.
    if ld.is_some() {
        ui.placeholder.set_title(admin::dns::EMPTY);
        ui.placeholder.set_description(Some(admin::dns::EMPTY_DESC));
    } else {
        ui.placeholder.set_title(common::LOADING);
        ui.placeholder.set_description(None);
    }

    // First-add irreversibility warning (`deployment-home-with-public-relay.md`
    // § MUA reach): cache the current hint for the reveal click, and correct the
    // warning's own visibility now if the add-domain form happens to already be
    // open (rare — the form always closes on submit, so a re-render mid-open is
    // only a concurrent fetch, e.g. the admin-users list arriving).
    let adding_first_domain = ld.as_ref().map(|s| s.adding_first_domain).unwrap_or(false);
    handles.dns_adding_first_domain.set(adding_first_domain);
    if handles.dns_add_domain_form.is_visible() {
        handles
            .dns_add_domain_warning
            .set_visible(adding_first_domain);
    }

    // The rows are domains × (catch-all + role addresses) drop-downs over every
    // account, built on the UI thread. An admin's sign-in feeds this render several
    // times with the page off screen, and on a large nest one rebuild held the main
    // loop past the agent's 25 s (e2e-conventions.md convention 11). Rows nobody can
    // see wait for the visit: the `connect_map` in `build_admin_view` re-reads.
    if !handles.dns_records_list.is_mapped() {
        return;
    }

    clear_list_box(&handles.dns_records_list);

    // Record matrix lookup by domain name (from the DNS snapshot).
    let dns_by_name: HashMap<&str, &fauna_client_dns::DomainView> = dns
        .as_ref()
        .map(|s| s.domains.iter().map(|d| (d.domain.as_str(), d)).collect())
        .unwrap_or_default();

    // Per-domain served-cert health lookup (tls-certificates.md § C.4), populated
    // by `RefreshCertStatus` (`fauna.tls.cert_status`). Empty until that read
    // returns; a domain with no entry renders a "checking" badge.
    let cert_by_name: HashMap<&str, &fauna_client_dns::CertStatusRow> = dns
        .as_ref()
        .map(|s| {
            s.cert_statuses
                .iter()
                .map(|c| (c.domain.as_str(), c))
                .collect()
        })
        .unwrap_or_default();

    // Per-domain `_acme-challenge` CNAME delegation lookup (tls-certificates.md
    // § B tier 3, S6b), projected from `DnsConfig.delegations` on `Refresh`.
    let delegation_by_name: HashMap<&str, &fauna_client_dns::DelegationView> = dns
        .as_ref()
        .map(|s| {
            s.delegations
                .iter()
                .map(|d| (d.domain.as_str(), d))
                .collect()
        })
        .unwrap_or_default();

    // The single in-flight manual-paste issuance, if any (tls-certificates.md
    // § B tier 3, S6a): `snapshot.pending_cert` holds at most one suspended order
    // (the machine rejects a second `BeginManualIssueCert`), so its `domain`
    // selects which section renders the paste surface + complete/cancel.
    let pending_cert = dns.as_ref().and_then(|s| s.pending_cert.as_ref());

    // Zones the admin's held credentials cover — the delegate-zone-select
    // options (DelegateRenewal validates a held credential covers the chosen
    // zone). Sorted + deduped; empty disables the delegate affordance.
    let cred_zones: Vec<String> = dns
        .as_ref()
        .map(|s| {
            let mut z: Vec<String> = s
                .credentials
                .iter()
                .flat_map(|c| c.zones.iter().cloned())
                .collect();
            z.sort();
            z.dedup();
            z
        })
        .unwrap_or_default();

    // Actor options for the per-domain catch-all + role-address pickers
    // (`admin-dns-domain-catch-all-select` / `-role-address-<role>-select`):
    // every account on the nest (admin.md § 2 → *Which accounts a picker
    // offers*), mapped by the shared `fauna_client_admin::actor_picker_options`
    // (the two-halves rule's display half). Empty until `AdminUsersLoaded`
    // arrives (its handler re-renders us).
    let actors: Vec<(Vec<u8>, String)> = handles
        .picker_users
        .borrow()
        .as_deref()
        .map(fauna_client_admin::actor_picker_options)
        .unwrap_or_default();

    // Primary-domain-rename state (mail-primary-domain-rename.md § UX surface),
    // threaded into each row's affordances (`build_domain_section`) + the
    // deployment-wide banner (rebuilt below). `active_rename` drives the per-row
    // in-flight state + the banner; the rename and promote buttons are painted
    // from the shared answers (`DnsRowAnswers`).
    let active_rename = ld.as_ref().and_then(|s| s.active_rename.clone());

    // Why the nest's own certificate requests are failing: deployment-level,
    // once, above the domain sections (tls-certificates.md § Keeping the cert
    // alive, *The admin sees why issuance is failing*).
    for e in dns
        .as_ref()
        .map(|s| s.cert_issuance_errors.as_slice())
        .unwrap_or_default()
    {
        handles
            .dns_records_list
            .append(&build_cert_issuance_error_row(e));
    }

    // The remove-confirm dialog, painted only while the persistent machine holds
    // a domain armed (`remove_confirm_domain`; `mail-multidomain.md` § Removing a
    // local domain). A dumb render of the snapshot, rebuilt each pass like the
    // rename banner.
    if let Some(armed) = ld.as_ref().and_then(|s| s.remove_confirm_domain.as_deref()) {
        handles
            .dns_records_list
            .append(&build_remove_confirm(armed, client));
    }

    // The answer for switching a domain to managed: not before the DNS read
    // (which holds the credentials) resolved.
    let mode_answer = |domain: &str| -> Possibility {
        dns.as_ref().map_or(Possibility::once_read(false), |s| {
            s.set_mode_possibility(domain, true)
        })
    };
    let cert_answer = |domain: &str| -> Possibility {
        fauna_client_dns::affordances::cert_issue_possibility(pending_cert, domain)
    };

    match ld.as_ref() {
        Some(ld) => {
            for d in &ld.active {
                let view = dns_by_name.get(d.domain.as_str()).copied();
                let cert = cert_by_name.get(d.domain.as_str()).copied();
                let delegation = delegation_by_name.get(d.domain.as_str()).copied();
                let pending = pending_cert.filter(|p| p.domain == d.domain);
                let answers = DnsRowAnswers {
                    mode_to_managed: mode_answer(&d.domain),
                    remove: fauna_client_mail_settings::domain_forms::remove_possibility(d),
                    rename: fauna_client_mail_settings::domain_forms::rename_possibility(ld),
                    promote: fauna_client_mail_settings::domain_forms::promote_possibility(ld),
                    cert_issue: cert_answer(&d.domain),
                };
                handles.dns_records_list.append(&build_domain_section(
                    &d.domain,
                    d.is_primary,
                    active_rename.as_ref(),
                    &handles.dns_rename,
                    d.catch_all_actor_id.as_deref(),
                    d.catch_all_cleared_by_succession_at,
                    Some(d.dmarc_policy),
                    &d.role_address_overrides,
                    &actors,
                    view,
                    cert,
                    delegation,
                    pending,
                    &cred_zones,
                    answers,
                    &ui.refusal,
                    client,
                ));
            }
            if !ld.soft_deleted.is_empty() {
                handles
                    .dns_records_list
                    .append(&build_removed_section_header());
            }
            for d in &ld.soft_deleted {
                handles
                    .dns_records_list
                    .append(&build_removed_domain_row(&d.domain, client));
            }
        }
        None => {
            // Local-domains snapshot not in yet — render the DNS domains
            // read-only (no is_primary / catch-all known, so the row controls
            // the domains read decides are "still loading").
            if let Some(dns) = dns.as_ref() {
                for view in &dns.domains {
                    let cert = cert_by_name.get(view.domain.as_str()).copied();
                    let delegation = delegation_by_name.get(view.domain.as_str()).copied();
                    let pending = pending_cert.filter(|p| p.domain == view.domain);
                    let answers = DnsRowAnswers {
                        mode_to_managed: mode_answer(&view.domain),
                        remove: Possibility::once_read(false),
                        rename: Possibility::once_read(false),
                        promote: Possibility::once_read(false),
                        cert_issue: cert_answer(&view.domain),
                    };
                    handles.dns_records_list.append(&build_domain_section(
                        &view.domain,
                        false,
                        None,
                        &handles.dns_rename,
                        None,
                        None,
                        None,
                        &[],
                        &actors,
                        Some(view),
                        cert,
                        delegation,
                        pending,
                        &cred_zones,
                        answers,
                        &ui.refusal,
                        client,
                    ));
                }
            }
        }
    }

    // Repopulate the rename sheet's target picker + its parallel name→id map from
    // the active non-primary domains (the two-step rule — only existing additional
    // domains are promotion targets). Submit/promote resolve the picked name to
    // its 16-byte domain_id via `targets`. Model set before selection so an empty
    // list leaves the picker inert (submit no-ops on GTK_INVALID_LIST_POSITION).
    {
        let targets: Vec<(String, Vec<u8>)> = ld
            .as_ref()
            .map(|s| {
                s.active
                    .iter()
                    .filter(|d| !d.is_primary)
                    .map(|d| (d.domain.clone(), d.domain_id.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let names: Vec<&str> = targets.iter().map(|(n, _)| n.as_str()).collect();
        handles
            .dns_rename
            .select
            .set_model(Some(&gtk::StringList::new(&names)));
        if !names.is_empty() {
            handles.dns_rename.select.set_selected(0);
        }
        *handles.dns_rename.targets.borrow_mut() = targets;
    }

    // Rebuild the deployment-wide in-flight rename banner (empty ⟺ no active
    // rename, so `count(admin-dns-rename-banner) == 0`). A dumb render of
    // `active_rename`; the action buttons are gated on the projected `can_*` flags.
    clear_box(&handles.dns_rename.banner);
    if let Some(r) = active_rename.as_ref() {
        handles
            .dns_rename
            .banner
            .append(&build_rename_banner(r, &handles.dns_rename, client));
    }

    // Held DNS-provider credentials (managed-mode "Fauna controls DNS" store).
    // Rebuilt from the DNS snapshot's `credentials` (provider + zones + label,
    // no secrets — client-held, never on the nest). Empty when none is held or
    // the snapshot hasn't arrived (the section container stays present).
    clear_box(&handles.dns_credentials_list);
    let creds = dns
        .as_ref()
        .map(|s| s.credentials.as_slice())
        .unwrap_or_default();
    if creds.is_empty() {
        let empty = gtk::Label::new(Some(admin::dns::CREDENTIALS_EMPTY));
        empty.add_css_class("dim-label");
        empty.set_halign(gtk::Align::Start);
        empty.set_xalign(0.0);
        empty.set_wrap(true);
        handles.dns_credentials_list.append(&empty);
    } else {
        for (i, cred) in creds.iter().enumerate() {
            handles
                .dns_credentials_list
                .append(&build_credential_item(i as u32, cred, client));
        }
    }

    // Reflect the deployment master switch (`admin-dns-manage-all-toggle`):
    // active ⟺ there is ≥1 active domain and every one is effectively managed.
    // Prefer the local-domains active set (authoritative on which domains are
    // active); fall back to the DNS snapshot's own domains when it hasn't arrived.
    // The projection itself is the shared `DnsSnapshot::all_domains_managed`
    // (one source of truth across clients); here we just thread the active set in.
    // Guarded so this programmatic `set_active` doesn't re-enter `dns_set_all_managed`.
    let active_names: Option<Vec<String>> = ld
        .as_ref()
        .map(|ld| ld.active.iter().map(|d| d.domain.clone()).collect());
    let all_managed = dns
        .as_ref()
        .is_some_and(|s| s.all_domains_managed(active_names.as_deref()));
    handles.dns_manage_all_guard.set(true);
    handles.dns_manage_all_toggle.set_active(all_managed);
    handles.dns_manage_all_guard.set(false);
    // Painted for the flip a press would make (on → off is never blocked by
    // coverage; off → on needs every active domain covered).
    crate::possible::paint(
        &ui.manage_all,
        None,
        manage_all_answer(&dns, &ld, !all_managed),
    );
    // The checked-state mirror (`state` = `on`/`off`), off this same projection —
    // a click's own optimistic flip of the button is not the reading.
    crate::testid::set_test_attr(
        &handles.dns_manage_all_toggle,
        "state",
        if all_managed { "on" } else { "off" },
    );
    // (The former `admin-services` DNS toggle — a second reflective view of this
    // same master-switch state — was removed with the Services page, 2026-06-04;
    // `admin-dns-manage-all-toggle` above is now the sole control.)
}

/// The trailing "not loaded" picker option for a designation that isn't among
/// the actors fetched so far (e.g. paginated out) — full un-truncated hex, not
/// a short prefix (admin.md § 2's two-halves rule; row 603: widened from a
/// 4-byte-truncated prefix to match apple's `hexFull`).
fn actor_not_loaded_fallback_label(id: &[u8]) -> String {
    admin::actor_id_fallback_label(&fauna_core::format::hex_full(id))
}

/// Build one active-domain `admin-dns-domain` section: header (name + mode +
/// primary-badge / remove-button), the per-domain catch-all picker, the
/// served-TLS-cert health badge (`admin-dns-cert-status`, tls-certificates.md
/// § C.4), then its `admin-dns-record` rows. `is_primary` rows show
/// `admin-dns-domain-primary-badge` and a disabled remove-button (the primary
/// cannot be removed); non-primary rows get an enabled remove-button. The
/// remove-button is present on every row so its index aligns with
/// `admin-dns-domain-name` for scoped e2e clicks. `cert` is this domain's
/// served-cert status from `RefreshCertStatus` (`None` → a "checking" badge);
/// `delegation` is this domain's `_acme-challenge` CNAME renewal-delegation if
/// one is set (`Some` → render the one-time CNAME + a remove affordance; `None`
/// → offer the reveal-on-demand delegate form); `cred_zones` are the held
/// credentials' covered zones (the delegate-zone-select options).
#[allow(clippy::too_many_arguments)]
fn build_domain_section(
    domain: &str,
    is_primary: bool,
    active_rename: Option<&fauna_client_mail_settings::PrimaryDomainRenameView>,
    rename_ui: &RenameUi,
    catch_all_actor_id: Option<&[u8]>,
    catch_all_cleared_by_succession_at: Option<i64>,
    dmarc_policy: Option<fauna_client_mail_settings::local_domains::DomainDmarcPolicy>,
    role_overrides: &[fauna_client_mail_settings::local_domains::RoleAddressOverrideView],
    actors: &[(Vec<u8>, String)],
    view: Option<&fauna_client_dns::DomainView>,
    cert: Option<&fauna_client_dns::CertStatusRow>,
    delegation: Option<&fauna_client_dns::DelegationView>,
    pending: Option<&fauna_client_dns::PendingCertIssue>,
    cred_zones: &[String],
    answers: DnsRowAnswers,
    refusal: &DnsRefusal,
    client: &Rc<FaunaClient>,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    crate::testid::set_test_id(&row, ids::ADMIN_DNS_DOMAIN);

    let section = gtk::Box::new(gtk::Orientation::Vertical, 0);
    section.set_margin_top(8);
    section.set_margin_bottom(8);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.set_margin_start(12);
    header.set_margin_end(12);
    header.set_margin_bottom(4);

    let name = gtk::Label::new(Some(domain));
    name.add_css_class("title-4");
    name.set_halign(gtk::Align::Start);
    name.set_hexpand(true);
    name.set_xalign(0.0);
    crate::testid::set_test_id(&name, ids::ADMIN_DNS_DOMAIN_NAME);
    header.append(&name);

    // Per-domain Fauna-managed / manual toggle (dns-management.md § The two
    // modes). Active ⟺ the shared machine's effective-mode projection is
    // "managed" (opted-in ∧ a held credential covers the domain). Toggling on
    // dispatches SetMode (then an initial Publish) via `dns_set_mode`; opting in
    // without a covering credential is rejected (InvalidState → error-message)
    // and the next render snaps the toggle back to inactive. `set_active` runs
    // before `connect_toggled` so the initial state never spuriously dispatches.
    // A labelled `ToggleButton` whose label *is* the mode text ("Managed"/
    // "Manual") — not a bare Switch — to match web's labelled
    // `admin-dns-domain-mode` button (the uniform cross-app shape) and the
    // `get_text(admin-dns-domain-mode)` → mode-label e2e contract.
    let is_managed = view.is_some_and(fauna_client_dns::DomainView::is_managed);
    let mode = gtk::ToggleButton::with_label(if is_managed {
        admin::dns::MODE_MANAGED
    } else {
        admin::dns::MODE_MANUAL
    });
    mode.set_active(is_managed);
    mode.set_halign(gtk::Align::End);
    crate::testid::set_test_id(&mode, ids::ADMIN_DNS_DOMAIN_MODE);
    // Painted for the switch a press would make: back to manual is always
    // possible; to managed needs a held credential covering the domain
    // (`DnsSnapshot::set_mode_possibility`), the add-credential step being
    // what unblocks it.
    crate::possible::paint(
        &mode,
        None,
        if is_managed {
            Possibility::Possible
        } else {
            answers.mode_to_managed.clone()
        },
    );
    {
        let client = Rc::clone(client);
        let domain = domain.to_string();
        let refusal = refusal.clone();
        let to_managed = answers.mode_to_managed.clone();
        let snapping = Rc::new(std::cell::Cell::new(false));
        mode.connect_toggled(move |btn| {
            if snapping.get() {
                return;
            }
            let managed = btn.is_active();
            if managed && refusal.refuse(&to_managed) {
                snapping.set(true);
                btn.set_active(false);
                snapping.set(false);
                return;
            }
            refusal.clear();
            client.dns_set_mode(domain.clone(), managed);
        });
    }
    header.append(&mode);

    // Per-domain auto-renew checkbox (`admin-dns-domain-auto-renew`,
    // tls-certificates.md § C.3). Shown ONLY for managed/delegated rows — the only
    // kind a synced client can auto-issue; a manual-non-delegated domain can never
    // auto-renew, so the control is absent there (its `auto_renew` is always
    // false). Default-on: a fresh managed/delegated domain renders checked with no
    // admin action. Toggling dispatches `SetAutoRenew` (config-only). `set_active`
    // runs before `connect_toggled` so the initial state never spuriously
    // dispatches. A `state` test-attr mirrors the checked state for the e2e (the
    // label is the constant "Auto-renew", so it can't carry the state).
    if is_managed || delegation.is_some() {
        let on = view.is_some_and(|v| v.auto_renew);
        let auto_renew = gtk::CheckButton::with_label(admin::dns::cert::AUTO_RENEW);
        auto_renew.set_active(on);
        auto_renew.set_halign(gtk::Align::End);
        crate::testid::set_test_id(&auto_renew, ids::ADMIN_DNS_DOMAIN_AUTO_RENEW);
        crate::testid::set_test_attr(&auto_renew, "state", if on { "on" } else { "off" });
        {
            let client = Rc::clone(client);
            let domain = domain.to_string();
            auto_renew.connect_toggled(move |btn| {
                client.dns_set_auto_renew(domain.clone(), btn.is_active());
            });
        }
        header.append(&auto_renew);
    }

    if is_primary {
        let badge = gtk::Label::new(Some(admin::dns::PRIMARY_BADGE));
        badge.add_css_class("dim-label");
        badge.add_css_class("caption");
        crate::testid::set_test_id(&badge, ids::ADMIN_DNS_DOMAIN_PRIMARY_BADGE);
        header.append(&badge);
    }

    let remove_btn = gtk::Button::with_label(admin::dns::REMOVE);
    remove_btn.add_css_class("destructive-action");
    // Disabled on the primary (renamed away, never removed) with its reason;
    // present on every row so the e2e index aligns with admin-dns-domain-name.
    crate::testid::set_test_id(&remove_btn, ids::ADMIN_DNS_DOMAIN_REMOVE_BUTTON);
    crate::possible::paint(&remove_btn, None, answers.remove.clone());
    // The press only opens the shared confirm (synchronous, no nest); the
    // dialog's confirm — `build_remove_confirm` — is the act that removes.
    {
        let client = Rc::clone(client);
        let domain = domain.to_string();
        let refusal = refusal.clone();
        let answer = answers.remove.clone();
        remove_btn.connect_clicked(move |_| {
            if refusal.refuse(&answer) {
                return;
            }
            refusal.clear();
            client.arm_remove_local_domain(domain.clone());
        });
    }
    header.append(&remove_btn);

    // Primary-domain-rename affordances (mail-primary-domain-rename.md § UX
    // surface). On the PRIMARY row: "Rename primary domain" (disabled with its
    // reason until a non-primary domain exists — the two-step rule — or while a
    // rename already runs) + a read-only in-flight state label during a rename.
    // On each NON-PRIMARY active row: "Promote to primary" (a shortcut
    // pre-targeting this domain; disabled while a rename is already in flight).
    // Both are painted from the shared answers and open the shared sheet (built
    // once; `render_admin_dns` keeps its target picker current).
    if is_primary {
        let rename_btn = gtk::Button::with_label(admin::dns::rename::BUTTON);
        crate::testid::set_test_id(&rename_btn, ids::ADMIN_DNS_DOMAIN_RENAME_BUTTON);
        crate::possible::paint(&rename_btn, None, answers.rename.clone());
        {
            let rename_ui = rename_ui.clone();
            let refusal = refusal.clone();
            let answer = answers.rename.clone();
            rename_btn.connect_clicked(move |_| {
                if refusal.refuse(&answer) {
                    return;
                }
                refusal.clear();
                // Opened from the primary row — no pre-target; the picker keeps
                // its first option (`render_admin_dns` selects index 0). Clear any
                // stale grace override so it defaults to the nest's grace (web
                // resets `renameGraceDays` on open).
                rename_ui.grace_input.set_text("");
                rename_ui.sheet.set_visible(true);
            });
        }
        header.append(&rename_btn);

        if let Some(r) = active_rename {
            let state = gtk::Label::new(Some(&format!(
                "{} {} ({})",
                admin::dns::rename::RENAMING_TO,
                r.new_primary_domain,
                r.state
            )));
            state.add_css_class("dim-label");
            state.add_css_class("caption");
            crate::testid::set_test_id(&state, ids::ADMIN_DNS_DOMAIN_RENAME_STATE);
            header.append(&state);
        }
    } else {
        let promote_btn = gtk::Button::with_label(admin::dns::rename::PROMOTE);
        crate::testid::set_test_id(&promote_btn, ids::ADMIN_DNS_DOMAIN_PROMOTE_BUTTON);
        crate::possible::paint(&promote_btn, None, answers.promote.clone());
        {
            let rename_ui = rename_ui.clone();
            let domain = domain.to_string();
            let refusal = refusal.clone();
            let answer = answers.promote.clone();
            promote_btn.connect_clicked(move |_| {
                if refusal.refuse(&answer) {
                    return;
                }
                refusal.clear();
                // Pre-target this row's domain: find it in the picker's parallel
                // targets and select that index, then reveal the sheet.
                if let Some(i) = rename_ui
                    .targets
                    .borrow()
                    .iter()
                    .position(|(name, _)| *name == domain)
                {
                    rename_ui.select.set_selected(i as u32);
                }
                rename_ui.grace_input.set_text("");
                rename_ui.sheet.set_visible(true);
            });
        }
        header.append(&promote_btn);
    }

    section.append(&header);

    // Per-domain catch-all actor picker (`admin-dns-domain-catch-all-select`;
    // mail-aliases.md § Kind 4, mail-multidomain.md § Per-domain catch-all). A
    // 1-per-domain setting: "None" clears, any actor designates. Rebuilt fresh
    // each render with the initial selection set BEFORE the handler is connected,
    // so the initial `set_selected` never spuriously dispatches.
    let catch_all_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    catch_all_row.set_margin_start(12);
    catch_all_row.set_margin_end(12);
    catch_all_row.set_margin_bottom(4);

    let ca_label = gtk::Label::new(Some(admin::dns::CATCH_ALL_LABEL));
    ca_label.add_css_class("dim-label");
    ca_label.set_halign(gtk::Align::Start);
    catch_all_row.append(&ca_label);

    // Model index 0 = "None" (clear); index i>0 = `actors[i-1]`. `ids` is the
    // parallel actor-id map (`None` at 0). If the current designation isn't among
    // the loaded actors (e.g. paginated out), a trailing entry keeps it visible +
    // selected rather than silently clearing it.
    let mut labels: Vec<String> = Vec::with_capacity(actors.len() + 1);
    let mut ids: Vec<Option<Vec<u8>>> = Vec::with_capacity(actors.len() + 1);
    labels.push(admin::dns::CATCH_ALL_NONE.to_string());
    ids.push(None);
    for (id, label) in actors {
        labels.push(label.clone());
        ids.push(Some(id.clone()));
    }
    let mut selected: u32 = 0;
    if let Some(current) = catch_all_actor_id {
        match actors.iter().position(|(id, _)| id.as_slice() == current) {
            Some(i) => selected = (i + 1) as u32,
            None => {
                labels.push(actor_not_loaded_fallback_label(current));
                ids.push(Some(current.to_vec()));
                selected = (labels.len() - 1) as u32;
            }
        }
    }

    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let picker = gtk::DropDown::from_strings(&label_refs);
    picker.add_css_class("flat");
    picker.set_selected(selected);
    crate::testid::set_test_id(&picker, ids::ADMIN_DNS_DOMAIN_CATCH_ALL_SELECT);
    // tui's `admin::Action::SelectDnsCatchAll`.
    crate::offline_gate::declare_wire_kind(&picker, "fauna.bridges.set_catch_all_actor");
    {
        let client = Rc::clone(client);
        let domain = domain.to_string();
        picker.connect_selected_notify(move |d| {
            let idx = d.selected() as usize;
            if let Some(actor_id) = ids.get(idx).cloned() {
                client.set_catch_all_actor(domain.clone(), actor_id);
            }
        });
    }
    catch_all_row.append(&picker);
    section.append(&catch_all_row);

    // The domain's published DMARC policy (`admin-dns-domain-dmarc-policy-select`;
    // dmarc-reporting.md § Multi-domain deployments) — a raw-value picker over the
    // shared catalog: the RFC 7489 tag is the select's value (the driver
    // contract), the localized option text only paints. `reject`, the default,
    // clears the override. Absent on the DNS-fallback rows (no local-domains
    // snapshot yet). tui's `admin::Action::SelectDnsDmarcPolicy`.
    if let Some(current) = dmarc_policy {
        use fauna_client_mail_settings::local_domains::{DomainDmarcPolicy, dmarc_policy_options};
        let dmarc_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        dmarc_row.set_margin_start(12);
        dmarc_row.set_margin_end(12);
        dmarc_row.set_margin_bottom(4);

        let dmarc_label = gtk::Label::new(Some(admin::dns::DMARC_POLICY_LABEL));
        dmarc_label.add_css_class("dim-label");
        dmarc_label.set_halign(gtk::Align::Start);
        dmarc_row.append(&dmarc_label);

        let values: Vec<String> = dmarc_policy_options()
            .into_iter()
            .map(|o| o.value)
            .collect();
        let dmarc_dd = crate::wire_kind_dropdown::WireKindDropdown::build(
            values,
            ids::ADMIN_DNS_DOMAIN_DMARC_POLICY_SELECT,
            |tag| match DomainDmarcPolicy::from_tag(tag) {
                Some(p) => p.label().resolve(crate::i18n::strings::lookup),
                None => tag.to_string(),
            },
        );
        dmarc_dd.dd.add_css_class("flat");
        // Initial selection BEFORE the handler connects, so it never dispatches.
        dmarc_dd.select_kind(current.as_tag());
        crate::offline_gate::declare_wire_kind(
            &dmarc_dd.dd,
            "fauna.bridges.update_local_domain_config",
        );
        {
            let client = Rc::clone(client);
            let domain = domain.to_string();
            // Catalog order == `DomainDmarcPolicy::ORDER`, so the index maps to the
            // policy without capturing the dropdown (no widget reference cycle).
            dmarc_dd.dd.connect_selected_notify(move |d| {
                if let Some(p) = DomainDmarcPolicy::ORDER.get(d.selected() as usize).copied()
                    && p != current
                {
                    client.set_dmarc_policy(domain.clone(), p);
                }
            });
        }
        dmarc_row.append(&dmarc_dd.dd);
        section.append(&dmarc_row);
    }

    // Present only when a SUCCESSION (not an admin) last cleared this domain's
    // catch-all — tells the admin why the picker above reads "none"
    // and that unmatched mail is now bouncing; re-designating via that same
    // picker is the fix. Same read-only-explainer idiom as the rename-state
    // label (`ADMIN_DNS_DOMAIN_RENAME_STATE` above).
    if catch_all_cleared_by_succession_at.is_some() {
        let cleared_state = gtk::Label::new(Some(admin::dns::CATCH_ALL_CLEARED_BY_SUCCESSION));
        cleared_state.add_css_class("dim-label");
        cleared_state.add_css_class("caption");
        cleared_state.set_halign(gtk::Align::Start);
        cleared_state.set_margin_start(12);
        cleared_state.set_margin_end(12);
        cleared_state.set_margin_bottom(4);
        cleared_state.set_wrap(true);
        crate::testid::set_test_id(
            &cleared_state,
            ids::ADMIN_DNS_DOMAIN_CATCH_ALL_CLEARED_STATE,
        );
        section.append(&cleared_state);
    }

    // Per-domain role-address override pickers
    // (`admin-dns-domain-role-address-<role>-select`; mail-multidomain.md
    // § Per-domain role-address routing). One actor dropdown per overridable
    // RFC 2142 / RFC 5321 §4.5.1 role (postmaster/abuse/noc/security): index 0 =
    // "Admin (default)" clears the override (the role falls back to the deployment
    // admin); any actor designates. The same per-row dropdown shape as catch-all,
    // ×4 — the nest atomic-merges so each role is independent. Rebuilt fresh each
    // render with the initial selection set BEFORE the handler connects, so the
    // initial `set_selected` never spuriously dispatches.
    use fauna_client_mail_settings::local_domains::RoleAddressKind;
    let role_header = gtk::Label::new(Some(admin::dns::ROLE_ADDRESS_LABEL));
    role_header.add_css_class("dim-label");
    role_header.set_halign(gtk::Align::Start);
    role_header.set_margin_start(12);
    role_header.set_margin_end(12);
    role_header.set_margin_bottom(2);
    section.append(&role_header);

    for role in RoleAddressKind::ALL {
        let role_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        role_row.set_margin_start(24);
        role_row.set_margin_end(12);
        role_row.set_margin_bottom(4);

        let ra_label = gtk::Label::new(Some(&format!("{}@", role.as_storage_key())));
        ra_label.add_css_class("dim-label");
        ra_label.set_halign(gtk::Align::Start);
        role_row.append(&ra_label);

        let current = role_overrides
            .iter()
            .find(|o| o.role == role)
            .map(|o| o.actor_id.as_slice());

        // Model index 0 = "Admin (default)" (clear → admin); index i>0 =
        // `actors[i-1]`. A current designation not among the loaded actors (e.g.
        // paginated out) gets a trailing entry so it stays visible + selected.
        let mut labels: Vec<String> = Vec::with_capacity(actors.len() + 1);
        let mut ids: Vec<Option<Vec<u8>>> = Vec::with_capacity(actors.len() + 1);
        labels.push(admin::dns::ROLE_ADDRESS_ADMIN_DEFAULT.to_string());
        ids.push(None);
        for (id, label) in actors {
            labels.push(label.clone());
            ids.push(Some(id.clone()));
        }
        let mut selected: u32 = 0;
        if let Some(cur) = current {
            match actors.iter().position(|(id, _)| id.as_slice() == cur) {
                Some(i) => selected = (i + 1) as u32,
                None => {
                    labels.push(actor_not_loaded_fallback_label(cur));
                    ids.push(Some(cur.to_vec()));
                    selected = (labels.len() - 1) as u32;
                }
            }
        }

        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let picker = gtk::DropDown::from_strings(&label_refs);
        picker.add_css_class("flat");
        picker.set_selected(selected);
        crate::testid::set_test_id(
            &picker,
            &format!(
                "admin-dns-domain-role-address-{}-select",
                role.as_storage_key()
            ),
        );
        // tui's `admin::Action::SelectDnsRoleAddress`.
        crate::offline_gate::declare_wire_kind(&picker, "fauna.bridges.set_role_address");
        {
            let client = Rc::clone(client);
            let domain = domain.to_string();
            picker.connect_selected_notify(move |d| {
                let idx = d.selected() as usize;
                if let Some(actor_id) = ids.get(idx).cloned() {
                    client.set_role_address(domain.clone(), role, actor_id);
                }
            });
        }
        role_row.append(&picker);
        section.append(&role_row);
    }

    // Per-domain served-TLS-cert health badge (`admin-dns-cert-status`,
    // tls-certificates.md § C.4): the nest-computed state of the cert the
    // listener actually serves for this domain, sitting just above the
    // per-record red/green checks. A pure read — the same badge renders on
    // every app (web included). `cert` is `None` until `RefreshCertStatus`
    // returns, rendering a "checking" placeholder.
    let cert_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    cert_row.set_margin_start(12);
    cert_row.set_margin_end(12);
    cert_row.set_margin_bottom(4);
    let cert_badge = gtk::Label::new(Some(&cert_status_text(cert)));
    cert_badge.add_css_class("caption");
    cert_badge.add_css_class(cert_status_css(cert));
    cert_badge.set_halign(gtk::Align::Start);
    cert_badge.set_xalign(0.0);
    cert_badge.set_wrap(true);
    crate::testid::set_test_id(&cert_badge, ids::ADMIN_DNS_CERT_STATUS);
    cert_row.append(&cert_badge);
    section.append(&cert_row);

    // Per-domain cert *issuance* (tls-certificates.md § B tier 2/3): the
    // get/renew button (single `IssueCert` for managed/delegated, two-phase
    // `BeginManualIssueCert` for a manual domain) plus, while a manual order is
    // pending, the `_acme-challenge` paste surface + complete/cancel. Native-only.
    let single_issue =
        view.is_some_and(fauna_client_dns::DomainView::is_managed) || delegation.is_some();
    build_cert_issuance(
        &section,
        domain,
        single_issue,
        pending,
        answers.cert_issue,
        refusal,
        client,
    );

    // `_acme-challenge` CNAME renewal-delegation (tls-certificates.md § B tier 3,
    // S6b). When a delegation exists, show the one-time CNAME (the same
    // `admin-dns-record` shape every record uses) + a "renewals automated" label
    // + a remove affordance. Otherwise offer a reveal-on-demand delegate form:
    // pick a controlled zone (from the held credentials' zones) the domain's
    // `_acme-challenge` renewals re-home to. Config-only — renders on web too.
    build_cert_delegation(&section, domain, delegation, cred_zones, client);

    if let Some(view) = view {
        for record in &view.records {
            section.append(&build_dns_record_card(record));
        }
    }

    row.set_child(Some(&section));
    row
}

/// One `admin-dns-cert-issuance-error` row: the failing order's line, worded by
/// `fauna_client_dns::cert_issuance_error_text` (the one shared formatter) and
/// painted as plain label text — the CA's text is untrusted, never markup.
fn build_cert_issuance_error_row(e: &fauna_client_dns::CertIssuanceErrorRow) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);
    let label = gtk::Label::new(Some(&fauna_client_dns::cert_issuance_error_text(e)));
    label.add_css_class("caption");
    label.add_css_class("warning");
    label.set_halign(gtk::Align::Start);
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_margin_start(12);
    label.set_margin_end(12);
    label.set_margin_top(8);
    label.set_margin_bottom(4);
    crate::testid::set_test_id(&label, ids::ADMIN_DNS_CERT_ISSUANCE_ERROR);
    row.set_child(Some(&label));
    row
}

/// The per-domain served-cert health badge text (`admin-dns-cert-status`,
/// tls-certificates.md § C.4). Owned by `fauna_client_dns::cert_status_text`
/// — see its doc comment for the shared decision + text-assembly split.
use fauna_client_dns::cert_status_text;

/// The libadwaita CSS class colouring the cert-status badge: success (trusted),
/// warning (expiring / on-floor — non-fatal, native apps keep working), or a
/// dim placeholder while the status is still loading.
fn cert_status_css(cert: Option<&fauna_client_dns::CertStatusRow>) -> &'static str {
    use fauna_client_dns::CertHealthState;
    match cert.map(|c| c.state) {
        Some(CertHealthState::ValidTrusted) => "success",
        Some(CertHealthState::Expiring) | Some(CertHealthState::OnFloorRenewNeeded) => "warning",
        None => "dim-label",
    }
}

/// Render the per-domain TLS-cert **issuance** affordances (tls-certificates.md
/// § B tier 2/3). Always shows `admin-dns-cert-issue-button` (get/renew):
/// - `single_issue` (managed or CNAME-delegated) → `dns_issue_cert` runs a single
///   client-driven DNS-01 order (auto-publish + finalize + seal to the nest).
/// - otherwise (manual, no covering credential, undelegated) → `dns_begin_manual_issue`
///   opens the order and surfaces the `_acme-challenge` TXT(s) to paste.
///
/// When a manual order is pending **for this domain** (`pending = Some`), the
/// issue-button is disabled (one order at a time) and the paste surface renders:
/// the challenge TXT row(s) via the shared `admin-dns-record` card, then
/// `admin-dns-cert-complete-button` (`CompleteManualIssueCert`, once the admin has
/// pasted + the record is live) and `admin-dns-cert-cancel-button`
/// (`CancelManualIssueCert`). Native-only — on web these buttons render disabled
/// (the order core is not WASM-safe); linux is native, so they are enabled here.
fn build_cert_issuance(
    section: &gtk::Box,
    domain: &str,
    single_issue: bool,
    pending: Option<&fauna_client_dns::PendingCertIssue>,
    answer: Possibility,
    refusal: &DnsRefusal,
    client: &Rc<FaunaClient>,
) {
    let issue_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    issue_row.set_margin_start(12);
    issue_row.set_margin_end(12);
    issue_row.set_margin_bottom(4);

    let issue_btn = gtk::Button::with_label(admin::dns::cert::ISSUE);
    issue_btn.add_css_class("flat");
    issue_btn.set_halign(gtk::Align::Start);
    crate::testid::set_test_id(&issue_btn, ids::ADMIN_DNS_CERT_ISSUE_BUTTON);
    // One order at a time: while this domain's manual order is pending, the
    // get/renew button is disabled with its reason (the admin completes or
    // cancels the open order first) — `cert_issue_possibility`.
    crate::possible::paint(&issue_btn, None, answer.clone());
    // A composite control (tui's `admin::Action::IssueDnsCert { single_issue }`):
    // the managed/delegated leg runs the whole DNS-01 order and delivers the
    // cert (`fauna.tls.publish_cert`, OnlineOnly); the manual leg only opens
    // the CA order and stashes a breadcrumb — no nest call but the config
    // read/write that follows (`fauna.account.state.put`, OfflineSafe — left
    // undeclared, per rule: declare the leg that BINDS, and only when it is
    // genuinely OnlineOnly). `single_issue` is fixed per this card's render.
    if single_issue {
        crate::offline_gate::declare_wire_kind(&issue_btn, "fauna.tls.publish_cert");
    }
    {
        let client = Rc::clone(client);
        let domain = domain.to_string();
        let refusal = refusal.clone();
        issue_btn.connect_clicked(move |_| {
            if refusal.refuse(&answer) {
                return;
            }
            refusal.clear();
            if single_issue {
                client.dns_issue_cert(domain.clone());
            } else {
                client.dns_begin_manual_issue(domain.clone());
            }
        });
    }
    issue_row.append(&issue_btn);
    section.append(&issue_row);

    // Manual paste surface — only while an order for this domain awaits the admin.
    let Some(pc) = pending.filter(|p| p.domain == domain) else {
        return;
    };

    let instr = gtk::Label::new(Some(admin::dns::cert::PASTE_INSTRUCTIONS));
    instr.add_css_class("caption");
    instr.add_css_class("dim-label");
    instr.set_halign(gtk::Align::Start);
    instr.set_xalign(0.0);
    instr.set_wrap(true);
    instr.set_margin_start(12);
    instr.set_margin_end(12);
    section.append(&instr);

    // The transient `_acme-challenge` TXT(s) to paste — the same `admin-dns-record`
    // card every record uses (one record type, one path).
    for challenge in &pc.challenges {
        section.append(&build_dns_record_card(challenge));
    }

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_margin_start(12);
    actions.set_margin_end(12);
    actions.set_margin_bottom(4);

    let complete = gtk::Button::with_label(admin::dns::cert::ISSUE_COMPLETE);
    complete.add_css_class("suggested-action");
    crate::testid::set_test_id(&complete, ids::ADMIN_DNS_CERT_COMPLETE_BUTTON);
    // The manual path's phase 2 — tui's `admin::Action::CompleteDnsManualIssue`
    // — delivers the cert exactly as the managed/delegated leg does.
    crate::offline_gate::declare_wire_kind(&complete, "fauna.tls.publish_cert");
    {
        let client = Rc::clone(client);
        complete.connect_clicked(move |_| client.dns_complete_manual_issue());
    }
    actions.append(&complete);

    let cancel = gtk::Button::with_label(admin::dns::cert::ISSUE_CANCEL);
    cancel.add_css_class("flat");
    crate::testid::set_test_id(&cancel, ids::ADMIN_DNS_CERT_CANCEL_BUTTON);
    {
        let client = Rc::clone(client);
        cancel.connect_clicked(move |_| client.dns_cancel_manual_issue());
    }
    actions.append(&cancel);

    section.append(&actions);
}

/// Render the `_acme-challenge` CNAME renewal-delegation affordance for one domain
/// section (tls-certificates.md § B tier 3, S6b). Two states:
/// - **Delegated** (`delegation = Some`): a "renewals automated" label + the
///   one-time CNAME (the same `admin-dns-record` shape every record uses) +
///   `admin-dns-cert-remove-delegation-button` (→ `RemoveDelegation`).
/// - **Not delegated** (`None`): `admin-dns-cert-delegate-button` revealing an
///   inline form — `admin-dns-cert-delegate-zone-select` (the held credentials'
///   zones) + `-submit-button` (→ `DelegateRenewal{domain, zone}`) +
///   `-cancel-button`. Disabled when no held credential covers any zone (nothing
///   to delegate to). Config-only — renders on every app incl web.
fn build_cert_delegation(
    section: &gtk::Box,
    domain: &str,
    delegation: Option<&fauna_client_dns::DelegationView>,
    cred_zones: &[String],
    client: &Rc<FaunaClient>,
) {
    if let Some(d) = delegation {
        let lbl_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        lbl_row.set_margin_start(12);
        lbl_row.set_margin_end(12);
        let lbl = gtk::Label::new(Some(admin::dns::cert::RENEWALS_AUTOMATED));
        lbl.add_css_class("caption");
        lbl.add_css_class("success");
        lbl.set_halign(gtk::Align::Start);
        lbl.set_hexpand(true);
        lbl.set_xalign(0.0);
        lbl_row.append(&lbl);

        let remove = gtk::Button::with_label(admin::dns::cert::REMOVE_DELEGATION);
        remove.add_css_class("flat");
        crate::testid::set_test_id(&remove, ids::ADMIN_DNS_CERT_REMOVE_DELEGATION_BUTTON);
        {
            let client = Rc::clone(client);
            let domain = domain.to_string();
            remove.connect_clicked(move |_| client.dns_remove_delegation(domain.clone()));
        }
        lbl_row.append(&remove);
        section.append(&lbl_row);

        // The one-time CNAME the admin sets once at their registrar.
        section.append(&build_dns_record_card(&d.cname));
        return;
    }

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_start(12);
    row.set_margin_end(12);

    let delegate_btn = gtk::Button::with_label(admin::dns::cert::DELEGATE);
    delegate_btn.add_css_class("flat");
    crate::testid::set_test_id(&delegate_btn, ids::ADMIN_DNS_CERT_DELEGATE_BUTTON);
    row.append(&delegate_btn);

    // Inline form, hidden until the delegate button is clicked.
    let form = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    form.set_visible(false);

    let zone_label = gtk::Label::new(Some(admin::dns::cert::DELEGATE_ZONE_LABEL));
    zone_label.add_css_class("dim-label");
    form.append(&zone_label);

    let zone_refs: Vec<&str> = cred_zones.iter().map(String::as_str).collect();
    let zone_select = gtk::DropDown::from_strings(&zone_refs);
    crate::testid::set_test_id(&zone_select, ids::ADMIN_DNS_CERT_DELEGATE_ZONE_SELECT);
    form.append(&zone_select);

    let submit = gtk::Button::with_label(admin::dns::cert::DELEGATE_SUBMIT);
    submit.add_css_class("suggested-action");
    crate::testid::set_test_id(&submit, ids::ADMIN_DNS_CERT_DELEGATE_SUBMIT_BUTTON);
    form.append(&submit);

    let cancel = gtk::Button::with_label(admin::dns::cert::DELEGATE_CANCEL);
    crate::testid::set_test_id(&cancel, ids::ADMIN_DNS_CERT_DELEGATE_CANCEL_BUTTON);
    form.append(&cancel);

    row.append(&form);

    // The shared answer: blocked until a held credential covers a zone to
    // delegate to (`dns-management.md` § Errors & edge cases), its reason on
    // the button's tooltip; the click asks it again.
    let delegate = fauna_client_dns::affordances::delegate_possibility(cred_zones);
    let blocked = !delegate.is_possible();
    crate::possible::paint(&delegate_btn, None, delegate);
    if !blocked {
        {
            let form = form.clone();
            delegate_btn.connect_clicked(move |b| {
                if !crate::possible::painted_possible(b) {
                    return;
                }
                b.set_visible(false);
                form.set_visible(true);
            });
        }
        {
            let form = form.clone();
            let delegate_btn = delegate_btn.clone();
            cancel.connect_clicked(move |_| {
                form.set_visible(false);
                delegate_btn.set_visible(true);
            });
        }
        {
            let client = Rc::clone(client);
            let domain = domain.to_string();
            let cred_zones = cred_zones.to_vec();
            // The submit paints from the shared form answer over the picked
            // zone, repaints on every pick, and asks it again at the press.
            crate::possible::paint(
                &submit,
                None,
                delegate_submit_answer(&cred_zones, &zone_select),
            );
            {
                let submit = submit.clone();
                let cred_zones = cred_zones.clone();
                zone_select.connect_selected_notify(move |dd| {
                    crate::possible::paint(&submit, None, delegate_submit_answer(&cred_zones, dd));
                });
            }
            submit.connect_clicked(move |_| {
                if !delegate_submit_answer(&cred_zones, &zone_select).is_possible() {
                    return;
                }
                if let Some(zone) = picked_zone(&cred_zones, &zone_select) {
                    client.dns_delegate_renewal(domain.clone(), zone);
                }
            });
        }
    }

    section.append(&row);
}

/// The zone the delegate form's dropdown has picked, `None` with no pick.
fn picked_zone(cred_zones: &[String], zone_select: &gtk::DropDown) -> Option<String> {
    cred_zones.get(zone_select.selected() as usize).cloned()
}

/// `admin-dns-cert-delegate-submit-button`'s answer: the shared
/// `delegate_submit_possibility` over the held credentials' zones and the
/// picked one — blocked until the pick is a held credential's zone.
fn delegate_submit_answer(cred_zones: &[String], zone_select: &gtk::DropDown) -> Possibility {
    fauna_client_dns::affordances::delegate_submit_possibility(
        cred_zones,
        picked_zone(cred_zones, zone_select)
            .as_deref()
            .unwrap_or(""),
    )
}

/// Build one soft-deleted `admin-dns-removed-domain` row: the domain name + a
/// restore button (re-add within 30 days). No DNS records are shown for removed
/// domains.
fn build_removed_domain_row(domain: &str, client: &Rc<FaunaClient>) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    crate::testid::set_test_id(&row, ids::ADMIN_DNS_REMOVED_DOMAIN);

    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    inner.set_margin_start(12);
    inner.set_margin_end(12);
    inner.set_margin_top(8);
    inner.set_margin_bottom(8);

    let name = gtk::Label::new(Some(domain));
    name.add_css_class("dim-label");
    name.set_halign(gtk::Align::Start);
    name.set_hexpand(true);
    name.set_xalign(0.0);
    crate::testid::set_test_id(&name, ids::ADMIN_DNS_REMOVED_DOMAIN_NAME);
    inner.append(&name);

    let restore_btn = gtk::Button::with_label(admin::dns::RESTORE);
    crate::testid::set_test_id(&restore_btn, ids::ADMIN_DNS_REMOVED_DOMAIN_RESTORE_BUTTON);
    // tui's `admin::Action::RestoreDnsDomain`.
    crate::offline_gate::declare_wire_kind(&restore_btn, "fauna.bridges.restore_local_domain");
    {
        let client = Rc::clone(client);
        let domain = domain.to_string();
        restore_btn.connect_clicked(move |_| client.restore_local_domain(domain.clone()));
    }
    inner.append(&restore_btn);

    row.set_child(Some(&inner));
    row
}

/// A non-selectable header row introducing the soft-deleted
/// `admin-dns-removed-domain` group: `admin.dns.removed_title` heading +
/// `admin.dns.removed_desc` subtitle. The other 5 clients render this section
/// heading + description above the restorable rows (web admin/dns/+page.svelte
/// `{#if removed.length > 0}`); appended only when at least one domain is
/// soft-deleted. Decorative — no test id.
/// The admin-dns remove-confirm dialog for the armed `domain`
/// (`admin-dns-domain-remove-confirm-modal`): the shared
/// `remove_confirm_title` naming the domain, a cancel
/// (`admin-dns-domain-remove-cancel-button`) and the confirm
/// (`admin-dns-domain-remove-confirm-button`) that alone removes it.
fn build_remove_confirm(domain: &str, client: &Rc<FaunaClient>) -> gtk::Box {
    let modal = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    crate::testid::set_test_id(&modal, ids::ADMIN_DNS_DOMAIN_REMOVE_CONFIRM_MODAL);

    let title = gtk::Label::new(Some(
        &fauna_client_mail_settings::local_domains::remove_confirm_title(domain.to_string())
            .resolve(crate::i18n::strings::lookup),
    ));
    title.set_halign(gtk::Align::Start);
    title.set_wrap(true);
    title.add_css_class("heading");
    modal.append(&title);

    let body = gtk::Label::new(Some(
        &fauna_client_mail_settings::local_domains::remove_confirm_body(domain.to_string())
            .resolve(crate::i18n::strings::lookup),
    ));
    body.set_halign(gtk::Align::Start);
    body.set_wrap(true);
    body.set_xalign(0.0);
    modal.append(&body);

    let buttons = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::End)
        .build();
    let cancel = gtk::Button::with_label(common::CANCEL);
    crate::testid::set_test_id(&cancel, ids::ADMIN_DNS_DOMAIN_REMOVE_CANCEL_BUTTON);
    {
        let client = Rc::clone(client);
        cancel.connect_clicked(move |_| client.cancel_remove_local_domain());
    }
    let confirm = gtk::Button::with_label(admin::dns::REMOVE_CONFIRM);
    confirm.add_css_class("destructive-action");
    crate::testid::set_test_id(&confirm, ids::ADMIN_DNS_DOMAIN_REMOVE_CONFIRM_BUTTON);
    // tui's `admin::Action::ConfirmDnsRemoveDomain`.
    crate::offline_gate::declare_wire_kind(&confirm, "fauna.bridges.remove_local_domain");
    {
        let client = Rc::clone(client);
        confirm.connect_clicked(move |_| client.confirm_remove_local_domain());
    }
    buttons.append(&cancel);
    buttons.append(&confirm);
    modal.append(&buttons);
    modal
}

fn build_removed_section_header() -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);

    let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
    inner.set_margin_start(12);
    inner.set_margin_end(12);
    inner.set_margin_top(12);
    inner.set_margin_bottom(4);

    let title = gtk::Label::new(Some(admin::dns::REMOVED_TITLE));
    title.add_css_class("title-4");
    title.set_halign(gtk::Align::Start);
    title.set_xalign(0.0);
    inner.append(&title);

    let desc = gtk::Label::new(Some(admin::dns::REMOVED_DESC));
    desc.add_css_class("dim-label");
    desc.set_halign(gtk::Align::Start);
    desc.set_xalign(0.0);
    inner.append(&desc);

    row.set_child(Some(&inner));
    row
}

/// Build one `admin-dns-record` card from a record row: name / type / value +
/// a red/green verify status + a copy button.
fn build_dns_record_card(record: &fauna_client_dns::DnsRecordRow) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.set_margin_top(4);
    card.set_margin_bottom(4);
    crate::testid::set_test_id(&card, ids::ADMIN_DNS_RECORD);

    card.append(&dns_field_row(
        admin::dns::FIELD_NAME,
        &record.name,
        "admin-dns-record-name",
        true,
    ));
    card.append(&dns_field_row(
        admin::dns::FIELD_TYPE,
        &record.record_type,
        "admin-dns-record-type",
        false,
    ));
    card.append(&dns_field_row(
        admin::dns::FIELD_VALUE,
        &record.expected,
        "admin-dns-record-value",
        true,
    ));

    // Status + copy button on one row.
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_margin_start(12);
    actions.set_margin_end(12);
    actions.set_margin_top(2);
    actions.set_margin_bottom(2);

    let (status_text, status_class) = verdict_text_and_class(record.verdict.as_ref());
    let status = gtk::Label::new(Some(status_text.as_str()));
    status.add_css_class(status_class);
    status.set_halign(gtk::Align::Start);
    status.set_hexpand(true);
    status.set_xalign(0.0);
    crate::testid::set_test_id(&status, ids::ADMIN_DNS_RECORD_STATUS);
    actions.append(&status);

    let copy_btn = gtk::Button::with_label(admin::dns::COPY);
    crate::testid::set_test_id(&copy_btn, ids::ADMIN_DNS_RECORD_COPY_BUTTON);
    {
        let value = record.expected.clone();
        copy_btn.connect_clicked(move |btn| {
            crate::clipboard::copy_text(&value);
            // The copy-button contract a test reads (`clipboard::copy_and_confirm`'s
            // `copied` attr): no driver reads the OS clipboard.
            crate::testid::set_test_attr_text(btn, "copied", &value);
        });
    }
    actions.append(&copy_btn);

    card.append(&actions);

    // PTR can never be zone-published — reverse DNS is set at the IP owner
    // (dns-management.md § Records covered) — so only this row gets the
    // advisory instead of the normal paste-and-verify treatment.
    if record.record_type == "PTR" {
        let note = gtk::Label::new(Some(admin::dns::PTR_PROVIDER_NOTE));
        note.add_css_class("dim-label");
        note.set_halign(gtk::Align::Start);
        note.set_xalign(0.0);
        note.set_wrap(true);
        note.set_margin_start(12);
        note.set_margin_end(12);
        note.set_margin_top(2);
        note.set_margin_bottom(2);
        crate::testid::set_test_id(&note, ids::ADMIN_DNS_RECORD_PROVIDER_NOTE);
        card.append(&note);
    }

    card
}

/// Build one held-credential row (`admin-dns-credential-item`, indexed): the
/// provider id + covered zone names + a clear button. The credential's secret
/// fields are never rendered (the add-form is write-only); the row shows only
/// the secret-free `CredentialSummary`. The clear-button dispatches
/// `ClearCredentials { index }` keyed by the snapshot position.
fn build_credential_item(
    index: u32,
    cred: &fauna_client_dns::CredentialSummary,
    client: &Rc<FaunaClient>,
) -> gtk::Box {
    // `accessible_role(Group)` so the row Box is countable/discoverable by ID
    // (plain Box → role Generic, which AT-SPI on Linux may omit from the tree).
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    row.set_margin_top(4);
    row.set_margin_bottom(4);
    crate::testid::set_test_id(&row, ids::ADMIN_DNS_CREDENTIAL_ITEM);

    let provider = gtk::Label::new(Some(&cred.provider_id));
    provider.add_css_class("title-4");
    provider.set_halign(gtk::Align::Start);
    provider.set_xalign(0.0);
    crate::testid::set_test_id(&provider, ids::ADMIN_DNS_CREDENTIAL_ITEM_PROVIDER);
    row.append(&provider);

    let zones_text = if cred.zones.is_empty() {
        admin::dns::CREDENTIAL_ZONES.to_string()
    } else {
        format!(
            "{}: {}",
            admin::dns::CREDENTIAL_ZONES,
            cred.zones.join(", ")
        )
    };
    let zones = gtk::Label::new(Some(&zones_text));
    zones.add_css_class("dim-label");
    zones.set_halign(gtk::Align::Start);
    zones.set_hexpand(true);
    zones.set_xalign(0.0);
    zones.set_wrap(true);
    crate::testid::set_test_id(&zones, ids::ADMIN_DNS_CREDENTIAL_ITEM_ZONES);
    row.append(&zones);

    let clear_btn = gtk::Button::with_label(admin::dns::REMOVE);
    clear_btn.add_css_class("destructive-action");
    crate::testid::set_test_id(&clear_btn, ids::ADMIN_DNS_CREDENTIAL_ITEM_CLEAR_BUTTON);
    {
        let client = Rc::clone(client);
        clear_btn.connect_clicked(move |_| client.dns_clear_credentials(index));
    }
    row.append(&clear_btn);

    row
}

/// Render the shared dashboard snapshot (`AdminClient::dashboard_snapshot`,
/// `admin.md` § 1 → *The card set*): one indexed `admin-stat-card` row per card
/// in the snapshot's own order, nothing else. The first failed read's detail
/// shows on the page's `error-message` through `admin.dashboard.load_error`,
/// and the cards the other reads produced still paint.
pub fn update_admin_dashboard(
    handles: &AdminHandles,
    snapshot: &fauna_client_admin::AdminDashboardSnapshot,
) {
    for stale in handles.dashboard_card_rows.borrow_mut().drain(..) {
        handles.dashboard_stats_group.remove(&stale);
    }
    for card in &snapshot.stats {
        let label = card.label.resolve(crate::i18n::strings::lookup);
        let value = card.value.resolve(crate::i18n::strings::lookup);
        let row = adw::ActionRow::builder()
            .title(label.as_str())
            .subtitle(value.as_str())
            .build();
        crate::testid::set_test_id(&row, ids::ADMIN_STAT_CARD);
        // Each value is written to BOTH the visible subtitle and the hidden
        // `admin-stat-card-value` E2E marker, so the test reads what the user sees.
        attach_stat_markers(&row, &label).set_text(&value);
        handles.dashboard_stats_group.add(&row);
        handles.dashboard_card_rows.borrow_mut().push(row);
    }
    let error = snapshot.error.as_deref().map(admin::dashboard::load_error);
    render_page_error(&handles.dashboard_error, error.as_deref());
}

/// Update the Users section from a typed users page, wiring each row's
/// `admin-users-tier-select` change-tier picker.
pub fn update_users_page(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminUsersListReply,
    client: &Rc<FaunaClient>,
) {
    // A successful list render clears any prior Users-section action error.
    render_page_error(&handles.users_action_error, None);
    handles.users_read.set(true);
    let total = if reply.total > 0 {
        reply.total as u64
    } else {
        reply.users.len() as u64
    };
    handles
        .users_page_count
        .set_text(&admin::users_page::total(&total.to_string()));

    // Record the bound and paint prev/next from the shared
    // `users_page_step_possibility` (admin.md § 2, the pagination rule: blocked
    // at a bound with the reason saying so; the click handlers ask it again),
    // then the page-position indicator.
    handles.users_total.set(total as i64);
    let offset = handles.users_offset.get();
    crate::possible::paint(
        &handles.users_prev_page,
        None,
        fauna_client_admin::users_page_step_possibility(
            offset,
            total as i64,
            USERS_PAGE_SIZE,
            false,
        ),
    );
    crate::possible::paint(
        &handles.users_next_page,
        None,
        fauna_client_admin::users_page_step_possibility(
            offset,
            total as i64,
            USERS_PAGE_SIZE,
            true,
        ),
    );
    let pages = fauna_core::format::total_pages(total as i64, USERS_PAGE_SIZE);
    let current = fauna_core::format::current_page(offset, USERS_PAGE_SIZE);
    handles
        .users_pagination
        .set_text(&admin::users_page::page_indicator(
            &current.to_string(),
            &pages.to_string(),
        ));

    clear_list_box(&handles.users_list_box);
    handles.users_take_over.rows.borrow_mut().clear();
    // The viewing admin's raw actor id — what the shared take-over offer keys on.
    let viewer = client
        .actor_id()
        .and_then(|h| hex::decode(h).ok())
        .unwrap_or_default();
    for user in &reply.users {
        handles.users_list_box.append(&build_user_row(
            user,
            &handles.tier_names,
            client,
            &viewer,
            &handles.users_take_over,
        ));
    }
    handles.users_take_over.sync();
}

/// The admit and invite controls' tier gate (`admin.md` § 2 → *What a row
/// offers*: never offered enabled beside an empty tier select): the shared
/// `fauna_client_admin::tier_pick_possibility` over the tier names the pickers
/// offer, painted on the admit button, the invite form's opener and its
/// confirm, and asked again by each click. The opener and the confirm keep
/// the visibility the form's open/closed state gives them — the answer is
/// never *absent*, so only the sensitivity and the reason are the seam's.
pub struct TierGate {
    tier_names: Rc<RefCell<Vec<String>>>,
    admit: gtk::Button,
    /// The admit form's account-key draft: the admit button's answer folds
    /// the shared `admit_actor_possibility` after the tier gate.
    admit_actor: gtk::Entry,
    open: gtk::Button,
    confirm: gtk::Button,
}

impl TierGate {
    /// The answer the pickers' tier names give now.
    pub fn answer(&self) -> fauna_core::possibility::Possibility {
        fauna_client_admin::tier_pick_possibility(&self.tier_names.borrow())
    }

    /// The admit button's answer: the tier gate first, then the account-key
    /// draft (`admin.md` § Errors & edge cases, draft validity).
    pub fn admit_answer(&self) -> fauna_core::possibility::Possibility {
        self.answer()
            .and(fauna_client_admin::admit_actor_possibility(
                &self.admit_actor.text(),
            ))
    }

    /// Paint the three controls from [`Self::answer`] (the admit button from
    /// [`Self::admit_answer`]); called whenever the tier names change, the
    /// account-key draft changes, and after a mint re-arms the opener.
    pub fn paint(&self) {
        crate::possible::paint(&self.admit, None, self.admit_answer());
        for button in [&self.open, &self.confirm] {
            let visible = button.is_visible();
            crate::possible::paint(button, None, self.answer());
            button.set_visible(visible);
        }
    }
}

/// The admin take-over's armed confirm on the Users hub (`family-safety.md`
/// § App surface → *Admin take-over*; tui's `UsersState::take_over_armed`).
/// The armed ward is captured by ACTOR ID at arm time, so a re-read that
/// re-orders the rows cannot retarget the confirm; one row is armed at a time.
/// The confirm triple is present only while armed — each row's widgets are
/// shown or hidden by [`Self::sync`].
#[derive(Default)]
pub struct TakeOverArm {
    armed: RefCell<Option<Vec<u8>>>,
    rows: RefCell<Vec<TakeOverRowWidgets>>,
}

/// One rendered supervised row's take-over widgets.
struct TakeOverRowWidgets {
    ward: Vec<u8>,
    /// `admin-users-take-over-button`, `None` when the shared decision does not
    /// offer it (the viewer already guards the ward).
    button: Option<gtk::Button>,
    /// The armed triple's container (`-confirm-summary` / `-confirm-button` /
    /// `-cancel-button`).
    confirm: gtk::Box,
}

impl TakeOverArm {
    /// Arm `ward`'s row, disarming any other.
    fn arm(&self, ward: Vec<u8>) {
        *self.armed.borrow_mut() = Some(ward);
        self.sync();
    }

    /// Disarm, returning the ward that was armed.
    fn disarm(&self) -> Option<Vec<u8>> {
        let ward = self.armed.borrow_mut().take();
        self.sync();
        ward
    }

    /// Show each rendered row's button or armed triple from the armed ward.
    fn sync(&self) {
        let armed = self.armed.borrow();
        for row in self.rows.borrow().iter() {
            let is_armed = armed.as_deref() == Some(row.ward.as_slice());
            if let Some(button) = &row.button {
                button.set_visible(!is_armed);
            }
            row.confirm.set_visible(is_armed);
        }
    }
}

/// Render the `admin-users-registration-section` from the last `fauna.setup.status`
/// (raw `registration_mode` wire string + `max_free_users`) — admin.md § 2 Users
/// → Section 2 — Registration; public-mode.md § Registration Modes +
/// Implementation status today: a `None`/unparseable mode is NEVER coerced to a
/// guessed enum variant. `raw_mode` is `None` for an absent field (a non-conforming nest reply),
/// `Some(s)` for a present wire string (possibly one this
/// binary predates); both unparseable cases render the section fully read-only —
/// the editable block (select, input, save) disappears entirely rather than being
/// merely disabled — matching web's `registrationMode === null` branch exactly
/// (never offer a Save that could overwrite the nest's real posture with a guess).
///
/// `age_verification_required` re-seeds the require-knob's draft and the
/// persisted baseline the save compares it against.
pub fn set_registration_mode(
    handles: &AdminHandles,
    raw_mode: Option<&str>,
    max_free_users: Option<u64>,
    age_verification_required: bool,
) {
    handles
        .registration_age_verification_persisted
        .set(age_verification_required);
    handles
        .registration_age_verification_toggle
        .set_active(age_verification_required);
    match raw_mode.and_then(fauna_client_admin::RegistrationMode::from_wire_str) {
        Some(mode) => {
            handles.registration_readonly_label.set_visible(false);
            handles.registration_editable_box.set_visible(true);
            let wire = mode.as_wire_str();
            if let Some(i) = registration_mode_options()
                .iter()
                .position(|(v, _)| v == wire)
            {
                handles.registration_mode_select.set_selected(i as u32);
            }
            let text = max_free_users.map(|n| n.to_string()).unwrap_or_default();
            if handles.registration_max_free_users_input.text() != text {
                handles.registration_max_free_users_input.set_text(&text);
            }
        }
        None => {
            handles.registration_editable_box.set_visible(false);
            handles.registration_readonly_label.set_text(
                &admin::users_page::registration_mode_unknown(raw_mode.unwrap_or("—")),
            );
            handles.registration_readonly_label.set_visible(true);
        }
    }
}

/// Update the Invite section's code list from a typed reply, wiring each row's
/// `admin-settings-invite-delete-button`.
pub fn update_invite_codes(
    handles: &AdminHandles,
    reply: &fauna_client_admin::admin::AdminInviteCodesListReply,
    client: &Rc<FaunaClient>,
) {
    // A successful codes render clears any prior Users-section action error.
    render_page_error(&handles.users_action_error, None);
    clear_list_box(&handles.invite_codes_list);

    for item in &reply.invite_codes {
        // The minted band echoes on the same row, richer text, no new id
        // (`family-safety.md` § App surface → *Age-band surfaces*).
        let band = item
            .age_band
            .as_deref()
            .and_then(fauna_protocol::age::age_band_label)
            .map(|t| format!(" · {}", t.resolve(crate::i18n::strings::lookup)))
            .unwrap_or_default();
        let subtitle = format!(
            "{} · {}{band}",
            item.tier,
            admin::settings_page::uses_left_n(&item.uses_left.to_string()),
        );

        // A `gtk::ListBoxRow` (not `adw::ActionRow`) so the `invite-code-item`
        // id surfaces to AT-SPI — see `build_user_row` for the same constraint.
        let row = gtk::ListBoxRow::new();
        row.set_selectable(false);
        crate::testid::set_test_id(&row, ids::INVITE_CODE_ITEM);

        let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        hbox.set_margin_top(8);
        hbox.set_margin_bottom(8);
        hbox.set_margin_start(12);
        hbox.set_margin_end(12);

        let info = gtk::Box::new(gtk::Orientation::Vertical, 2);
        info.set_hexpand(true);
        let code_label = gtk::Label::new(Some(&item.code));
        code_label.add_css_class("monospace");
        code_label.set_halign(gtk::Align::Start);
        code_label.set_selectable(true);
        crate::testid::set_test_id(&code_label, ids::INVITE_CODE_VALUE);
        info.append(&code_label);
        let subtitle_label = gtk::Label::new(Some(&subtitle));
        subtitle_label.add_css_class("dim-label");
        subtitle_label.set_halign(gtk::Align::Start);
        info.append(&subtitle_label);
        hbox.append(&info);

        let delete_btn = gtk::Button::from_icon_name("user-trash-symbolic");
        delete_btn.add_css_class("flat");
        delete_btn.set_valign(gtk::Align::Center);
        crate::testid::set_test_id(&delete_btn, ids::ADMIN_SETTINGS_INVITE_DELETE_BUTTON);
        {
            let client = Rc::clone(client);
            let code = item.code.clone();
            delete_btn.connect_clicked(move |_| client.delete_admin_invite_code(code.clone()));
        }
        hbox.append(&delete_btn);

        row.set_child(Some(&hbox));
        handles.invite_codes_list.append(&row);
    }

    // The mint is answered: the opener is live again as far as the tier gate
    // allows (the confirm left it insensitive while the mint was in flight).
    handles.tier_gate.paint();
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn clear_list_box(list_box: &gtk::ListBox) {
    crate::views::layout::clear_list_box_rows(list_box);
}

fn clear_box(b: &gtk::Box) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}

/// Title for a user row: the label if set, else the short actor id, else the
/// "no handle" placeholder. `AdminUser` has no handle (the read-side admin view
/// keys on actor id; a handle change needs user consent — admin.md).
/// The prominent row title: the user's handle. The handle is what identifies a
/// user to the admin (admin.md § 2 / "handle is more important than the actor
/// id"), so a handle-less user reads `NO_HANDLE` here rather than borrowing the
/// actor id as a stand-in title — the actor id is shown once, dim, as the
/// secondary line.
fn user_row_title(user: &fauna_client_admin::admin::AdminUser) -> String {
    if user.label.is_empty() {
        admin::users_page::NO_HANDLE.to_string()
    } else {
        user.label.clone()
    }
}

/// A Users-section user row from a typed [`AdminUser`], carrying `user-row` /
/// `user-actor-id` + the per-row `admin-users-tier-select` change-tier picker.
fn build_user_row(
    user: &fauna_client_admin::admin::AdminUser,
    tier_names: &Rc<RefCell<Vec<String>>>,
    client: &Rc<FaunaClient>,
    viewer: &[u8],
    take_over: &Rc<TakeOverArm>,
) -> gtk::ListBoxRow {
    // A `gtk::ListBoxRow` (not `adw::ActionRow`): a bare ListBoxRow surfaces its
    // `set_test_id` widget-name to the automation agent, matching the
    // `admin-bridges-pending-card` / `admin-dns-domain` row prior art.
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    crate::testid::set_test_id(&row, ids::USER_ROW);

    // The row is the handle line plus, on a supervised row, the take-over line
    // beneath it (`family-safety.md` § App surface → *Admin take-over*).
    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    hbox.set_margin_top(8);
    hbox.set_margin_bottom(8);
    hbox.set_margin_start(12);
    hbox.set_margin_end(12);

    let info = gtk::Box::new(gtk::Orientation::Vertical, 2);
    info.set_hexpand(true);
    let title = gtk::Label::new(Some(&user_row_title(user)));
    title.set_halign(gtk::Align::Start);
    info.append(&title);
    // The actor id, shown exactly once: short form (first 12 hex + …), dim, as
    // the secondary line under the handle — no longer repeated as the title (a
    // handle-less row now reads "No handle") nor as a third full-hex column.
    // Tagged `user-actor-id`; the e2e prefix-matches the displayed id against
    // the full hex (`test_admin_serving_indicator`), so the short form passes
    // and converges linux onto web's `<first-12>…` display (priority #4).
    let actor_id_label = gtk::Label::new(Some(&short_actor_id(user.actor_id.as_ref())));
    actor_id_label.add_css_class("dim-label");
    actor_id_label.add_css_class("monospace");
    actor_id_label.set_halign(gtk::Align::Start);
    actor_id_label.set_selectable(true);
    crate::testid::set_test_id(&actor_id_label, ids::USER_ACTOR_ID);
    info.append(&actor_id_label);
    hbox.append(&info);

    // Read-only IMAP/CalDAV-serving audit indicator (admin.md § Users;
    // deployment-home-with-public-relay.md § MUA reach). The admin only *sees*
    // this — the user sets it from their own mail-settings serve-here toggle, so
    // there is no control here (admin.md § Don't do these: no per-user controls).
    // Shared bool→key decision (`fauna_core::format::mail_serving_status_label`),
    // so the `serving_here` / `serving_disabled` choice can't drift per-app.
    let serving_text = fauna_core::format::mail_serving_status_label(user.mail_serving_enabled)
        .resolve(crate::i18n::strings::lookup);
    let serving_label = gtk::Label::new(Some(&serving_text));
    serving_label.add_css_class("dim-label");
    serving_label.set_valign(gtk::Align::Center);
    crate::testid::set_test_id(&serving_label, ids::ADMIN_USERS_MAIL_SERVING_STATUS);
    hbox.append(&serving_label);

    // Clone for the eviction control before the tier closure moves its own clone.
    let evict_actor = user.actor_id.as_ref().to_vec();
    let evict_client = Rc::clone(client);

    // Clone for the roster controls (make/remove admin), same reasoning.
    let actor_for_role = user.actor_id.as_ref().to_vec();
    let role_client = Rc::clone(client);
    // …and for the take-over line.
    let take_over_client = Rc::clone(client);

    // Per-row tier picker: selecting a tier applies it via
    // `fauna.admin.users.update` (the tier is the quota — admin.md § Users).
    // Seeded at the user's current tier; the on-select handler is wired after
    // that seed, so building the row doesn't re-apply the same tier.
    let actor_id = user.actor_id.as_ref().to_vec();
    let label = user.label.clone();
    let client = Rc::clone(client);
    let tier_select = build_tier_select_dropdown(
        "admin-users-tier-select",
        &user.tier,
        tier_names,
        move |new_tier| {
            client.update_admin_user_tier(actor_id.clone(), new_tier.to_string(), label.clone());
        },
    );
    tier_select.set_valign(gtk::Align::Center);
    // tui's `admin::Action::SetUserTier`.
    crate::offline_gate::declare_wire_kind(&tier_select, "fauna.admin.users.update");
    hbox.append(&tier_select);

    // Lifecycle controls (admin.md § 2 Users → *Cutting a user off*). Which of
    // the three a row offers is the SHARED decision — `admin_user_row_controls`
    // in `fauna-client-admin`, unit-tested there — so all seven apps agree on a
    // rule that is genuinely easy to get wrong (three eviction states crossed
    // with the admin-role guard). Notably: Suspend stays available on a
    // mid-eviction `warning` row (it promotes the user and *clears* the pending
    // delete), and an admin row offers no cut-off control at all because the nest
    // answers `fauna.admin.conflict`. All are descendants of the `user-row`, so
    // the e2e queries them scoped to the row (`user-row[i]`). One click acts
    // immediately — no confirm dialog, since both cut-off paths are reversible by
    // the Cancel-eviction control beside them.
    // The viewer id keys the take-over offer (the row's guardian is not the
    // viewing admin).
    // Each control is painted from its `*_possibility` sibling (absent where
    // the row does not offer it — `admin.md` § Errors & edge cases, *Role and
    // state gates answer one `Possibility` too*) and its click asks the same
    // answer again, sending nothing when it no longer holds.
    let controls = fauna_client_admin::admin_user_row_controls(user, viewer);
    let still = |pick: RowControlPick| {
        let asked = user.clone();
        let viewer = viewer.to_vec();
        move || {
            pick(&fauna_client_admin::admin_user_row_controls(
                &asked, &viewer,
            ))
            .is_possible()
        }
    };

    let evict = controls.evict_possibility();
    if evict.is_shown() {
        let possible_now = still(fauna_client_admin::AdminUserRowControls::evict_possibility);
        let actor = evict_actor.clone();
        let client = Rc::clone(&evict_client);
        let evict_btn = gtk::Button::with_label(admin::users_page::EVICT);
        evict_btn.add_css_class("flat");
        evict_btn.add_css_class("destructive-action");
        evict_btn.set_valign(gtk::Align::Center);
        crate::testid::set_test_id(&evict_btn, ids::ADMIN_USERS_EVICT_BUTTON);
        crate::possible::paint(&evict_btn, None, evict);
        // tui's `admin::Action::EvictUser`.
        crate::offline_gate::declare_wire_kind(&evict_btn, "fauna.admin.users.evict");
        evict_btn.connect_clicked(move |_| {
            if possible_now() {
                client.evict_user(actor.clone());
            }
        });
        hbox.append(&evict_btn);
    }

    let suspend = controls.suspend_possibility();
    if suspend.is_shown() {
        let possible_now = still(fauna_client_admin::AdminUserRowControls::suspend_possibility);
        let actor = evict_actor.clone();
        let client = Rc::clone(&evict_client);
        let suspend_btn = gtk::Button::with_label(admin::users_page::SUSPEND);
        suspend_btn.add_css_class("flat");
        suspend_btn.add_css_class("destructive-action");
        suspend_btn.set_valign(gtk::Align::Center);
        crate::testid::set_test_id(&suspend_btn, ids::ADMIN_USERS_SUSPEND_BUTTON);
        crate::possible::paint(&suspend_btn, None, suspend);
        // tui's `admin::Action::SuspendUser`.
        crate::offline_gate::declare_wire_kind(&suspend_btn, "fauna.admin.users.suspend");
        suspend_btn.connect_clicked(move |_| {
            if possible_now() {
                client.suspend_user(actor.clone());
            }
        });
        hbox.append(&suspend_btn);
    }

    let restore = controls.restore_possibility();
    if restore.is_shown() {
        let possible_now = still(fauna_client_admin::AdminUserRowControls::restore_possibility);
        let cancel_btn = gtk::Button::with_label(admin::users_page::CANCEL_EVICTION);
        cancel_btn.add_css_class("flat");
        cancel_btn.set_valign(gtk::Align::Center);
        crate::testid::set_test_id(&cancel_btn, ids::ADMIN_USERS_CANCEL_EVICTION_BUTTON);
        crate::possible::paint(&cancel_btn, None, restore);
        // tui's `admin::Action::CancelUserEviction`.
        crate::offline_gate::declare_wire_kind(&cancel_btn, "fauna.admin.users.cancel_eviction");
        cancel_btn.connect_clicked(move |_| {
            if possible_now() {
                evict_client.cancel_user_eviction(evict_actor.clone());
            }
        });
        hbox.append(&cancel_btn);
    }

    let make_admin = controls.make_admin_possibility();
    if make_admin.is_shown() {
        let possible_now = still(fauna_client_admin::AdminUserRowControls::make_admin_possibility);
        let actor = actor_for_role.clone();
        let client = Rc::clone(&role_client);
        let make_admin_btn = gtk::Button::with_label(admin::users_page::MAKE_ADMIN);
        make_admin_btn.add_css_class("flat");
        make_admin_btn.set_valign(gtk::Align::Center);
        crate::testid::set_test_id(&make_admin_btn, ids::ADMIN_USERS_MAKE_ADMIN_BUTTON);
        crate::possible::paint(&make_admin_btn, None, make_admin);
        // tui's `admin::Action::MakeAdmin`.
        crate::offline_gate::declare_wire_kind(&make_admin_btn, "fauna.admin.admins.add");
        make_admin_btn.connect_clicked(move |_| {
            if possible_now() {
                client.make_admin(actor.clone());
            }
        });
        hbox.append(&make_admin_btn);
    }

    // `admin.md` § 2 → *What a row offers*: the shared answer paints the
    // button (absent without the role; blocked, with its reason on the
    // tooltip, on the nest's last superadmin) and the click asks it again.
    let remove_admin = fauna_client_admin::remove_admin_possibility(user);
    if remove_admin.is_shown() {
        let remove_admin_btn = gtk::Button::with_label(admin::users_page::REMOVE_ADMIN);
        remove_admin_btn.add_css_class("flat");
        remove_admin_btn.add_css_class("destructive-action");
        remove_admin_btn.set_valign(gtk::Align::Center);
        crate::testid::set_test_id(&remove_admin_btn, ids::ADMIN_USERS_REMOVE_ADMIN_BUTTON);
        crate::possible::paint(&remove_admin_btn, None, remove_admin);
        // tui's `admin::Action::RemoveAdmin`.
        crate::offline_gate::declare_wire_kind(&remove_admin_btn, "fauna.admin.admins.remove");
        let asked = user.clone();
        remove_admin_btn.connect_clicked(move |_| {
            if fauna_client_admin::remove_admin_possibility(&asked).is_possible() {
                role_client.remove_admin(actor_for_role.clone());
            }
        });
        hbox.append(&remove_admin_btn);
    }

    vbox.append(&hbox);
    if let Some(take_over_line) = build_take_over_line(
        user,
        controls.take_over_possibility(),
        &take_over_client,
        take_over,
    ) {
        vbox.append(&take_over_line);
    }
    row.set_child(Some(&vbox));
    row
}

/// A supervised row's take-over line (`family-safety.md` § App surface →
/// *Admin take-over*; tui's `user_list_section`): `admin-users-supervised-by`
/// names the guardian (the SHARED label), `admin-users-take-over-button` when
/// the SHARED decision offers it, and the armed inline confirm triple, shown
/// only while this row is armed. Confirm disarms BEFORE it dispatches
/// `fauna.family.transfer { ward, self }`. `None` on an unsupervised row.
/// One of [`fauna_client_admin::AdminUserRowControls`]'s `*_possibility`
/// siblings, named so a users-row control's click can ask it again.
type RowControlPick =
    fn(&fauna_client_admin::AdminUserRowControls) -> fauna_core::possibility::Possibility;

fn build_take_over_line(
    user: &fauna_client_admin::admin::AdminUser,
    offered: fauna_core::possibility::Possibility,
    client: &Rc<FaunaClient>,
    take_over: &Rc<TakeOverArm>,
) -> Option<gtk::Box> {
    let guardian = fauna_client_admin::admin_user_guardian_label(user)?;
    let ward = user.actor_id.as_ref().to_vec();

    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.set_margin_start(12);
    line.set_margin_end(12);
    line.set_margin_bottom(8);

    let supervised_by = gtk::Label::new(Some(&admin::users_page::supervised_by(&guardian)));
    supervised_by.add_css_class("dim-label");
    supervised_by.set_halign(gtk::Align::Start);
    supervised_by.set_hexpand(true);
    supervised_by.set_xalign(0.0);
    supervised_by.set_wrap(true);
    crate::testid::set_test_id(&supervised_by, ids::ADMIN_USERS_SUPERVISED_BY);
    line.append(&supervised_by);

    // `AdminUserRowControls::take_over_possibility`: absent where the row
    // does not offer it; the click arms only while the painted answer holds.
    let button = offered.is_shown().then(|| {
        let button = gtk::Button::with_label(admin::users_page::TAKE_OVER);
        button.add_css_class("flat");
        button.set_valign(gtk::Align::Center);
        crate::testid::set_test_id(&button, ids::ADMIN_USERS_TAKE_OVER_BUTTON);
        crate::possible::paint(&button, None, offered.clone());
        let arm = Rc::clone(take_over);
        let ward = ward.clone();
        let possible_now = offered.is_possible();
        button.connect_clicked(move |_| {
            if possible_now {
                arm.arm(ward.clone());
            }
        });
        line.append(&button);
        button
    });

    let confirm = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    confirm.set_visible(false);
    let summary = gtk::Label::new(Some(&admin::users_page::take_over_confirm_summary(
        &fauna_client_admin::admin_picker_option(user),
        &guardian,
    )));
    summary.set_wrap(true);
    summary.set_xalign(0.0);
    summary.set_hexpand(true);
    crate::testid::set_test_id(&summary, ids::ADMIN_USERS_TAKE_OVER_CONFIRM_SUMMARY);
    confirm.append(&summary);

    let confirm_btn = gtk::Button::with_label(admin::users_page::TAKE_OVER_CONFIRM);
    confirm_btn.add_css_class("destructive-action");
    confirm_btn.set_valign(gtk::Align::Center);
    crate::testid::set_test_id(&confirm_btn, ids::ADMIN_USERS_TAKE_OVER_CONFIRM_BUTTON);
    // tui's `admin::Action::ConfirmTakeOver`.
    crate::offline_gate::declare_wire_kind(&confirm_btn, "fauna.family.transfer");
    {
        let arm = Rc::clone(take_over);
        let client = Rc::clone(client);
        confirm_btn.connect_clicked(move |_| {
            if let Some(ward) = arm.disarm() {
                client.take_over_guardianship(ward);
            }
        });
    }
    confirm.append(&confirm_btn);

    let cancel_btn = gtk::Button::with_label(admin::users_page::TAKE_OVER_CANCEL);
    cancel_btn.add_css_class("flat");
    cancel_btn.set_valign(gtk::Align::Center);
    crate::testid::set_test_id(&cancel_btn, ids::ADMIN_USERS_TAKE_OVER_CANCEL_BUTTON);
    {
        let arm = Rc::clone(take_over);
        cancel_btn.connect_clicked(move |_| {
            arm.disarm();
        });
    }
    confirm.append(&cancel_btn);
    line.append(&confirm);

    take_over.rows.borrow_mut().push(TakeOverRowWidgets {
        ward,
        button,
        confirm,
    });
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::{
        GuardianSelect, OauthKeysRead, OauthSectionState, actor_not_loaded_fallback_label, admin,
        is_users_hub_context,
    };
    use adw::prelude::*;
    use fauna_client_admin::IssuerForcedArm;
    use fauna_core::possibility::ReadState;

    /// `admin-users-invite-code-copy-btn` confirms a copy that reached the
    /// clipboard (the code as its `copied` attr) and says a failed one on
    /// `admin-users-action-error` — the tui `CopyMintedCode` twin.
    #[test]
    fn invite_code_copy_confirms_or_says_it_failed() {
        crate::testid::run_on_gtk_thread(|| {
            let btn = gtk::Button::with_label(admin::users_page::COPY_CODE);
            let error = gtk::Label::new(None);
            error.set_visible(false);

            super::copy_minted_code(&btn, &error, "", |_| panic!("no code, no write"));

            super::copy_minted_code(&btn, &error, "inv-123", |_| Err("closed".into()));
            assert!(error.is_visible());
            assert_eq!(
                error.text().as_str(),
                crate::clipboard::copy_failed_text("closed")
            );
            assert_eq!(
                crate::testid::test_attr_text(&btn, "copied").as_deref(),
                Some("")
            );

            let mut written = String::new();
            super::copy_minted_code(&btn, &error, "inv-123", |t| {
                written = t.to_string();
                Ok(())
            });
            assert_eq!(written, "inv-123");
            assert_eq!(
                crate::testid::test_attr_text(&btn, "copied").as_deref(),
                Some("inv-123")
            );
            assert_eq!(
                btn.label().as_deref(),
                Some(crate::i18n::strings::settings::account_page::COPIED_CLIPBOARD)
            );
            assert!(!error.is_visible(), "the success clears its own failure");
        });
    }

    /// The DNS catch-all/role-address pickers' not-loaded fallback shows the
    /// **full** actor hex, not a 4-byte-truncated prefix (admin.md § 2's
    /// two-halves rule; row 603, mirroring apple's
    /// `actorLabelFallsBackToFullHexWhenActorNotLoaded`). A 32-byte id renders
    /// 64 hex characters through the same `"actor {short}…"` template every
    /// app shares — the trailing "…" stays even though `{short}` no longer is.
    #[test]
    fn dns_picker_fallback_label_shows_full_hex_not_truncated_prefix() {
        let id = [0xabu8; 32];
        let label = actor_not_loaded_fallback_label(&id);
        assert_eq!(label, format!("actor {}…", "ab".repeat(32)));
        assert_ne!(
            label,
            format!("actor {}…", "ab".repeat(4)),
            "must not regress to the old 4-byte-truncated prefix"
        );
    }

    // `guardian_option_label`'s handle/hex-fallback logic moved to the shared
    // `fauna_client_admin::admin_picker_option` (the cross-app owner tui/
    // android/web also call) — its own injectivity is pinned there. The test
    // below pins the one thing that pin can't see: whether THIS app's build
    // site still calls it per-item, rather than having drifted back onto the
    // raw `label`.

    /// The call-site injectivity pin, mirroring
    /// apple's `actorLabelStaysInjectiveWhenLabelsCollide`
    /// (`AdminDnsVMTests.swift`): `GuardianSelect::populate` is linux's one
    /// remaining bare per-item call
    /// to `fauna_client_admin::admin_picker_option` — the DNS/apex build
    /// sites already route through the list-shaped, already-pinned
    /// `fauna_client_admin::actor_picker_options` (`:6084`,
    /// `settings/admin_web.rs:143`), so only the guardian picker can still
    /// drift back onto the raw, non-unique `label` without any test noticing.
    /// Two non-suspended users sharing a display label but holding distinct
    /// handles must still populate two DISTINCT dropdown options.
    #[test]
    fn guardian_select_options_stay_injective_when_labels_collide() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();

            let alex = fauna_client_admin::AdminUser {
                actor_id: fauna_protocol::ByteBuf::from(vec![0x11u8; 32]),
                label: "e2e-test".into(),
                handle: Some("alex99".into()),
                ..Default::default()
            };
            let bao = fauna_client_admin::AdminUser {
                actor_id: fauna_protocol::ByteBuf::from(vec![0x22u8; 32]),
                label: "e2e-test".into(),
                handle: Some("bao77".into()),
                ..Default::default()
            };
            let users = vec![alex, bao];

            let select = GuardianSelect::new("test-guardian-select");
            select.populate(Some(users.as_slice()));

            let options: Vec<String> = select
                .dd
                .model()
                .map(|model| {
                    (0..model.n_items())
                        .filter_map(|i| {
                            model.item(i).and_then(|o| {
                                o.downcast::<gtk::StringObject>()
                                    .ok()
                                    .map(|s| s.string().to_string())
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();

            assert_eq!(
                options,
                vec![
                    admin::users_page::GUARDIAN_NONE.to_string(),
                    "alex99".to_string(),
                    "bao77".to_string(),
                ],
                "two same-labelled users must still populate two distinct options"
            );
        });
    }

    #[test]
    fn users_hub_contexts_route_to_dedicated_error() {
        // Every action on the three Users-hub sections (admin.md § Users):
        for ctx in [
            "fauna.admin.users.update",
            "fauna.admin.users.evict",
            // Suspending an *admin* is refused with `fauna.admin.conflict`. The
            // row withholds the button (`admin_user_row_controls`), but a row
            // loaded before the user was made admin still offers it — so the
            // refusal has to land somewhere the admin can read it.
            "fauna.admin.users.suspend",
            "fauna.admin.users.cancel_eviction",
            "fauna.admin.admins.add",
            "fauna.admin.admins.remove",
            "fauna.admin.invite_codes.list",
            "fauna.admin.invite_codes.create",
            "fauna.admin.invite_codes.delete",
            "fauna.admin.invite_requests.list",
            "fauna.admin.invite_requests.approve",
            "fauna.admin.invite_requests.deny",
            // The standing Pending admin actions section's list / approve / cancel.
            "fauna.admin.pending_actions.list",
            "fauna.admin.pending_actions.approve",
            "fauna.admin.pending_actions.cancel",
            // The Registration section's one save — mode + ceiling, then the
            // age require-knob when it changed.
            "fauna.admin.set_registration_mode",
            "fauna.admin.set_age_verification_required",
            // The admin take-over of a supervised row (family-safety.md § App
            // surface → Admin take-over).
            "fauna.family.transfer",
        ] {
            assert!(
                is_users_hub_context(ctx),
                "{ctx} should route to admin-users-action-error"
            );
        }
    }

    /// `admin.md` § 4, *A forwarder needs a hosted domain*: nothing is painted
    /// before the read; a read with no hosted domain blocks the fields and the
    /// submit with the DNS reason and offers the step; a hosted domain picked
    /// makes the submit live and drops the step.
    #[test]
    fn forwarder_form_needs_a_hosted_domain_and_offers_dns() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let form = super::ForwarderForm {
                domain: gtk::DropDown::from_strings(&[]),
                pattern: gtk::Entry::new(),
                target: gtk::Entry::new(),
                submit: gtk::Button::new(),
                domains_step: gtk::Button::new(),
                reason: gtk::Label::new(None),
                local_domains: std::rc::Rc::new(std::cell::RefCell::new(None)),
                read: std::rc::Rc::new(std::cell::Cell::new(ReadState::Pending)),
                busy: std::rc::Rc::new(std::cell::Cell::new(false)),
            };
            form.domains_step.set_visible(false);
            assert!(
                !form.create_answer().is_possible(),
                "unread is not possible"
            );
            // `admin.md` § Errors & edge cases, *Controls wait for their
            // read*: before the read every control says it is loading and
            // the DNS step is not offered; a failed read says so instead.
            form.repaint();
            for w in [
                form.domain.upcast_ref::<gtk::Widget>(),
                form.pattern.upcast_ref(),
                form.target.upcast_ref(),
                form.submit.upcast_ref(),
            ] {
                assert!(!w.is_sensitive());
            }
            assert_eq!(
                form.reason.text().as_str(),
                crate::i18n::strings::common::STILL_LOADING
            );
            assert!(!form.domains_step.is_visible());
            form.paint(&[], ReadState::Failed);
            assert_eq!(
                form.reason.text().as_str(),
                crate::i18n::strings::common::LOAD_FAILED
            );
            assert!(!form.domains_step.is_visible());
            let err = gtk::Label::new(None);
            assert!(crate::possible::refused_at_press(
                &form.create_answer(),
                &err
            ));
            assert_eq!(
                err.text().as_str(),
                crate::i18n::strings::common::LOAD_FAILED
            );

            form.paint(&[], ReadState::Resolved);
            assert!(form.domains_step.is_visible(), "the DNS step is offered");
            for w in [
                form.domain.upcast_ref::<gtk::Widget>(),
                form.pattern.upcast_ref(),
                form.target.upcast_ref(),
                form.submit.upcast_ref(),
            ] {
                assert!(!w.is_sensitive());
            }
            assert_eq!(
                form.reason.text().as_str(),
                admin::aliases_page::NO_HOSTED_DOMAIN
            );

            form.domain
                .set_model(Some(&gtk::StringList::new(&["acme.test"])));
            form.domain.set_selected(0);
            form.paint(&["acme.test".to_string()], ReadState::Resolved);
            assert!(!form.domains_step.is_visible());
            assert!(form.pattern.is_sensitive() && form.target.is_sensitive());
            // `admin.md` § Errors & edge cases, draft validity: a domain is
            // hosted and picked, but the blank drafts block the submit with the
            // shared reason — the inputs themselves stay editable.
            assert!(!form.submit.is_sensitive());
            assert_eq!(
                form.reason.text().as_str(),
                admin::aliases_page::FORWARDER_DRAFT_INCOMPLETE
            );
            form.pattern.set_text("sales");
            form.repaint_submit();
            assert!(
                !form.submit.is_sensitive(),
                "a blank destination still blocks"
            );
            form.target.set_text("someone@example.com");
            form.repaint_submit();
            assert!(form.submit.is_sensitive());
            assert!(!form.reason.is_visible());

            // The press refuses with the same reason on `error-message`.
            let err = gtk::Label::new(None);
            assert!(!crate::possible::refused_at_press(
                &form.create_answer(),
                &err
            ));
            form.target.set_text("  ");
            assert!(crate::possible::refused_at_press(
                &form.create_answer(),
                &err
            ));
            assert!(err.is_visible());
            assert_eq!(
                err.text().as_str(),
                admin::aliases_page::FORWARDER_DRAFT_INCOMPLETE
            );
        });
    }

    /// `admin.md` § 2, *What a row offers*: the tier gate blocks admit, the
    /// invite opener and its confirm beside an empty tier list, keeping the
    /// opener's and the confirm's own visibility.
    #[test]
    fn tier_gate_blocks_admit_and_invite_without_a_tier() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let gate = super::TierGate {
                tier_names: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
                admit: gtk::Button::new(),
                admit_actor: gtk::Entry::new(),
                open: gtk::Button::new(),
                confirm: gtk::Button::new(),
            };
            gate.confirm.set_visible(false);
            gate.paint();
            assert!(!gate.admit.is_sensitive() && !gate.open.is_sensitive());
            assert!(
                !gate.confirm.is_visible(),
                "the closed form's confirm stays hidden"
            );
            assert_eq!(
                gate.admit.tooltip_text().as_deref(),
                Some(admin::users_page::NO_TIER),
                "the tier gate speaks before the draft"
            );
            gate.tier_names.borrow_mut().push("free".into());
            gate.paint();
            assert!(gate.open.is_sensitive());
            // `admin.md` § Errors & edge cases, draft validity: admit then
            // waits on a 64-hex account key.
            assert!(!gate.admit.is_sensitive());
            assert_eq!(
                gate.admit.tooltip_text().as_deref(),
                Some(admin::users_page::ADMIT_ACTOR_HINT)
            );
            gate.admit_actor.set_text(&"ab".repeat(32));
            gate.paint();
            assert!(gate.admit.is_sensitive());
        });
    }

    /// `admin.md` § Errors & edge cases, draft validity, on the Settings and
    /// Users forms: each submit is painted from its shared draft predicate,
    /// live only once every draft parses.
    #[test]
    fn tier_and_membership_saves_follow_their_drafts() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let caps: [gtk::Entry; 5] = std::array::from_fn(|_| {
                let e = gtk::Entry::new();
                e.set_text("10");
                e
            });
            let save = gtk::Button::new();
            super::paint_tier_caps_save(&save, &caps);
            assert!(save.is_sensitive());
            caps[2].set_text("ten");
            super::paint_tier_caps_save(&save, &caps);
            assert!(!save.is_sensitive());
            assert_eq!(
                save.tooltip_text().as_deref(),
                Some(admin::settings_page::SAVE_TIER_ERROR_INVALID_CAP)
            );
            assert_eq!(super::read_caps(&caps), None, "never a stored fallback");
            caps[2].set_text("3");
            assert_eq!(super::read_caps(&caps), Some([10, 10, 3, 10, 10]));

            let form = super::TierAddForm {
                name: gtk::Entry::new(),
                caps: caps.clone(),
                add: gtk::Button::new(),
                read: std::rc::Rc::new(std::cell::Cell::new(false)),
            };
            // `admin.md` § Errors & edge cases, *Controls wait for their
            // read*: before `tiers.list` answers the form says it is loading
            // — the read ahead of the empty-name draft — and refuses a press.
            form.paint();
            assert!(!form.add.is_sensitive() && !form.name.is_sensitive());
            assert_eq!(
                form.add.tooltip_text().as_deref(),
                Some(crate::i18n::strings::common::STILL_LOADING)
            );
            let err = gtk::Label::new(None);
            assert!(crate::possible::refused_at_press(&form.answer(), &err));
            form.read.set(true);
            form.paint();
            assert!(form.name.is_sensitive());
            assert!(!form.add.is_sensitive());
            assert_eq!(
                form.add.tooltip_text().as_deref(),
                Some(admin::settings_page::ADD_TIER_ERROR_EMPTY_NAME)
            );
            form.name.set_text("plus");
            form.paint();
            assert!(form.add.is_sensitive());

            let empty = gtk::DropDown::from_strings(&[]);
            let membership_save = gtk::Button::new();
            super::paint_membership_save(&membership_save, &empty);
            assert!(!membership_save.is_sensitive());
            assert_eq!(
                membership_save.tooltip_text().as_deref(),
                Some(admin::settings_page::SAVE_MEMBERSHIP_TIER_ERROR_NO_TIER)
            );
            super::paint_membership_save(&membership_save, &gtk::DropDown::from_strings(&["free"]));
            assert!(membership_save.is_sensitive());
        });
    }

    /// `admin-dns-cert-delegate-submit-button` paints from the shared
    /// `delegate_submit_possibility`: blocked with "pick a zone" until the
    /// pick is a held credential's zone, possible once it is.
    #[test]
    fn delegate_submit_paints_from_the_shared_answer() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let zones = vec!["example.org".to_string()];
            // A dropdown with nothing picked (GTK re-selects the first row of a
            // filled model by itself, so an empty one stands for "no pick").
            let none = super::delegate_submit_answer(&zones, &gtk::DropDown::from_strings(&[]));
            assert!(!none.is_possible(), "no pick is blocked");
            assert_eq!(
                none.reason().map(|r| r.key.as_str()),
                Some("admin.dns.cert.delegate_pick_zone")
            );
            let dd = gtk::DropDown::from_strings(&["example.org"]);
            dd.set_selected(0);
            assert!(super::delegate_submit_answer(&zones, &dd).is_possible());
            assert!(!super::delegate_submit_answer(&[], &dd).is_possible());
        });
    }

    /// The Nest page's serving-port and region saves: loading first, then the
    /// draft; a router-fronted nest blocks the port with its hint.
    #[test]
    fn nest_draft_gates_fold_the_read_then_the_draft() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let gates = super::NestDraftGates {
                serving_port_entry: gtk::Entry::new(),
                serving_port_save: gtk::Button::new(),
                serving_port_fronted: std::rc::Rc::new(std::cell::Cell::new(None)),
                region_entry: gtk::Entry::new(),
                region_save: gtk::Button::new(),
                region_read: std::rc::Rc::new(std::cell::Cell::new(false)),
                pairing_toggle: gtk::Switch::new(),
                pairing_read: std::rc::Rc::new(std::cell::Cell::new(false)),
            };
            gates.connect();
            // `admin.md` § Errors & edge cases, *Controls wait for their
            // read*: the pairing toggle and the serving-port input wait for
            // their reads too.
            assert!(!gates.pairing_toggle.is_sensitive());
            assert_eq!(
                gates.pairing_toggle.tooltip_text().as_deref(),
                Some(crate::i18n::strings::common::STILL_LOADING)
            );
            assert!(!gates.serving_port_entry.is_sensitive());
            gates.serving_port_entry.set_text("99999");
            assert_eq!(
                gates.serving_port_save.tooltip_text().as_deref(),
                Some(crate::i18n::strings::common::STILL_LOADING),
                "a page still loading says so first"
            );
            gates.serving_port_fronted.set(Some(false));
            gates.paint_serving_port();
            assert!(!gates.serving_port_save.is_sensitive());
            assert_eq!(
                gates.serving_port_save.tooltip_text().as_deref(),
                Some(admin::nest_page::SERVING_PORT_INVALID)
            );
            gates.serving_port_entry.set_text("8443");
            assert!(
                gates.serving_port_save.is_sensitive(),
                "repainted on the keystroke"
            );
            assert!(
                gates.serving_port_entry.is_sensitive(),
                "the input stays editable"
            );
            // A router-fronted nest: the shared settable answer blocks the
            // input and the save with the fronted hint, whatever is typed, and
            // the press refuses on the same reason.
            gates.serving_port_fronted.set(Some(true));
            gates.paint_serving_port();
            assert!(!gates.serving_port_entry.is_sensitive());
            assert!(!gates.serving_port_save.is_sensitive());
            assert_eq!(
                gates.serving_port_save.tooltip_text().as_deref(),
                Some(admin::nest_page::SERVING_PORT_FRONTED_HINT)
            );
            let err = gtk::Label::new(None);
            assert!(crate::possible::refused_at_press(
                &gates.serving_port_answer(),
                &err
            ));
            assert_eq!(
                err.text().as_str(),
                admin::nest_page::SERVING_PORT_FRONTED_HINT
            );
            gates.serving_port_fronted.set(Some(false));
            gates.paint_serving_port();
            assert!(
                gates.serving_port_save.is_sensitive(),
                "a direct listener is possible"
            );

            gates.region_read.set(true);
            gates.region_entry.set_text("no");
            assert!(!gates.region_save.is_sensitive());
            let err = gtk::Label::new(None);
            assert!(crate::possible::refused_at_press(
                &gates.region_answer(),
                &err
            ));
            assert_eq!(err.text().as_str(), admin::nest_page::REGION_INVALID);
            gates.region_entry.set_text("NO");
            assert!(gates.region_save.is_sensitive());

            gates.pairing_read.set(true);
            gates.paint_pairing();
            assert!(gates.pairing_toggle.is_sensitive());
        });
    }

    /// `admin.md` § Errors & edge cases, *Controls wait for their read*,
    /// Bridges: until the list read resolves both sections say they are
    /// loading (or that the read failed) instead of their empty text, and
    /// both headings publish that reason; once read the empty text returns
    /// and the headings publish none.
    #[test]
    fn bridges_sections_say_loading_before_their_empty_text() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let (_page, _pending, _approved, _err, gate) = super::build_bridges_pending_page();
            let reason = |label: &gtk::Label| crate::testid::test_attr_text(label, "reason");
            let loading = crate::i18n::strings::common::STILL_LOADING;
            for section in [&gate.pending_section, &gate.approved_section] {
                assert_eq!(reason(section).as_deref(), Some(loading));
            }
            assert_eq!(gate.pending_placeholder.title().as_str(), loading);
            assert_eq!(gate.approved_placeholder.title().as_str(), loading);

            gate.paint(ReadState::Failed);
            let failed = crate::i18n::strings::common::LOAD_FAILED;
            assert_eq!(reason(&gate.approved_section).as_deref(), Some(failed));
            assert_eq!(gate.pending_placeholder.title().as_str(), failed);

            gate.paint(ReadState::Resolved);
            for section in [&gate.pending_section, &gate.approved_section] {
                assert_eq!(reason(section).as_deref(), Some(""));
            }
            assert_eq!(
                gate.pending_placeholder.title().as_str(),
                admin::bridges_pending::EMPTY
            );
            assert_eq!(
                gate.approved_placeholder.title().as_str(),
                admin::bridges_pending::APPROVED_EMPTY
            );
        });
    }

    /// `admin.md` § Errors & edge cases, *Controls wait for their read*,
    /// Bridges: the first confirm press takes the armed act; a second while
    /// it is on its way is refused with *still saving*, never the machine's
    /// raw invalid-state error, and onto the page's error line.
    #[test]
    fn a_second_bridge_confirm_press_is_refused_in_flight() {
        crate::testid::run_on_gtk_thread(|| {
            let nest = fauna_client::NestClient::new(
                "http://127.0.0.1:1".to_string(),
                fauna_core::identity::ActorKeypair::generate(),
            );
            let machine = fauna_client_mail_settings::rpc_glue::build_bridge_approval_machine(nest);
            machine.arm(fauna_client_mail_settings::BridgeConfirm::Reject {
                pubkey_hex: "22".repeat(32),
            });
            assert!(super::begin_bridge_confirm(&machine).is_ok());
            let refused = super::begin_bridge_confirm(&machine).expect_err("in flight");
            assert_eq!(
                refused.reason().map(|r| r.key.as_str()),
                Some("common.in_flight")
            );
            let err = gtk::Label::new(None);
            assert!(crate::possible::refused_at_press(&refused, &err));
            assert_eq!(err.text().as_str(), crate::i18n::strings::common::IN_FLIGHT);
        });
    }

    /// `admin.md` § Errors & edge cases, *Controls wait for their read*, Nest:
    /// before `fauna.setup.status` answers, the NAT radios and save paint
    /// blocked with *still loading*, and a radio press is refused — the
    /// machine's pre-selected `public` is never saved over an unread mode.
    #[test]
    fn nat_mode_waits_for_the_status_read() {
        crate::testid::run_on_gtk_thread(|| {
            let machine = fauna_onboarding_machine::AdminNatModeMachine::new(
                "http://127.0.0.1:1".to_string(),
                fauna_core::secret::SecretString::new("00".repeat(32)),
            );
            let select = super::nat_select_answer(&machine, false);
            assert_eq!(
                select.reason().map(|r| r.key.as_str()),
                Some("common.still_loading")
            );
            assert_eq!(
                machine.save_possibility().reason().map(|r| r.key.as_str()),
                Some("common.still_loading")
            );
            let radio = gtk::CheckButton::new();
            crate::possible::paint(&radio, None, select.clone());
            assert!(!radio.is_sensitive());
            let err = gtk::Label::new(None);
            assert!(crate::possible::refused_at_press(&select, &err));
            assert_eq!(
                err.text().as_str(),
                crate::i18n::strings::common::STILL_LOADING
            );
        });
    }

    /// The take-over arm (family-safety.md § App surface → Admin take-over):
    /// arming a row shows its confirm triple in place of its button, arming
    /// another disarms the first (one row at a time), and disarm hands back the
    /// ward captured at arm time.
    #[test]
    fn take_over_arms_one_row_at_a_time_and_disarm_returns_the_ward() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let arm = super::TakeOverArm::default();
            let row = |ward: u8| super::TakeOverRowWidgets {
                ward: vec![ward; 32],
                button: Some(gtk::Button::new()),
                confirm: gtk::Box::new(gtk::Orientation::Horizontal, 0),
            };
            arm.rows.borrow_mut().extend([row(1), row(2)]);
            arm.sync();
            let visible = |arm: &super::TakeOverArm| -> Vec<(bool, bool)> {
                arm.rows
                    .borrow()
                    .iter()
                    .map(|r| {
                        (
                            r.button.as_ref().unwrap().is_visible(),
                            r.confirm.is_visible(),
                        )
                    })
                    .collect()
            };
            assert_eq!(visible(&arm), vec![(true, false), (true, false)]);
            arm.arm(vec![1; 32]);
            assert_eq!(visible(&arm), vec![(false, true), (true, false)]);
            arm.arm(vec![2; 32]);
            assert_eq!(visible(&arm), vec![(true, false), (false, true)]);
            assert_eq!(arm.disarm(), Some(vec![2; 32]));
            assert_eq!(visible(&arm), vec![(true, false), (true, false)]);
            assert_eq!(arm.disarm(), None);
        });
    }

    #[test]
    fn non_users_hub_contexts_use_global_banner() {
        // Other admin sub-pages keep their own per-page error surface / the
        // global banner — they must NOT be captured by the Users-hub prefix.
        for ctx in [
            "fauna.admin.services.update",
            "fauna.admin.tiers.list",
            "fauna.admin.stats",
            "fauna.dns.list_records",
            "fauna.bridges.list_pending",
            "message_sent",
            "",
        ] {
            assert!(
                !is_users_hub_context(ctx),
                "{ctx} must not route to admin-users-action-error"
            );
        }
    }

    /// A zero cap means "no cap on the row — the pump substitutes the
    /// default", which is the opposite of "zero bytes allowed". Printing
    /// `0 B` would state the opposite of the truth (mirrors tui's own
    /// `a_capless_row_reads_as_default_never_as_zero_bytes`).
    #[test]
    fn a_capless_custody_hosting_row_reads_as_default_never_as_zero_bytes() {
        assert_eq!(
            super::custody_hosting_budget_text(0),
            super::admin::custody_hosting::BUDGET_DEFAULT
        );
    }

    #[test]
    fn a_real_custody_hosting_cap_renders_its_byte_size() {
        assert_ne!(
            super::custody_hosting_budget_text(8192),
            super::admin::custody_hosting::BUDGET_DEFAULT
        );
    }

    /// The three-state receipt word is never collapsed and never empty — the
    /// rule both custody sides already hold to (mirrors tui's own
    /// `every_receipt_state_gets_its_own_word`).
    #[test]
    fn every_custody_hosting_receipt_state_gets_its_own_word() {
        use fauna_client_capabilities::view_model::ReceiptState;
        let words: Vec<&str> = [
            ReceiptState::Fresh,
            ReceiptState::Stale,
            ReceiptState::NoReceiptYet,
        ]
        .into_iter()
        .map(fauna_client_capabilities::view_model::receipt_text)
        .collect();
        assert!(words.iter().all(|w| !w.is_empty()));
        let unique: std::collections::BTreeSet<&&str> = words.iter().collect();
        assert_eq!(unique.len(), 3, "three states, three distinct words");
    }

    // ── Outside-app sign-in keys (`admin-nest-oauth-*`) — the four gestures'
    // guards on the GTK-free `OauthSectionState` (mirrors tui's own oauth
    // tests in `apps/fauna-tui/src/admin/mod.rs`), then one paint test. ──

    /// An answered set of `n` keys, the signer first and the rest retired
    /// inside their horizon — the shape a rotation leaves behind.
    fn oauth_ready(n: usize) -> OauthKeysRead {
        OauthKeysRead::Ready(fauna_client_admin::IssuerKeyView {
            active_kid: "kid-0".into(),
            keys: (0..n)
                .map(|i| fauna_client_admin::IssuerKeyRow {
                    kid: format!("kid-{i}"),
                    signing: i == 0,
                    retired_at: (i > 0).then_some(1_000),
                    served_until: (i > 0).then_some(2_200),
                })
                .collect(),
            retirement_horizon_secs: 1_200,
            rotation_in_flight: n > 1,
        })
    }

    fn oauth_state(keys: OauthKeysRead) -> OauthSectionState {
        OauthSectionState {
            keys,
            ..Default::default()
        }
    }

    /// Every control refuses until the set has answered — "not asked yet" and
    /// "couldn't find out" alike: the forced confirm cannot name what it drops
    /// before then, and a driver-forced press on a disabled button must not
    /// dispatch either.
    #[test]
    fn oauth_controls_refuse_until_the_key_set_has_answered() {
        for keys in [
            OauthKeysRead::Unread,
            OauthKeysRead::Failed("unknown kind".into()),
        ] {
            let mut s = oauth_state(keys.clone());
            assert!(
                !s.controls_live(),
                "{keys:?} must paint the controls disabled"
            );
            for arm in [IssuerForcedArm::IssuerKey, IssuerForcedArm::SessionSecret] {
                s.arm(arm);
                assert_eq!(s.confirm, None, "{arm:?} must not arm on {keys:?}");
            }
            assert!(
                !s.press_rotate(),
                "the ordinary arm must not dispatch on {keys:?}"
            );
            assert!(!s.in_flight);
            assert_eq!(
                s.status, None,
                "a refused press must not claim to be working"
            );
        }
    }

    /// Arming captures the shared fold NOW and dispatches nothing; a re-read
    /// landing while armed must not re-fold the cost the admin already read;
    /// one arm at a time.
    #[test]
    fn oauth_arming_captures_the_fold_and_dispatches_nothing() {
        let mut s = oauth_state(oauth_ready(2));
        s.status = Some("a previous verdict".into());
        s.arm(IssuerForcedArm::IssuerKey);
        let armed = s
            .confirm
            .clone()
            .expect("the key arm arms on an answered set");
        assert_eq!(armed.arm, IssuerForcedArm::IssuerKey);
        assert_eq!(
            armed.view,
            fauna_client_admin::issuer_forced_confirm_view(
                IssuerForcedArm::IssuerKey,
                s.answered().expect("answered"),
            ),
            "the confirm paints the shared fold, not a per-app sentence"
        );
        assert_eq!(
            armed.view.summary.key, "admin.nest_page.oauth_force_rotate_confirm_many",
            "two served keys: the confirm names how many stop verifying"
        );
        assert!(!s.in_flight, "arming dispatches nothing");
        assert_eq!(s.status, None, "arming clears the previous verdict");

        s.keys_loaded(oauth_ready(1));
        assert_eq!(
            s.confirm,
            Some(armed),
            "a re-read landing while armed must not change the captured cost"
        );

        s.arm(IssuerForcedArm::SessionSecret);
        assert_eq!(
            s.confirm.as_ref().map(|c| c.arm),
            Some(IssuerForcedArm::SessionSecret),
            "arming the sibling replaces the armed arm — one at a time"
        );
    }

    /// The confirm disarms FIRST and fires exactly the armed arm; a double
    /// press finds nothing armed; nothing re-arms or re-dispatches while the
    /// call is in flight; the verdict and the re-read land together.
    #[test]
    fn oauth_confirm_disarms_first_and_fires_only_the_armed_arm() {
        for arm in [IssuerForcedArm::IssuerKey, IssuerForcedArm::SessionSecret] {
            let mut s = oauth_state(oauth_ready(2));
            s.arm(arm);
            assert_eq!(
                s.press_confirm(),
                Some(arm),
                "the confirm fires the armed arm"
            );
            assert_eq!(
                s.confirm, None,
                "the surface is gone once the press returns"
            );
            assert!(s.in_flight);
            assert_eq!(
                s.status.as_deref(),
                Some(super::admin::nest_page::OAUTH_WORKING)
            );
            assert_eq!(s.press_confirm(), None, "a double press dispatches nothing");

            s.arm(arm);
            assert_eq!(s.confirm, None, "nothing arms while a call is in flight");
            assert!(!s.press_rotate(), "nothing chains onto an in-flight call");

            s.done("the verdict".into(), oauth_ready(1));
            assert!(!s.in_flight);
            assert_eq!(s.status.as_deref(), Some("the verdict"));
            assert_eq!(s.keys, oauth_ready(1), "the re-read replaces the set");
            assert!(s.controls_live(), "the controls come back once it lands");
        }
    }

    /// A confirm somehow still armed while a call is in flight keeps what the
    /// admin can see and dispatches nothing.
    #[test]
    fn oauth_confirm_while_in_flight_keeps_the_armed_surface() {
        let mut s = oauth_state(oauth_ready(1));
        s.arm(IssuerForcedArm::IssuerKey);
        let armed = s.confirm.clone();
        s.in_flight = true;
        assert_eq!(s.press_confirm(), None);
        assert_eq!(s.confirm, armed, "the armed surface stays as painted");
    }

    /// The ordinary arm dispatches on the press (no confirm), disarms a forced
    /// confirm whose count it is about to change, and cannot chain.
    #[test]
    fn oauth_rotate_disarms_a_stale_confirm_and_cannot_chain() {
        let mut s = oauth_state(oauth_ready(1));
        s.arm(IssuerForcedArm::IssuerKey);
        assert!(s.press_rotate(), "the ordinary arm dispatches on the press");
        assert_eq!(
            s.confirm, None,
            "the forced confirm named a count about to change"
        );
        assert!(s.in_flight);
        assert_eq!(
            s.status.as_deref(),
            Some(super::admin::nest_page::OAUTH_WORKING)
        );
        assert!(
            !s.press_rotate(),
            "a second press must not chain a second rotation"
        );
    }

    /// Cancel disarms and dispatches nothing.
    #[test]
    fn oauth_cancel_disarms_and_dispatches_nothing() {
        let mut s = oauth_state(oauth_ready(2));
        s.arm(IssuerForcedArm::SessionSecret);
        s.cancel();
        assert_eq!(s.confirm, None);
        assert!(!s.in_flight);
        assert_eq!(s.status, None);
    }

    /// The paint rules on the real widgets: rows only from an answered read,
    /// signer first and in the nest's order; the reason line otherwise; the
    /// three buttons disabled, never hidden, until answered; the confirm trio
    /// only while armed, painting the captured fold; the verdict only once a
    /// control was used.
    #[test]
    fn oauth_section_paints_rows_only_from_an_answered_read() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            // The page's intent is what this test reads, so pin the gate open
            // (`offline_gate::declare_wire_kind`'s documented test trap).
            crate::offline_gate::reset_for_test("connected");
            let (_section, widgets) = super::build_oauth_section();
            let ctx = super::OauthSectionCtx {
                state: std::cell::RefCell::new(OauthSectionState::default()),
                widgets,
            };
            let w = &ctx.widgets;
            let rows = |ctx: &super::OauthSectionCtx| -> Vec<(String, String)> {
                let mut out = Vec::new();
                let mut child = ctx.widgets.keys_box.first_child();
                while let Some(c) = child {
                    let label = c
                        .clone()
                        .downcast::<gtk::Label>()
                        .expect("a row is a label");
                    out.push((label.widget_name().to_string(), label.text().to_string()));
                    child = c.next_sibling();
                }
                out
            };

            // Unread: no rows, the loading reason, every control disabled.
            super::render_oauth(&ctx);
            assert!(rows(&ctx).is_empty());
            assert!(w.key_reason.is_visible());
            assert_eq!(
                w.key_reason.text().as_str(),
                super::admin::nest_page::OAUTH_KEYS_LOADING
            );
            for button in [
                &w.rotate_button,
                &w.force_rotate_button,
                &w.secret_force_rotate_button,
            ] {
                assert!(button.is_visible() && !button.is_sensitive());
            }
            assert!(!w.confirm_box.is_visible());
            assert!(!w.status.is_visible());

            // Failed: still no rows — the worded reason instead.
            ctx.state
                .borrow_mut()
                .keys_loaded(OauthKeysRead::Failed("no such kind".into()));
            super::render_oauth(&ctx);
            assert!(rows(&ctx).is_empty());
            assert_eq!(w.key_reason.text().as_str(), "no such kind");

            // Answered: one row per key, signer first, one repeated id.
            ctx.state.borrow_mut().keys_loaded(oauth_ready(2));
            super::render_oauth(&ctx);
            let painted = rows(&ctx);
            assert_eq!(
                painted
                    .iter()
                    .map(|(id, _)| id.as_str())
                    .collect::<Vec<_>>(),
                ["admin-nest-oauth-key-item", "admin-nest-oauth-key-item"]
            );
            assert!(
                painted[0].1.starts_with("kid-0"),
                "the signer is first: {painted:?}"
            );
            assert!(
                !w.key_reason.is_visible(),
                "an answered set owes no reason line"
            );
            assert!(w.rotate_cost.is_visible());
            assert!(w.rotate_button.is_sensitive());
            assert!(w.force_rotate_button.is_sensitive());
            assert!(w.secret_force_rotate_button.is_sensitive());

            // Armed: the confirm trio paints the captured fold.
            ctx.state.borrow_mut().arm(IssuerForcedArm::IssuerKey);
            super::render_oauth(&ctx);
            assert!(w.confirm_box.is_visible());
            let armed = ctx.state.borrow().confirm.clone().expect("armed");
            assert_eq!(
                w.confirm_summary.text().to_string(),
                armed.view.summary.resolve(crate::i18n::strings::lookup)
            );
            assert_eq!(
                w.confirm_button.label().map(|l| l.to_string()),
                Some(
                    armed
                        .view
                        .confirm_label
                        .resolve(crate::i18n::strings::lookup)
                )
            );

            // Confirmed: disarmed, working, controls disabled; then the verdict.
            assert_eq!(
                ctx.state.borrow_mut().press_confirm(),
                Some(IssuerForcedArm::IssuerKey)
            );
            super::render_oauth(&ctx);
            assert!(!w.confirm_box.is_visible());
            assert!(!w.rotate_button.is_sensitive());
            assert_eq!(
                w.status.text().as_str(),
                super::admin::nest_page::OAUTH_WORKING
            );
            ctx.state
                .borrow_mut()
                .done("the verdict".into(), oauth_ready(1));
            super::render_oauth(&ctx);
            assert_eq!(rows(&ctx).len(), 1);
            assert!(w.status.is_visible());
            assert_eq!(w.status.text().as_str(), "the verdict");
            assert!(w.rotate_button.is_sensitive());

            crate::offline_gate::reset_for_test("disconnected");
        });
    }

    /// The web-app origin section's widgets as the page builds them, the
    /// section hidden until the read lands.
    fn web_origin_widgets() -> super::WebOriginWidgets {
        let section = gtk::Box::new(gtk::Orientation::Vertical, 0);
        section.set_visible(false);
        let bundled = gtk::CheckButton::with_label("bundled");
        let central = gtk::CheckButton::with_label("central");
        central.set_group(Some(&bundled));
        super::WebOriginWidgets {
            section,
            bundled,
            central,
            status: gtk::Label::new(None),
            scope: gtk::Label::new(None),
            save: gtk::Button::with_label("save"),
        }
    }

    fn origin_view(
        mode: fauna_client_admin::WebAppOrigin,
        central_live: bool,
    ) -> fauna_client_admin::AdminWebAppOriginView {
        fauna_client_admin::admin_web_app_origin_view(Some(
            &fauna_client_admin::WebAppOriginStatus::project(
                mode,
                Some("example.org"),
                central_live,
            ),
        ))
    }

    /// Today's builds: bundled stored and the central origin not live — no
    /// element of the section is shown (`web-content-hosting.md` § While the
    /// central origin is not live, the choice is not offered, rule 5).
    #[test]
    fn web_origin_bundled_while_central_is_not_live_shows_no_section() {
        crate::testid::run_on_gtk_thread(|| {
            let w = web_origin_widgets();
            let view = origin_view(fauna_client_admin::WebAppOrigin::Bundled, false);
            super::paint_web_app_origin(&w, &view);
            assert!(!w.section.is_visible(), "section shown while not live");
        });
    }

    /// A stored central while not live: the section, the bundled radio and
    /// the save stay as the way back; the central radio is gone, no radio is
    /// marked, and once bundled is picked the save is live.
    #[test]
    fn web_origin_stored_central_while_not_live_offers_only_the_way_back() {
        crate::testid::run_on_gtk_thread(|| {
            let w = web_origin_widgets();
            let view = origin_view(fauna_client_admin::WebAppOrigin::Central, false);
            super::paint_web_app_origin(&w, &view);
            assert!(w.section.is_visible());
            assert!(w.bundled.is_visible() && w.bundled.is_sensitive());
            assert!(
                !w.central.is_visible(),
                "central radio offered while not live"
            );
            assert!(!w.bundled.is_active() && !w.central.is_active());
            assert!(!w.save.is_sensitive(), "nothing marked, nothing to save");
            assert_eq!(
                w.status.text().as_str(),
                view.status.resolve(crate::i18n::strings::lookup)
            );
            w.bundled.set_active(true);
            super::paint_web_app_origin_save(&w, &view);
            assert!(w.save.is_sensitive(), "saving bundled is the way back");
        });
    }

    /// A nest whose central origin is live shows the whole section, both
    /// radios live.
    #[test]
    fn web_origin_live_central_origin_shows_the_whole_section() {
        crate::testid::run_on_gtk_thread(|| {
            let w = web_origin_widgets();
            let view = origin_view(fauna_client_admin::WebAppOrigin::Bundled, true);
            super::paint_web_app_origin(&w, &view);
            assert!(w.section.is_visible());
            assert!(w.central.is_visible() && w.central.is_sensitive());
            assert!(w.bundled.is_active());
            assert!(w.save.is_sensitive());
        });
    }

    /// A nest predating the choice: a feature it does not have, no section.
    #[test]
    fn web_origin_nest_predating_the_choice_shows_no_section() {
        crate::testid::run_on_gtk_thread(|| {
            let w = web_origin_widgets();
            let view = fauna_client_admin::admin_web_app_origin_view(None);
            super::paint_web_app_origin(&w, &view);
            assert!(!w.section.is_visible());
        });
    }
}
