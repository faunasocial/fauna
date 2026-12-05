use adw::prelude::*;
use fauna_protocol::StaleSurfaces;
use fauna_ui_ids as ids;
use gtk::gio;
use gtk::glib;
use std::cell::RefCell;
use std::rc::Rc;

use crate::client::FaunaClient;
use crate::i18n::strings::common;
use crate::i18n::strings::errors;
use crate::i18n::strings::{contacts, events, family, navigation};
use crate::tray;
use crate::views;
use crate::views::conversations;
use crate::views::sidebar::{SidebarItem, build_sidebar};

/// How often the Events page re-lists the encrypted CalDAV store while it is the
/// visible page, so calendars/events written by an *external* CalDAV client
/// (e.g. macOS Calendar talking to the mail-bridge MDA) surface *while the user
/// stays on the page* — not only on navigate-away-and-back or re-login. This is
/// the poll half of events.md § Where logic lives ("`sync_calendar_since`
/// (RFC 6578) poll + a calendar-change push"); the delta-optimised
/// `sync_calendar_since` form and the server push are the follow-on. 10s is
/// perceptibly "quick" without hammering nest for an open, rarely-changing page.
const CALENDAR_POLL_INTERVAL_SECS: u64 = 10;

/// Order-insensitive equality of two row slices keyed by a stable id, used to
/// decide whether a `CalendarsLoaded` / `EventsLoaded` refresh actually changed
/// anything. The Events-page poll re-fetches on a fixed cadence; without this a
/// steady-state poll would destroy and rebuild `calendar-item` / `event-card`
/// widgets (and re-run reminder checks) every interval — flickering the page and
/// racing an in-progress click. Comparing sorted-by-id makes a stable nest reply
/// order irrelevant. Returns true when the slices differ.
fn rows_differ_by_id<T: PartialEq>(a: &[T], b: &[T], id: impl Fn(&T) -> &str) -> bool {
    if a.len() != b.len() {
        return true;
    }
    let mut a: Vec<&T> = a.iter().collect();
    let mut b: Vec<&T> = b.iter().collect();
    a.sort_by(|x, y| id(x).cmp(id(y)));
    b.sort_by(|x, y| id(x).cmp(id(y)));
    a != b
}

// ---------------------------------------------------------------------------
// UiMessage — from background tasks to GTK main thread
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum UiMessage {
    Data(DataMessage),
    Action(ActionResult),
    Realtime(WsEvent),
    /// A deployment-seed custody leg ended with an admin's custody unconfirmed
    /// (`box-recovery.md` § The plane-era recovery floor, (c) The writes): the
    /// text is the shared `fauna_client_config::custody_leg_warning`, already
    /// resolved, and it paints the app-wide `warning-message` banner verbatim —
    /// the same surface and words as tui's `AppEvent::RecoveryCustodyWarning`,
    /// so every app warns in the one shared wording.
    RecoveryCustodyWarning(String),
    /// A later custody-leg run owes no warning: the banner is hidden when it
    /// still shows a custody warning (`fauna_client_config::
    /// is_custody_leg_warning`), and anything painted since stands.
    RecoveryCustodyCleared,
    /// No-op message — used when a callback handles UI inline on the GTK
    /// thread and does not need to route through the normal message handler.
    #[allow(dead_code)]
    Noop,
}

#[derive(Debug, Clone)]
#[allow(dead_code, clippy::large_enum_variant)]
pub enum DataMessage {
    /// The signed-in session exists on this device: posted once by
    /// `launch_authenticated` at the authenticated shell's build, before the
    /// bearer refresh starts, so it runs whether or not the nest answers. Its
    /// arm runs every LOCAL post-auth hook (the session instance, the MLS
    /// engine, the account runtime, the drafts rails) — tui's
    /// `session::establish`. [`Self::AuthSuccess`] carries the network half.
    SessionEstablished {
        actor_id: String,
    },
    /// The bearer is in hand: the NETWORK half of the post-auth hooks (the
    /// WS-RPC connect, the nest reads). Never reached while the nest is down.
    AuthSuccess {
        handle: String,
    },
    AuthFailed {
        error: String,
    },
    /// The nest's pinned deployment identity changed **mid-session**
    /// (`security.md` § Post-auth surfacing, ratified 2026-07-23). Carries no
    /// payload on purpose: the handler re-enters the real launch flow, whose
    /// own `LaunchMachine` re-derives the verdict and — crucially — is the
    /// machine `trust_nest_identity()` needs to act on. A payload here would
    /// invite rendering the surface from a synthesized phase, whose re-trust
    /// button would have no machine to drive and would silently do nothing.
    NestIdentityChanged,
    /// A background silent refresh learned this identity was **succeeded**
    /// (`identity-succession.md` § Propagation → *Own device fleet*). Escalates
    /// to the launch flow, which lands on the identity-import screen. Carries no
    /// payload for the same reason [`Self::NestIdentityChanged`] doesn't: the
    /// handler re-enters the real launch flow, whose own machine re-derives the
    /// verdict and owns the import affordance. The claimed successor is logged
    /// at the point of classification, never rendered from here.
    ///
    /// `actor_id_hex` is the identity the verdict is ABOUT — the actor of the
    /// session whose refresh was refused (`None` when that session's secret
    /// could not derive one). Not rendered either: it lets the stolen-ceremony
    /// hold tell a late verdict on the identity this process has already
    /// adopted a successor for — the retired session's other channels report
    /// theirs a few milliseconds after the ceremony's fold — from a genuine
    /// supersession of the session it serves now (`settings::stolen_hold`).
    IdentitySuperseded {
        actor_id_hex: Option<String>,
    },
    /// The nest stopped signing this signed-in identity in
    /// (`fauna.auth.not_registered`) — suspended or removed mid-session, met by
    /// the supervisor's post-4401 re-mint or a background silent refresh.
    /// Escalates to the launch flow like [`Self::IdentitySuperseded`]; its
    /// re-run challenge earns the same refusal and lands the previously-
    /// signed-in row's surface (`onboarding.md` § App-launch routing).
    SignInRefused,
    /// The nest refused this app's subprotocol (`SubprotocolMismatch`): the
    /// app is too old for it, and the reconnect supervisor stopped for good.
    /// Escalates to the launch flow like [`Self::SignInRefused`]; its re-run
    /// challenge meets the same 426 and lands the needs-update surface
    /// (`version-compatibility.md` § Dimension 4).
    AppOutdated,
    /// The nest was restarted into its degraded needs-update mode while signed
    /// in (`fauna.nest.outdated`, met by the supervisor's re-mint). Escalates to
    /// the launch flow, whose re-run challenge lands the non-retry
    /// `LaunchPhase::NeedsUpdate` (`version-compatibility.md` § Dimension 4).
    NestOutdated,
    /// This account was locked while signed in (`fauna.auth.account_locked`,
    /// met by a background silent refresh; `devices.md` § The locked state).
    /// Escalates to the launch flow like [`Self::SignInRefused`]; its re-run
    /// challenge meets the same refusal and lands the locked surface on a live
    /// machine — the one whose refresh at the unlock time brings the app back.
    AccountLocked,
    MessagesLoaded {
        conversation_id: String,
        messages: Vec<crate::rows::MessageRow>,
    },
    ContactsLoaded {
        contacts: Vec<crate::rows::ContactRow>,
    },
    MemberReviewsLoaded {
        reviews: Vec<fauna_core::data::MemberReview>,
    },
    KnocksLoaded {
        knocks: Vec<crate::rows::KnockRow>,
    },
    /// A knock accept made with no nest rested in the device's outbox: the
    /// knock leaves the local list, no roster row is added (the nest's read
    /// after the drain is the word — account-offline-mutation.md).
    KnockAcceptQueued {
        peer_id: String,
    },
    /// The private contact overlay projection moved (`contacts.md` § The
    /// private overlay): the roster rows and knock senders name people through
    /// it, so both lists repaint from the data already held.
    ContactOverlaysChanged,
    /// Phase two's per-contact link views re-read (`archive-import.md`
    /// § Linking and merging, ruling 8): the Contacts rows repaint their
    /// `contact-archive-*` affordances from them (`archive_glue`'s tick and
    /// the row gestures send it).
    ArchiveLinkViews {
        views: Vec<fauna_archive_import_machine::link::ArchiveLinkView>,
    },
    /// The Events page's calendar read (`ui/events.md` § *No calendar to hold
    /// an event*, rulings 2 and 5): its state (a missing key is *unresolved*)
    /// and the rows of a loaded read.
    CalendarsLoaded {
        read: fauna_client_caldav::CalendarsReadState,
        calendars: Vec<crate::rows::CalendarRow>,
        /// Listed calendars left out because their metadata would not unseal
        /// (`ui/events.md` § *The other calendar writes*, rule 3).
        unreadable: usize,
    },
    /// The Events page's open refused changes (`ui/events.md` § Refused
    /// scheduling changes), re-read on every calendar load.
    RefusedChangesLoaded {
        rows: Vec<crate::views::events::refused_changes::RefusedChangeRow>,
    },
    EventsLoaded {
        /// The calendar these events belong to. The handler replaces only this
        /// calendar's slice of `events_cache` (events are fetched per-calendar),
        /// so the cache accumulates the union across all calendars rather than
        /// being overwritten by whichever per-calendar fetch completed last.
        /// Empty string = a cross-calendar query (e.g. invited events).
        calendar_id: String,
        events: Vec<crate::rows::EventRow>,
    },
    EventAttendeesLoaded {
        event_id: String,
        attendees: Vec<crate::views::events::caldav_backend::CalDavAttendee>,
    },
    /// The actor's CardDAV address books (slice 4b), from `list_addressbooks` +
    /// client-side metadata unseal. Repopulates the Address Book segment's book
    /// picker; the first book is auto-opened.
    AddressbooksLoaded {
        /// The book read's answer: *unresolved* (a missing key included — the
        /// mint is in flight) paints loading, never an empty address book.
        read: fauna_client_carddav::AddressbooksReadState,
        addressbooks: Vec<fauna_client_carddav::AddressbookRow>,
    },
    /// The decoded vCards of one address book, from `query_cards` + client-side
    /// unseal/parse. Repopulates the Address Book segment's card list.
    CardsLoaded {
        /// Hex `addressbook_id` these cards belong to (informational — the read
        /// is whole-book, so the handler replaces the list wholesale).
        addressbook_id: String,
        cards: Vec<fauna_client_carddav::VCardRow>,
    },
    /// A `SearchNav::Contact` deep link's `locate_card_by_uid_hash` resolve
    /// (`FaunaClient::locate_card_by_uid`) — carries BOTH the book-picker rows
    /// and, when found, the holding book's cards + the target `card_id` in one
    /// round trip (`ui/search.md` § Where logic lives → Result navigation).
    /// `open` is `None` when no book holds the `uid_hash` any more.
    CardLocated {
        addressbooks: Vec<fauna_client_carddav::AddressbookRow>,
        /// The holding book's hex id, its cards, and the target card's hex id.
        open: Option<(String, Vec<fauna_client_carddav::VCardRow>, String)>,
    },
    /// The reminder offset for an event, loaded from (or just written to) the
    /// encrypted store's VEVENT `VALARM`. `event_id` is the hex `uid_hash`;
    /// `offset` is the ISO-8601 preset (e.g. `PT1H`) or `None` when no reminder
    /// is set. Drives the two-state reminder control on the detail panel.
    EventReminderLoaded {
        event_id: String,
        offset: Option<String>,
    },
    /// An event card was clicked (or the selection was cleared, e.g. after
    /// delete). Drives the persistent event-detail panel: the handler stores it
    /// in `CalendarViewState::selected_event` and re-renders the panel. This is a
    /// local UI message (no nest round-trip) emitted via `FaunaClient::select_event`.
    EventSelected {
        event: Option<crate::rows::EventRow>,
    },
    SyncFilesLoaded {
        folder: String,
        files: Vec<crate::rows::SyncFileRow>,
    },
    // The Backups page's snapshot half — the folder list, the snapshot list,
    // the detail file list and the check verdict — no longer travels through
    // this channel at all. It is `BackupsMachine` state, painted by the page's
    // own observer render loop (`views/backups/mod.rs`), which is what retired
    // `SnapshotsLoaded` / `SnapshotDetailLoaded` / `SnapshotCheckResult` and
    // the `BackupStatusLoaded` selector-population side effect.
    /// Message-kind snapshots for the `restore-snapshot-select` picker
    /// (`fauna.filesync.snapshot.list`).
    MessageKindSnapshotsLoaded {
        snapshots: Vec<fauna_client_snapshots::filesync::SnapshotSummaryRow>,
    },
    /// Restore-history rows (`fauna.filesync.snapshot.list_restore_history`).
    /// The message loop fires one `fetch_restore_divergence` per row to fill
    /// the per-row banners.
    RestoreHistoryLoaded {
        rows: Vec<fauna_client_snapshots::filesync::RestoreHistoryRow>,
    },
    /// A local restore (`fauna.filesync.snapshot.restore_message_kind`)
    /// completed. `config_present == false` is the reply's one-shot advisory —
    /// the restore proceeded, but the bridge cannot sign in after restart until
    /// the account's configuration is restored too — painted as
    /// `restore-warning` (`docs/goal/ui/backups.md` § Restore from backup
    /// destination). The reply is its only carrier.
    MessageKindRestored {
        config_present: bool,
    },
    /// Divergence rows for one snapshot's restore
    /// (`fauna.filesync.snapshot.list_restore_divergence`) — updates that
    /// row's banner + stores the rows for the forensic modal.
    RestoreDivergenceLoaded {
        snapshot_id: i64,
        rows: Vec<fauna_client_snapshots::filesync::RestoreDivergenceRow>,
    },
    QuotaLoaded {
        quota: serde_json::Value,
    },
    /// The gated-feature plane's transparency read (`feature-limits-section`
    /// — `dynamic-features.md` § Transparency & auditability), already folded
    /// by the shared `FeaturesClient::rows()`.
    FeaturesLoaded {
        rows: Vec<fauna_client_features::FeatureRow>,
    },
    /// One tier's AUTHORED feature documents for the shared
    /// `feature-policy-editor`'s host (`crate::feature_editor`), already folded
    /// by `FeaturesClient::authored_surface`; a failed read is its worded `Err`.
    FeatureLimitsAuthored {
        host: crate::feature_editor::Host,
        result: Result<fauna_client_features::AuthoredSurface, String>,
    },
    /// A feature-limit write landed: its verdict line and the editor re-seeded
    /// from the fresh authored read (`None` when the member is gone).
    FeatureLimitWritten {
        host: crate::feature_editor::Host,
        status: String,
        editor: Option<Box<fauna_client_features::PolicyEditor>>,
    },
    /// The region relay's answers for the declared chain
    /// (`FaunaClient::fetch_region`), folded on the GTK main thread by
    /// `crate::region::apply_replies`. A failed ask rides as its `Err` and is
    /// dropped there (§ Fail posture: a failed fetch writes nothing).
    RegionReplies {
        replies: Vec<(
            fauna_core::region_authority::RegionCode,
            Result<fauna_protocol::region::RegionArtifactGetReply, String>,
        )>,
    },
    /// The nest's self-description (`FaunaClient::fetch_nest_rules`), folded
    /// on the GTK main thread by `crate::nest_rules::apply_info`.
    NestInfoRead {
        info: Box<fauna_protocol::discovery::NestInfoReply>,
    },
    AccountLoaded {
        handle: Option<String>,
    },
    /// Result of a successful silent sign-in (challenge + verify against
    /// `/api/v1/auth/verify`). Carries all three server-data cache
    /// fields so the launch path can refresh handle/domain/tier in one
    /// shot. Triggered from `FaunaClient::silent_sign_in` on startup;
    /// non-success cases (network, 404 unregistered) log and skip
    /// rather than emitting this variant.
    IdentityRefreshed {
        handle: String,
        domain: String,
        tier: String,
    },
    /// The Status page's node leg (`StatusClient::node`, `fauna.nest.info`).
    NodeLegLoaded {
        node: fauna_client_status::NodeLeg,
    },
    InboxModeLoaded {
        mode: String,
    },
    KeyPackageCountLoaded {
        count: u32,
    },
    /// The key-package count read failed. A page-level fact of the Encryption
    /// page (`settings.md` § Errors — `error-message` is page-level; tui's
    /// `encryption_error`), never the app-wide banner: the read fires when the
    /// build-once settings shell mounts, so with the nest unreachable a banner
    /// would stand over every page the user visits afterwards.
    KeyPackageCountFailed {
        error: String,
    },
    HandleChanged {
        new_handle: String,
    },
    /// A fresh read of `recovery-kit-status` off the registration chain
    /// (`settings.md` § Recovery kit — never a local flag, so a kit created on
    /// another device is reflected here). Fired on Settings/Account page build
    /// and on every page-visible refresh.
    RecoveryStatusLoaded {
        result: Result<fauna_client_recovery::RecoveryKitStatus, String>,
    },
    /// A fresh read of the actor's still-`pending` scheduled actions
    /// (`settings.md` § Pending actions). Fired on Settings/Account page
    /// build, on every page-visible refresh, and after either delayed verb
    /// this page hosts (change handle / delete account) completes.
    PendingActionsLoaded {
        result: Result<Vec<fauna_protocol::pending_actions::PendingActionSummary>, String>,
    },
    /// A create/replace/lost ceremony landed. Carries `(secret_hex, status)`:
    /// the minted secret and a no-second-hop status re-read taken inside the
    /// same background task (mirrors tui's `with_status`) — the section
    /// repaints from ONE message, no follow-up fetch, no wall-clock wait
    /// (convention 14). The kit always comes back even when the escrow half
    /// failed — the registration has already landed, and the returned secret
    /// is the only copy in existence. The `fauna://recovery` display URI is
    /// built on the GTK thread (tui's shape too — it needs the handle/actor-id
    /// the async task does not carry), not here.
    RecoveryKitMinted {
        result: Result<(String, fauna_client_recovery::RecoveryKitStatus), String>,
    },
    /// A kit-in-hand repair landed or refused — the pending-window veto or the
    /// no-escrow re-seal. Nothing was minted, so it carries only the status
    /// re-read inside the same task (convention 14), or the failure already
    /// localized by the client method that ran it.
    RecoveryKitRepaired {
        result: Result<fauna_client_recovery::RecoveryKitStatus, String>,
    },
    /// The succession ceremony landed (or refused). `Ok` carries the successor
    /// seed, the identity the account now belongs to, and the pre-switch group
    /// sweep's outcome — the propagation half rides here as a report rather than
    /// as an `Err`, because it can fail without unmaking the succession.
    ///
    /// **Boxed**: `LandedSuccession` is much the largest payload this enum
    /// carries, and this variant is rare. `Debug` on the inner type is
    /// hand-written and redacts the seed — at the instant this message exists,
    /// that seed IS the account and it exists nowhere else in the world.
    RecoverySucceeded {
        outcome: Box<fauna_client_recovery::ceremony::StolenOutcome>,
    },
    /// One report from the post-succession aftermath (`crate::succession_aftermath`),
    /// folded into the Recovery kit section's session cell and repainted.
    AftermathProgress(crate::settings::recovery_kit::AftermathUpdate),
    /// A press of `recovery-kit-sweep-retry-button` came back. `Ok` replaces the
    /// parked sweep with the fresher report; `Err` carries a sentence the shared
    /// projection already chose (three of the retry's four answers ARE the whole
    /// gesture — the press must answer in words).
    SweepRetried {
        result: Result<Box<fauna_client_recovery::ceremony::SweepStatus>, String>,
    },
    /// The relaunch adoption's owed sweep came back. `Ok` carries the report
    /// to park (always one — `SweepRetryAnswer::into_owed_status`) and the
    /// answer's sentence, if it has one; `Err` means nothing ran, and the
    /// obligation is re-armed for `successor`.
    OwedSweepDischarged {
        result: Result<
            (
                Box<fauna_client_recovery::ceremony::SweepStatus>,
                Option<String>,
            ),
            String,
        >,
        successor: String,
    },
    SpamPreferencesLoaded {
        /// `actor_scope::current_generation()` when the read/write was fired; a reply
        /// from before an account switch is dropped at the fold.
        generation: u64,
        prefs: fauna_client_spam::spam::SpamPreferences,
    },
    BridgesLoaded {
        bridges: Vec<fauna_client_bridges::bridges_ui::BridgeStatus>,
    },
    /// The admin's installed plugins (`fauna.plugins.list`).
    PluginsLoaded {
        plugins: Vec<fauna_client_bridges::InstalledPluginRow>,
    },
    /// The account's plugin settings cards (`fauna.plugins.available`).
    PluginCardsLoaded {
        cards: Vec<fauna_client_bridges::PluginCard>,
    },
    /// The connection actor's moderation queue — the union of the server
    /// `fauna.moderation.actions` obligation rows and the client's post-decrypt
    /// local detections, merged + deduped via `fauna_client_moderation::merge_queue`.
    ModerationActionsLoaded {
        rows: Vec<fauna_client_moderation::QueueRow>,
    },
    /// A `dm-message-withheld-badge` tap: open the appeal of the author's queue row
    /// whose `content_id` the badge was matched to (`MessageSnapshot::withheld`).
    OpenWithheldAppeal {
        content_id: String,
    },
    BridgeFollowsLoaded {
        bridge_id: String,
        follows: Vec<fauna_client_bridges::bridges_ui::BridgeFollow>,
    },
    /// The waiting follow requests of a bridge that declares
    /// `supports_follow_requests` (`bridges.md` § Follow requests), already
    /// through the shared `follow_request_row` model.
    BridgeFollowRequestsLoaded {
        bridge_id: String,
        rows: Vec<fauna_client_bridges::FollowRequestRow>,
    },
    /// The guardian gate refused a bridge link / follow with the TYPED
    /// `guardian_approval_required` error (`family-safety.md` § Feed-source
    /// approvals). Carries the `(bridge, operation, target)` triple the grant is
    /// scoped to, so `bridge-source-request-button` is offered for exactly the
    /// refused operation — and still lands on `error-message` (rule (b)).
    FeedSourceRefused {
        bridge_id: String,
        operation: String,
        target: String,
    },
    NotificationsLoaded {
        notifications: Vec<fauna_client_notifications::notifications::NotifItem>,
    },
    /// The Notifications page's per-view read — paints the list and the unread
    /// count like [`Self::NotificationsLoaded`], without the desktop toasts.
    NotificationsPageLoaded {
        notifications: Vec<fauna_client_notifications::notifications::NotifItem>,
    },
    /// The Status page's nest-side "Files Synced" count, from
    /// `fetch_sync_status_summary` — `fauna.sync.files` across every
    /// device-sync folder binding.
    SyncStatusSummaryLoaded {
        files_synced: u64,
    },
    HandleResolved {
        result: serde_json::Value,
    },
    UpdateAvailable {
        version: String,
        url: String,
    },
    /// Open an external URL in the user's default browser (main-thread launch).
    /// Used by the bridge-link OAuth flow to surface a provider's authorize URL
    /// (`fauna.bridges.link` reply `redirect_url`, https only —
    /// `LinkReply::safe_redirect_url`), mirroring web's
    /// `window.location.href = redirect_url`.
    OpenUrl {
        url: String,
    },
    AdminStatusLoaded {
        is_admin: bool,
    },
    /// `fauna.family.status`, read once post-auth — drives the two GATED
    /// family surfaces (`family-safety.md` § App surface): the `family-tab`
    /// sidebar row (any relationship — guardian **or** supervised) and the
    /// global `supervised-indicator` (supervised only). Fails closed: a status
    /// error resolves to `None` / `0` and both surfaces stay hidden
    /// (`FaunaClient::check_family_status`).
    FamilyStatusLoaded {
        /// The guardian's handle, when this account is supervised.
        supervised_by: Option<String>,
        /// How many accounts this account guards.
        ward_count: usize,
        /// Transfer proposals awaiting this account's consent as proposed
        /// guardian — widens the `family-tab` gate (§ Graduation & transfer:
        /// a target with no other family relationship must reach the prompt).
        incoming_transfer_count: usize,
        /// The three client-enforced pillars this read carries, as the SHARED
        /// at-rest record (`family-safety.md` § Content policy, the
        /// unfetched-policy ruling): the guardian content floor, the Guardian
        /// Notify knob, and the screen-time policy. Drives
        /// `content_policy::set_ward_content_policy` /
        /// `set_ward_content_notify` and the `screen-time-lock` overlay, and is
        /// persisted verbatim so the next launch enforces it before its own
        /// read lands.
        ///
        /// ⚠ These three used to ride as separate `Option`s read straight off
        /// `status.policy`, which meant they were gated on the policy DOCUMENT
        /// being present rather than on a guardianship existing — linux relied
        /// on the nest never sending a policy to an unsupervised caller.
        /// `SupervisionSnapshot::from_status` carries that gate itself, so a
        /// reply naming no guardian now yields nothing enforceable here, the
        /// same rule tui applies at its render seam.
        snapshot: fauna_client_family::SupervisionSnapshot,
        /// The supervised viewer's OWN cross-device usage total for their
        /// current local day (family-safety.md § Screen time), from
        /// `status.usage_today_minutes`. Seeds the heartbeat so the first paint
        /// can already evaluate the budget, and is the number the ward's own
        /// read-only summary shows — the same one their guardian sees.
        /// `None` when unsupervised or no daily budget is set.
        usage_today_minutes: Option<u32>,
        /// The caller's OWN policy document (`status.policy`) — folded into
        /// `crate::ward_asks` beside the asks, gated on `supervised_by`, for the
        /// knock rows' `knock-guardian-pending` (`family-safety.md` § App
        /// surface).
        own_policy: Option<fauna_client_family::family::ReachPolicy>,
        /// The supervised caller's OWN pending contact asks
        /// (`status.contact_requests`) and feed-source asks
        /// (`status.feed_requests`) — folded into `crate::ward_asks`, gated on
        /// `supervised_by`, for the refused-send surfaces that read them back
        /// (`family-safety.md` § Child-initiated contact requests → *Ward
        /// transparency*, § Feed-source approvals).
        contact_requests: Vec<fauna_client_family::family::FamilyContactRequestInfo>,
        feed_requests: Vec<fauna_client_family::family::FamilyFeedRequestInfo>,
    },
    /// The admin dashboard's shared card set (`AdminClient::dashboard_snapshot`).
    AdminDashboardLoaded {
        snapshot: fauna_client_admin::AdminDashboardSnapshot,
    },
    /// Typed user page (`fauna.admin.users.list`, via the shared `AdminClient`)
    /// — backs the consolidated `admin-users` Users section.
    /// Replaces the `/admin/api/users` JSON twin. Rides with
    /// every account on the nest (`fauna_client_admin::users_list_all`), the
    /// admin actor pickers' option source, so the page and its pickers land in
    /// one message; `picker_users` is `None` when that read failed, and the
    /// pickers keep the list they had.
    AdminUsersLoaded {
        reply: fauna_client_admin::admin::AdminUsersListReply,
        picker_users: Option<Vec<fauna_client_admin::AdminUser>>,
    },
    /// The defined tiers (`fauna.admin.tiers.list`) — the `admin-users` tier
    /// pickers cycle through these names (the tier is the quota).
    AdminTiersLoaded {
        reply: fauna_client_admin::admin::AdminTiersListReply,
    },
    /// A user's tier was changed / eviction started or cancelled
    /// (`fauna.admin.users.{update,evict,cancel_eviction}` ok) — triggers a users
    /// refetch (at the current page) so the row reflects the new state.
    AdminUserUpdated,
    /// A tier definition's caps were saved (`fauna.admin.tiers.update` ok) —
    /// triggers a tiers refetch so the `admin-settings` rows re-render from the
    /// persisted state (admin.md § 3 — in-place tier-cap editing).
    AdminTierUpdated,
    /// A new tier was defined (`fauna.admin.tiers.create` ok) — clears the
    /// add-a-tier form and refetches `tiers.list` so the new row appears.
    AdminTierAdded,
    /// A tier was removed (`fauna.admin.tiers.delete` ok) — refetches
    /// `tiers.list` so the row disappears.
    AdminTierDeleted,
    /// The calling admin's membership designations (`fauna.admin.membership_tiers.list`
    /// — monetization.md § Pillar 4). One of two sources the membership section
    /// renders from; races `OwnMembershipTierNamesLoaded` (both handlers
    /// re-render, mirroring `refresh_guardian_pickers`).
    AdminMembershipTiersLoaded {
        reply: fauna_client_admin::admin::AdminMembershipTiersListReply,
    },
    /// The calling admin's own subscription tier names
    /// (`fauna.subscriptions.tiers.list`) — the membership section's row set
    /// (one row per owned tier).
    OwnMembershipTierNamesLoaded {
        names: Vec<String>,
    },
    /// A membership designation was set or cleared
    /// (`fauna.admin.membership_tiers.{set,clear}` ok) — triggers a
    /// designations refetch so the row re-renders from persisted state.
    AdminMembershipTierUpdated,
    /// Deployment registration posture (`fauna.setup.status` reply
    /// `registration_mode` raw wire string + `max_free_users`) — seeds the
    /// `admin-users-registration-section` (admin.md § 2 Users → Section 2 —
    /// Registration). `mode` is deliberately the raw wire string, never
    /// pre-parsed: `None` (field absent, a non-conforming nest) and an unrecognized
    /// string (a newer nest) both mean "this client cannot name the posture" and
    /// render the section fully read-only
    /// (`public-mode.md` § Registration Modes + Implementation status today).
    RegistrationModeLoaded {
        mode: Option<String>,
        max_free_users: Option<u64>,
        /// `SetupStatusReply.age_verification_required` — seeds the age
        /// require-knob (`admin-users-registration-age-verification-toggle`).
        age_verification_required: bool,
    },
    /// `fauna.admin.set_registration_mode` succeeded — refetch `setup.status` so
    /// the section re-seeds from the persisted posture (the re-read IS the
    /// confirmation; admin.md § 2 specifies no separate confirmation element).
    RegistrationModeSaved,
    /// Deployment client-facing API serving port (`fauna.setup.status` reply
    /// `serving_port`, default 443) — seeds the `admin-nest-serving-port-input`.
    /// `fronted` (`fauna.setup.status` reply `fronted_by_router`) renders the
    /// field read-only when the nest sits behind the cloud :443 SNI router (the
    /// chosen port is inert there) — nest/common.md § Serving ports.
    NestServingPortLoaded {
        port: u16,
        fronted: bool,
    },
    /// `fauna.admin.set_serving_port` succeeded — refetch `setup.status` so the
    /// `admin-nest-serving-port-input` re-seeds from the persisted port.
    NestServingPortSaved,
    /// The declared region (`fauna.admin.region.get`, folded through
    /// `fauna_client_admin::admin_region_view`) — fills the
    /// `admin-nest-region-*` section (region-blocking.md § Region
    /// determination). Every rendering decision lives in the fold; this app
    /// paints exactly what it hands back.
    NestRegionLoaded {
        view: fauna_client_admin::AdminRegionView,
    },
    /// `fauna.admin.region.set` succeeded (declare or withdraw) — refetch
    /// `fauna.admin.region.get` so the section re-seeds from the persisted
    /// declaration.
    NestRegionSaved,
    /// The web-app origin (`fauna.admin.web_app_origin.get`, or the reply of
    /// `.set`, folded through `fauna_client_admin::admin_web_app_origin_view`) —
    /// fills the `admin-nest-web-app-origin-*` section (`admin.md` § N Nest →
    /// *Web-app origin*). Every rendering decision lives in the fold.
    NestWebAppOriginLoaded {
        view: fauna_client_admin::AdminWebAppOriginView,
    },
    /// The update channel (`fauna.admin.update_channel.get`, or the fresh read
    /// after `.set`, folded through `fauna_client_admin::admin_update_channel_view`)
    /// — fills the `admin-nest-update-channel-*` section (`nest/update-channel.md`
    /// § The UI). Every rendering decision lives in the fold.
    NestUpdateChannelLoaded {
        view: fauna_client_admin::AdminUpdateChannelView,
    },
    /// Host-OS-maintenance state (`fauna.setup.status` `os_*`) — fills the
    /// `nest-os-maintenance-status` line + the `nest-os-updates-count` badge +
    /// gates the `nest-os-restart-now-button` on admin-nest (installers/vps.md
    /// § Host OS Maintenance § 4).
    NestOsMaintenanceLoaded {
        host_status_present: bool,
        security_updates_pending: u32,
        reboot_pending: bool,
    },
    /// `fauna.admin.request_host_restart` succeeded — refetch `setup.status` so
    /// the host-OS-maintenance indicator reflects the requested restart.
    NestHostRestartRequested,
    /// The sidecar-service enable flags (`fauna.admin.services.list`) — the
    /// `admin-service-pairing-toggle` + its status badge on
    /// `admin-nest` (admin.md § N Nest).
    AdminServicesLoaded {
        reply: fauna_client_admin::admin::AdminServicesListReply,
    },
    /// A service flag was flipped (`fauna.admin.services.update` ok) — triggers a
    /// services refetch so the toggle + status reflect the applied state.
    AdminServiceUpdated,
    /// The nest's `fauna-log` ring (`fauna.admin.logs`) — the `admin-logs` page
    /// (observability.md § Surfaces), rendered with the client Logs widget.
    AdminLogsLoaded {
        reply: fauna_client_admin::admin::AdminLogsReply,
    },
    /// One read of the admin audit log section on `admin-logs`
    /// (`fauna_client_admin::audit_log_page`); the error is the page's
    /// `error-message` text.
    AdminAuditLoaded {
        result: Result<fauna_client_admin::AuditLogPage, String>,
    },
    /// Typed invite codes (`fauna.admin.invite_codes.list`) — the `admin-users`
    /// Invite section list. Replaces the `/admin/api/invite-codes` JSON twin.
    AdminInviteCodesLoaded {
        reply: fauna_client_admin::admin::AdminInviteCodesListReply,
    },
    /// A freshly minted invite code (`fauna.admin.invite_codes.create`) — its
    /// `code` is the token the Invite section surfaces copyable (mint-on-empty).
    AdminInviteCodeCreated {
        reply: fauna_client_admin::admin::AdminInviteCodeCreateReply,
    },
    /// An invite code was deleted (`fauna.admin.invite_codes.delete` ok) —
    /// triggers an invite-codes refetch.
    AdminInviteCodeDeleted,
    /// Typed invite requests (`fauna.admin.invite_requests.list`) — the
    /// `admin-users` Pending requests section. Replaces the JSON twin.
    AdminInviteRequestsLoaded {
        reply: fauna_client_admin::admin::AdminInviteRequestsListReply,
    },
    AdminInviteRequestDecided,
    /// Every account's pending admin actions
    /// (`fauna.admin.pending_actions.list`) — the Users hub's pending section.
    AdminPendingActionsLoaded {
        reply: fauna_client_admin::admin::AdminPendingActionsListReply,
    },
    /// An admin pending action was approved or cancelled — triggers a re-list.
    AdminPendingActionDecided,
    /// The deployment's local mail domains (`fauna.bridges.list_local_domains`
    /// over WS-RPC, via the shared `LocalDomainMachine`). Backs the admin
    /// Settings page's email-domains section.
    AdminLocalDomainsLoaded {
        snapshot: fauna_client_mail_settings::local_domains::LocalDomainsSnapshot,
    },
    /// The pending-bridge approval feed (`fauna.bridges.list_pending_bridges`
    /// over WS-RPC, via the shared `BridgeApprovalMachine`). Backs the admin
    /// `admin-bridges-pending` approval page.
    AdminPendingBridgesLoaded {
        snapshot: fauna_client_mail_settings::bridge_approval::BridgeApprovalSnapshot,
        /// Where the list read stands: the sections say loading or failed
        /// before their empty text (`admin.md` § Errors & edge cases).
        read: fauna_core::possibility::ReadState,
    },
    /// The nest-wide custody-hosting registry (`fauna.admin.custody_hosting.list`,
    /// via the shared `AdminHostingClient`). Backs the admin
    /// `admin-custody-hosting` page.
    AdminCustodyHostingLoaded {
        snapshot: views::admin::AdminHostingSnapshot,
    },
    /// The deployment's external mail forwarders + hosted-domain list
    /// (`fauna.bridges.{list_forwarders,list_local_domains}` over WS-RPC, via the
    /// shared `ForwarderMachine`). Backs the admin `admin-aliases` page
    /// (forwarder half — admin.md § 4).
    AdminForwardersLoaded {
        snapshot: fauna_client_mail_settings::forwarders::ForwardersSnapshot,
        /// Where the read stands — the form waits for it (`admin.md` § Errors
        /// & edge cases, *Controls wait for their read*).
        read: fauna_core::possibility::ReadState,
    },
    /// The unified-DNS per-domain record matrix + live verdicts
    /// (`fauna.dns.{list_records,verify_records}` over WS-RPC, via the shared
    /// `DnsManagementMachine`). Backs the admin `admin-dns` page.
    AdminDnsRecordsLoaded {
        snapshot: fauna_client_dns::DnsSnapshot,
    },
    /// An `admin-dns` form's save succeeded: close it and drop what was typed
    /// (the only place an admin-dns form closes after a submit).
    AdminDnsFormSaved {
        form: views::admin::DnsForm,
    },
    /// The enrolled-device roster for one expanded folder row
    /// (`fauna.folders.members.list`), lazy-loaded when the row expands. The
    /// page-level device / folder / conflict lists render off the shared
    /// `DevicesMachine` snapshot directly — only this row-detail read still flows
    /// through a `DataMessage`.
    FolderMembersLoaded {
        name: String,
        members: Vec<fauna_client_folders::folders::FolderMember>,
    },
    /// The cross-user **actor** roster (the owner-side "Shared with" list,
    /// `fauna.folders.members.list_actors`) for one folder — lazy on expand,
    /// eager for already-shared rows, and re-read after a share/remove write.
    /// `channel_id` is the set's derived `ChannelId` (hex) when shared, threaded
    /// through so the row's `folder-member-remove-button`s can address the set;
    /// `None` for an owner-only set (empty roster). See `folders.md` § Sharing.
    FolderActorsLoaded {
        name: String,
        members: Vec<fauna_client_folders::folders::FolderActorMember>,
        channel_id: Option<String>,
    },
    /// The per-set **device-activity** roster (`fauna.folders.devices`) — the
    /// ordinary sync change signal (`label` + `change_count` per device),
    /// distinct from the enrolled-member roster (`FolderMembersLoaded`) and
    /// the cross-user actor roster (`FolderActorsLoaded` above). Lazy on first
    /// expand AND re-fetched on every `fauna.sync.changed` push while the row
    /// stays expanded (`PushEvent::SyncChanged` below) — that live-update path
    /// is the entire point of the feature: it is what makes web's
    /// remote-change nudge e2e-pinnable
    /// (`docs/goal/behavior/file-sync.md` § Implementation status today).
    FolderDevicesLoaded {
        name: String,
        devices: Vec<fauna_client_folders::folders::FolderDevice>,
    },
    /// The per-set **destination places** — this owner's enrolled backup
    /// destinations, each marked attached-or-not for the row's `folder_id`
    /// (`fauna.backup.destination.list`, `docs/goal/behavior/backup-destinations.md`
    /// § Ordinary-folder coverage). Lazy on first expand, and re-sent after
    /// every attach/detach so the section repaints from the nest's own
    /// answer — never an optimistic flip.
    FolderDestinationsLoaded {
        name: String,
        folder_id: i64,
        places: Vec<fauna_client_config::FolderDestinationPlace>,
    },
    /// One of the four folder-row reads above failed for set `name`. Painted on
    /// `error-message` like any failed read, and remembered as that read's own
    /// text so the read's next good answer retires it
    /// (`fauna_devices_machine::RowReadErrors`). `read` is the wire
    /// kind, which is also the banner's prefix.
    FolderRowReadFailed {
        name: String,
        read: &'static str,
        error: String,
    },
    /// The recipient-side **pending folder shares** — the staged ("knocked")
    /// cross-user shares a stranger sent, awaiting accept/decline (the page-level
    /// "Shared with you" section, `folders.md` § Sharing — Recipient side).
    /// A page-level read (not `DevicesMachine` state); fetched on auth +
    /// folders-page-visible + re-fetched after an accept/decline write.
    FolderPendingSharesLoaded {
        shares: Vec<crate::client::PendingShareView>,
    },
    /// The co-present ceremony's group-share surface — pending consent-card
    /// invitations AND the shared sets this device can actually read
    /// (`p2p.md` § Offline share initiation, row 334). A page-level read;
    /// fetched on auth + folders-page-visible, same cadence as
    /// [`Self::FolderPendingSharesLoaded`].
    #[cfg(feature = "p2p-share")]
    GroupSharesLoaded {
        views: crate::offline_share::GroupShareViews,
    },
    /// The ceremony seat bound (or already-bound and handed straight back)
    /// after `offline-share-button` / `offline-receive-button` opened a
    /// panel. Payload-free: the seat sits in the panel state's `SessionSeat`
    /// the bind went through.
    #[cfg(feature = "p2p-share")]
    OfflineShareSeatBound,
    /// The share plane's driver bound — or was handed — this session's seat
    /// (`crate::share_glue`, row 338). Payload-free for the same reason: both
    /// doors go through the one `offline_share::SessionSeat`, so the seat is
    /// the panel's by construction and there is nothing to fold.
    #[cfg(feature = "p2p-share")]
    SharePlaneSeatBound,
    /// A share pump pass changed the transfer surface's state cell
    /// (`fauna_sync_engine::share_glue::SharePlaneState`). Payload-free: the
    /// handler repaints from the fresh cell, and it is posted only on actual
    /// change.
    #[cfg(feature = "p2p-share")]
    SharePlaneChanged,
    /// This side's ceremony progressed — begin / consent / decline all
    /// report through this one variant, mirroring `CeremonyStatus`'s own
    /// single-state shape.
    #[cfg(feature = "p2p-share")]
    OfflineShareProgressed {
        status: fauna_client_capabilities::group_ceremony_view::CeremonyStatus,
    },
    /// A ceremony step failed — the brake refused, the dial failed, or a
    /// consent/decline round-trip errored. The reason rides the Folders
    /// sub-page's own `error-message` (convention 2).
    #[cfg(feature = "p2p-share")]
    OfflineShareFailed {
        message: String,
    },
    /// The account store may have changed — this runtime's own pump changed an
    /// entry a read can answer, or another connection committed (a sibling
    /// same-account instance, the sync agent). Payload-free, posted by
    /// `crate::store_surfaces::watch`; the handler re-drives the OPEN
    /// store-backed surface's own load (`account-runtime.md` § Multi-instance
    /// concurrency → *A runtime's own pump is a source of the notice too*).
    AccountStoreChanged,
    /// The account store is up — posted once per installed runtime by
    /// `crate::account_runtime`'s install arm. Unlike `AccountStoreChanged`
    /// (whose watch seeds silently: assembly is not a change), this is the
    /// edge a read refused not-ready before the store came up waits on; the
    /// handler re-reads it (`crate::settings::account_store_ready`).
    AccountStoreReady,
    /// `fauna.admin.factory_reset` returned the post-reset claim code. The nest
    /// is now restarting into the wipe; the handler tears down the authenticated
    /// session (keeping local credentials — the identity is still valid for the
    /// re-claim) and re-seeds onboarding at the claim-code step with the code
    /// pre-filled (the human never sees it). Carries the re-onboard seed the
    /// client already holds so the handler doesn't re-read libsecret.
    /// See `docs/goal/behavior/mail-bridge-lifecycle.md` § Factory reset.
    FactoryResetComplete {
        claim_code: String,
        nest_url: String,
        secret_hex: String,
        handle: String,
    },
    /// `fauna.admin.factory_reset` failed before the nest exited (the call
    /// errored, so the box is untouched). Surfaced on the admin-settings page.
    FactoryResetFailed {
        error: String,
    },
    /// The post-claim serving enablement had a step the nest refused for good
    /// (`onboarding.md` § 3b *The step completes*): the nest's own sentence(s),
    /// said on the current page's `error-message`.
    ServingEnablementRefused(String),
    /// The deployment-identity rotation confirm's roster read resolved (arm
    /// click → `fauna.admin.admins.list` + a per-admin `fauna.admin.users.get`
    /// join, folded by the shared `seed_rotation_confirm_view`) —
    /// `views::admin::render_seed_rotate` paints it (`admin-nest-seed-rotate-*`,
    /// `box-recovery.md` § Deployment-seed rotation).
    SeedRotateRosterLoaded {
        state: views::admin::SeedRotateConfirmState,
    },
    /// The deployment-seed rotation ceremony's own verdict sentence
    /// (`fauna_client_config::seed_rotation_verdict`) — `predecessor_marked:
    /// false` renders as a *success with a caveat*, never an error, so this is
    /// carried as plain status text rather than routed through
    /// `ActionResult::Failed`.
    SeedRotated {
        status: String,
    },
    /// The outside-app sign-in key set's read (`fauna.oauth.issuer_key_status`,
    /// folded by the shared `AdminClient::issuer_key_status_view`) — the
    /// `admin-nest-oauth-*` section's key rows, or its worded reason line when
    /// the read failed; never a page error (`authorization-server.md` § The
    /// issuer). `views::admin::set_oauth_keys` paints it.
    OauthKeysLoaded {
        keys: views::admin::OauthKeysRead,
    },
    /// An `admin-nest-oauth-*` control's verdict (the shared verdict folds — a
    /// failure is a verdict too, so never `ActionResult::Failed`) and the key
    /// set re-read after it, carried together so the list and the sentence land
    /// in one paint (tui's `Outcome::OauthDone`).
    OauthDone {
        status: String,
        keys: views::admin::OauthKeysRead,
    },
    /// The legal-takedown console's dispatch verdict
    /// (`fauna_client_moderation::takedown_verdict`) — success is the common
    /// case, so this is plain status text, not `error-message` material.
    TakedownSubmitted {
        status: String,
    },
    /// The moderation queue's appeal dispatch resolved — `None` = recorded for
    /// review, `Some(e)` = the error `appeal_verdict` words. Not an
    /// `ActionResult::Failed`: a refused appeal is form feedback on
    /// `appeal-status`, never a page-level `error-message`.
    AppealSubmitted {
        error: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub enum ActionResult {
    Success {
        context: String,
    },
    /// Non-HTTP failure: network error, body read error, token issuance failure.
    /// Rendered as `"{context}: {error}"` — the `context` is a bare prefix (often a
    /// raw RPC method name).
    Failed {
        context: String,
        error: String,
    },
    /// A failure whose message is **already complete and localized** — the caller
    /// resolved a `{message}`-carrying i18n key (`devices::error_share_set(&detail)`)
    /// and there is nothing left to append. Rendered verbatim.
    ///
    /// Use this, not `Failed`, whenever the i18n key carries its own `{message}`:
    /// pairing such a key with `Failed`'s prefix-append would print the detail twice,
    /// and pairing it with a hand-built `format!("{key}: {detail}")` is precisely the
    /// per-app concatenation the copy standard removed (`docs/goal/ui/README.md`
    /// § Copy comprehensibility).
    FailedLocalized {
        message: String,
    },
    /// HTTP 4xx/5xx response from the nest, with its structured `{"error": ...}`
    /// body already deserialized into `message`.
    ApiFailed {
        endpoint: String,
        status: u16,
        message: String,
    },
}

#[derive(Debug, Clone)]
pub enum WsEvent {
    Connected,
    Connecting,
    Disconnected,
    /// Connecting has failed enough times running that the gap is no longer
    /// transient — the indicator says "Cannot connect" instead of an indefinite
    /// "Connecting…". `fauna_ws_substrate::supervisor::ConnectionState::Unreachable`.
    Unreachable,
    /// Fired on every reconnect (a `Connected` after the first connect), distinct
    /// from `Connected` (which also fires on the initial connect). Drives the
    /// snapshot re-hydrate — the feed has no poll backstop. transport.md § Push
    /// events: observers re-pull through their snapshot-refresh path on reconnect.
    Reconnected,
    Push(Box<fauna_client::PushEvent>),
}

// ---------------------------------------------------------------------------
// Application state — shared via Rc<RefCell<...>> on the GTK main thread
// ---------------------------------------------------------------------------

/// Mutable application state that is updated from the polling loop and read
/// by view-update helpers.
#[allow(dead_code)]
#[derive(Default)]
pub struct AppState {
    pub actor_id: String,
    pub handle: String,
    pub node_url: String,
    pub connected: bool,
    /// Contacts from the most recent ContactsLoaded.
    pub contacts: Vec<crate::rows::ContactRow>,
    /// This window's post-succession review roster — the one copy the contacts
    /// badge and the conversations page's member-chip pair both read (the
    /// conversations view is handed this same `Rc` at build), written only by
    /// the `MemberReviewsLoaded` arm (`settings::member_review::Roster`).
    pub member_reviews: Rc<crate::settings::member_review::Roster>,
    /// Phase two's link views from the most recent ArchiveLinkViews — one
    /// per (contact, platform) pair; the Contacts rows paint from them.
    pub archive_views: Vec<fauna_archive_import_machine::link::ArchiveLinkView>,
    /// Incoming knocks from the most recent KnocksLoaded.
    pub knocks: Vec<crate::rows::KnockRow>,
    /// Events from the most recent EventsLoaded.
    pub events: Vec<crate::rows::EventRow>,
    /// Unified notification unread count.
    pub notifications_unread_count: u32,
    /// Sync files from the most recent SyncFilesLoaded.
    pub sync_files: Vec<crate::rows::SyncFileRow>,
    /// MLS encryption manager — created on auth success, `None` before that.
    pub mls: Option<std::sync::Arc<crate::mls::MlsManager>>,
    /// P2P service — created on auth success, `None` before that.
    pub p2p: Option<std::sync::Arc<crate::p2p::P2pService>>,
    /// The recipient-side pending folder shares from the most recent
    /// `FolderPendingSharesLoaded` — cached (not just re-painted) because the
    /// co-present ceremony's group invitations continue the SAME indexed
    /// `folder-pending-share` list (the consent card
    /// "reuses the knock trio"), and the two sources are two independent
    /// async round-trips that must never clobber each other's already-painted
    /// rows. Either handler writes its own cache field, then both call the
    /// one combined [`views::devices_folders::folders::populate_pending_shares`].
    pub folder_pending_shares: Vec<crate::client::PendingShareView>,
    /// The `error-message` texts the folder-row reads put up, so each read's
    /// next good answer retires its own and never a gesture's.
    pub folder_row_read_errors: fauna_devices_machine::RowReadErrors,
    /// The co-present ceremony's group-share surface from the most recent
    /// `GroupSharesLoaded` — see [`Self::folder_pending_shares`] for why this
    /// is cached rather than painted inline.
    #[cfg(feature = "p2p-share")]
    pub group_shares: crate::offline_share::GroupShareViews,
}

// ---------------------------------------------------------------------------
// Widget handles — references to widgets that need dynamic updates
// ---------------------------------------------------------------------------

/// Holds references to widgets that the polling loop must update when new
/// data arrives.
#[allow(dead_code)]
pub struct WidgetHandles {
    // Global connection-status indicator at the top of the sidebar
    // (`connection-status`): live state of the nest WS-RPC connection, driven by
    // the `ConnectionState` watch. Distinct from the per-detail status view's
    // `status_connection_row`.
    pub connection_status_icon: gtk::Image,
    pub connection_status_label: gtk::Label,
    // Global local sync-agent process health indicator (`sync-agent-status`),
    // just below connection-status. Distinct concept: connection-status is the
    // nest WS-RPC link, this is the LOCAL fauna-sync-agent process
    // (sync-agent.md § Local agent health). Driven by a periodic
    // `GetServiceStatus` poll, not a push event (the agent has no health-push
    // channel — see `sync_agent.rs::start_status_poll`).
    pub sync_agent_status_icon: gtk::Image,
    pub sync_agent_status_label: gtk::Label,
    pub sync_agent_status_version_label: gtk::Label,
    pub sync_agent_status_uptime_label: gtk::Label,
    // Status view rows
    pub status_actor_id_row: adw::ActionRow,
    pub status_handle_row: adw::ActionRow,
    pub status_node_url_row: adw::ActionRow,
    pub status_connection_row: adw::ActionRow,
    pub status_tier_row: adw::ActionRow,
    pub status_quota_inbox_row: adw::ActionRow,
    pub status_quota_storage_row: adw::ActionRow,
    pub status_quota_devices_row: adw::ActionRow,
    pub status_quota_section_marker: gtk::Label,
    pub status_quota_inbox_marker: gtk::Label,
    pub status_quota_storage_marker: gtk::Label,
    pub status_quota_devices_marker: gtk::Label,
    pub status_feature_limits_group: adw::PreferencesGroup,
    pub status_feature_limits_rows_box: gtk::Box,
    pub status_feature_limits_section_marker: gtk::Label,
    pub status_region_rows_box: gtk::Box,
    pub status_node_domain_row: adw::ActionRow,
    pub status_node_version_row: adw::ActionRow,
    pub status_files_row: adw::ActionRow,
    pub status_last_sync_row: adw::ActionRow,
    pub status_legs: views::status::LegHandles,

    // Notifications list — rebuilt on every `NotificationsLoaded` (login fetch,
    // `fauna.notification` push, `ResyncRequired`, `Reconnected`), so the page is
    // live while mounted rather than a permanently-empty shell.
    pub notifications_list_box: gtk::ListBox,
    pub notifications_count_badge: gtk::Label,
    /// Per-row destinations of the painted list (the shared decision's answer).
    pub notifications_destinations: views::notifications::Destinations,
    /// `notification-mark-read` / `notification-clear`, their read state and
    /// the bound a clear sends (the newest painted row).
    pub notifications_actions: views::notifications::PageActions,

    // Contacts / knocks lists
    pub knocks_list_box: gtk::ListBox,
    pub contacts_list_box: gtk::ListBox,
    pub find_results_list_box: gtk::ListBox,
    // Roster-filter side-index (actor_id → handle/domain) read by the contacts
    // search filter; refreshed on every `update_contacts_list`.
    pub contacts_filter_index: crate::views::contacts::list::ContactFilterIndex,

    // Address Book segment (CardDAV vCards — slice 4b): the book-picker + card
    // list + detail-pane handles, repopulated on AddressbooksLoaded / CardsLoaded.
    pub address_book: crate::views::contacts::address_book::AddressBookHandles,

    // Events — calendar view handles
    pub events_handles: crate::views::events::EventViewHandles,

    // Page-level Media state machine (the cross-set explorer, content plane) —
    // refreshed on auth, on page-visible, and on the remote-change nudge while
    // the page is on screen. The page renders off its own observer loop; app.rs
    // kicks the initial refresh and the push-driven one.
    pub media_machine: std::sync::Arc<fauna_media_machine::MediaMachine>,
    // The Media page root, so the `PushEvent::SyncChanged` arm can ask GTK
    // whether Media is on screen before re-reading the cross-set aggregate
    // (`views::media::media_page_is_visible`).
    pub media_page: gtk::Box,

    // Bridges list + split view
    pub bridges_list_box: gtk::ListBox,
    pub bridges_plugins: Rc<views::bridges::plugins::PluginsSection>,
    pub bridges_split: adw::NavigationSplitView,
    // Most-recent `fauna.bridges.list` snapshot (id → BridgeStatus), retained so
    // the detail pane renders the metadata-driven link form from `link_modes`.
    pub bridges_snapshot: views::bridges::BridgesSnapshot,
    // `(bridge_id, follows_list)` of the currently-open Bridges-page detail
    // pane, if any — consulted by the `BridgeFollowsLoaded` handler so a
    // `fauna.bridges.list_follows` reply repaints the right widget.
    pub bridges_open_detail:
        Rc<RefCell<Option<(String, views::bridges::detail::BridgeDetailHandles)>>>,

    // Moderation queue list (`moderation-queue`) — repainted on
    // `ModerationActionsLoaded`.
    pub moderation_page: Rc<views::moderation::ModerationPage>,

    // Folder list (peers page) — kept so `FolderMembersLoaded` populates the
    // lazy-loaded member roster into the right expander row.
    pub folder_list_box: gtk::ListBox,

    // Recipient-side "Shared with you" pending-share section (group + inner list),
    // repainted on `FolderPendingSharesLoaded` (a page-level read).
    pub folder_pending_shares_group: adw::PreferencesGroup,
    pub folder_pending_shares_box: gtk::ListBox,

    // The co-present offline-share ceremony's panel widgets + state
    // (`p2p.md` § Offline share initiation, row 334), repainted on
    // `OfflineShareSeatBound` / `OfflineShareProgressed` / `OfflineShareFailed`
    // and read by `FolderPendingSharesLoaded` / `GroupSharesLoaded`'s combined
    // `populate_pending_shares` + `populate_group_invitations` call.
    #[cfg(feature = "p2p-share")]
    pub offline_share: views::devices_folders::folders::OfflineShareHandles,
    #[cfg(feature = "p2p-share")]
    pub offline_share_state: Rc<RefCell<crate::offline_share::OfflineShareState>>,
    // Repaints the ceremony's shared-set `folder-row`s from the scopes half of
    // `GroupSharesLoaded` (`DevicesFoldersHandles::repaint_group_scopes`).
    #[cfg(feature = "p2p-share")]
    pub repaint_group_scopes: views::devices_folders::RepaintGroupScopes,
    // The peer-transfer surface (`p2p.md` § Cross-user shared-set transfer,
    // row 338), repainted on `SharePlaneChanged` from the plane's own state
    // cell — render-only, no gestures.
    #[cfg(feature = "p2p-share")]
    pub share_transfer: views::devices_folders::folders::ShareTransferHandles,

    // Page-level Devices state machine — refreshed on auth + page-visible.
    pub devices_machine: views::devices_folders::WiredDevicesMachine,

    // Page-level community-labeler-catalog state machine (Settings →
    // Personalization + Settings → Community labelers) — refreshed on auth +
    // page-visible.
    pub labeler_catalog_machine:
        std::sync::Arc<fauna_labeler_catalog_machine::LabelerCatalogMachine>,

    // Backups. The snapshot half is `BackupsMachine`-driven and self-painting;
    // app.rs holds only the machine (to refresh it on auth) and the restore
    // half's handles, which keep their own `fauna-client-snapshots` seams.
    pub backups_machine: std::sync::Arc<fauna_backups_machine::BackupsMachine>,
    pub snapshot_file_list_box: gtk::ListBox,
    pub backup_detail_header: adw::HeaderBar,
    pub backups_restore: views::backups::restore::RestoreHandles,

    // Search entry widget (for Ctrl+F focus) — everything else on the Search
    // page is self-managed by `views::search::build_search_view`'s own
    // observer refresh loop (the `SearchManager` paint-shell shape).
    pub search_entry: gtk::SearchEntry,

    // Toast overlay for error/info messages
    pub toast_overlay: adw::ToastOverlay,

    // Persistent banner labels (hidden by default; shown via set_error_message or test agent)
    pub error_label: gtk::Label,
    pub warning_label: gtk::Label,
    pub info_label: gtk::Label,

    // The window itself (for compose dialog)
    pub window: adw::ApplicationWindow,

    // Admin dashboard handles
    pub admin_handles: crate::views::admin::AdminHandles,

    // Sidebar list box — needed to show/hide the gated admin + family rows
    pub sidebar_list_box: gtk::ListBox,

    /// The global `supervised-indicator` header button (family-safety.md
    /// § App surface). Hidden until `FamilyStatusLoaded` reports a guardian.
    pub supervised_indicator: gtk::Button,

    /// The global `screen-time-lock` overlay (family-safety.md § Screen time).
    /// Repainted by `FamilyStatusLoaded`, by every navigation, and by the
    /// one-minute tick; hidden whenever the ward is not locked (and always on
    /// the family page, which stays reachable read-only).
    pub screen_lock_overlay: gtk::Box,

    /// The main content stack — needed here (not just on `MainWindowResult`)
    /// because the lock verdict is page-dependent, so a status read must be
    /// able to ask which page is showing.
    pub content_stack: gtk::Stack,
    /// The Settings sub-stack and its store-backed sub-pages' re-drives — what
    /// the `AccountStoreChanged` handler needs to re-run the open one's load
    /// (`crate::store_surfaces`).
    pub settings_sub_stack: gtk::Stack,
    pub settings_store_resync: Rc<dyn Fn(crate::store_surfaces::StoreSurface)>,
    /// The Backups page's destinations re-read, for the same handler.
    pub backups_destinations_refresh: Rc<dyn Fn()>,
}

impl WidgetHandles {
    /// Rebuild the Status page's `StatusHandles` from the flat widget-handle
    /// fields — the seam every `Data*Loaded` arm that updates a Status row
    /// goes through (`QuotaLoaded`, `NodeLegLoaded`, `SyncStatusSummaryLoaded`),
    /// so a new `StatusHandles` field only needs updating here, not at every
    /// call site (a struct-literal duplicated across arms is exactly how a
    /// field-add silently misses one — `wire-struct-field-breaks-explicit-
    /// construction-sites`).
    fn status_handles(&self) -> views::status::StatusHandles {
        views::status::StatusHandles {
            actor_id_row: self.status_actor_id_row.clone(),
            handle_row: self.status_handle_row.clone(),
            node_url_row: self.status_node_url_row.clone(),
            connection_row: self.status_connection_row.clone(),
            tier_row: self.status_tier_row.clone(),
            quota_inbox_row: self.status_quota_inbox_row.clone(),
            quota_storage_row: self.status_quota_storage_row.clone(),
            quota_devices_row: self.status_quota_devices_row.clone(),
            quota_section_marker: self.status_quota_section_marker.clone(),
            quota_inbox_marker: self.status_quota_inbox_marker.clone(),
            quota_storage_marker: self.status_quota_storage_marker.clone(),
            quota_devices_marker: self.status_quota_devices_marker.clone(),
            feature_limits_group: self.status_feature_limits_group.clone(),
            feature_limits_rows_box: self.status_feature_limits_rows_box.clone(),
            region_rows_box: self.status_region_rows_box.clone(),
            feature_limits_section_marker: self.status_feature_limits_section_marker.clone(),
            node_domain_row: self.status_node_domain_row.clone(),
            node_version_row: self.status_node_version_row.clone(),
            files_row: self.status_files_row.clone(),
            last_sync_row: self.status_last_sync_row.clone(),
            legs: self.status_legs.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Build result
// ---------------------------------------------------------------------------

pub struct MainWindowResult {
    pub window: adw::ApplicationWindow,
    pub state: Rc<RefCell<AppState>>,
    pub widgets: Rc<WidgetHandles>,
    /// The content stack — `visible_child_name()` gives the active sidebar section.
    pub stack: gtk::Stack,
    /// Rebuild the Profile page for a target and show it: `None` = the viewer's
    /// own profile, `Some(hex)` = another actor's, plus the optional home the
    /// open carries. This is *the* way to reach a
    /// specific actor's profile — the page is built per target, so switching the
    /// stack alone always lands on SELF. Handed out so the launch/relaunch paths
    /// can give it to the test-command drain, whose `{"view":"profile",
    /// "actor_id":…}` nav needs the same rebuild the sidebar and the contacts
    /// tap-through get.
    pub open_profile: views::profile::OpenProfile,
}

// ---------------------------------------------------------------------------
// Build the main window
// ---------------------------------------------------------------------------

/// Hard-minimum window size: the shared desktop floor, 320 × 480 scaled units
/// (`docs/goal/ui/README.md` § Navigation model → *Floors*), at the default
/// text scale — the window's own request scales it ([`crate::layout_class::floor_px`]).
/// Also the floor used when clamping a restored geometry to the current
/// monitor, so the two never disagree.
const MIN_WINDOW_WIDTH: i32 = fauna_core::presentation::layout::FLOOR_WIDTH_UNITS as i32;
const MIN_WINDOW_HEIGHT: i32 = fauna_core::presentation::layout::FLOOR_HEIGHT_UNITS as i32;

/// Clamp a restored window size to the current monitor geometry.
///
/// A persisted geometry can be larger than the screen the app now runs on — the
/// state was saved on a bigger display, the user moved monitors, or a Wayland
/// scale-factor quirk inflated the saved `window.width()`. GTK restores
/// `default_width`/`default_height` verbatim with **no** bound to the screen
/// (unlike macOS/Windows, whose window managers re-constrain restored frames),
/// so without this the window opens wider/taller than the display and can't be
/// dragged back to a usable size. Cap each axis at the largest available
/// monitor — we don't yet know which one the window maps onto — leaving a small
/// margin for a panel / CSD shadow, and never below the minimum request. When
/// no monitor is known (headless/CI) the saved size is trusted unchanged.
fn clamp_to_monitor(width: i32, height: i32) -> (i32, i32) {
    let Some(display) = gtk::gdk::Display::default() else {
        return (width, height);
    };
    let monitors = display.monitors();
    let (mut max_w, mut max_h) = (0, 0);
    for i in 0..monitors.n_items() {
        let Some(monitor) = monitors
            .item(i)
            .and_then(|o| o.downcast::<gtk::gdk::Monitor>().ok())
        else {
            continue;
        };
        let geo = monitor.geometry();
        max_w = max_w.max(geo.width());
        max_h = max_h.max(geo.height());
    }
    clamp_dims(width, height, max_w, max_h)
}

/// Pure clamp arithmetic, split out from [`clamp_to_monitor`] so it is
/// unit-testable without a live display. Caps `(width, height)` at 96% of the
/// monitor bounds `(max_w, max_h)` — a margin for a panel / window shadow — and
/// never below the minimum request. `max_w`/`max_h` of 0 (no monitor known)
/// returns the saved size unchanged.
fn clamp_dims(width: i32, height: i32, max_w: i32, max_h: i32) -> (i32, i32) {
    if max_w <= 0 || max_h <= 0 {
        return (width, height); // no usable monitor info — trust the saved size
    }
    let cap_w = ((f64::from(max_w) * 0.96) as i32).max(MIN_WINDOW_WIDTH);
    let cap_h = ((f64::from(max_h) * 0.96) as i32).max(MIN_WINDOW_HEIGHT);
    (
        width.clamp(MIN_WINDOW_WIDTH, cap_w),
        height.clamp(MIN_WINDOW_HEIGHT, cap_h),
    )
}

#[cfg(test)]
mod transport_loss_banner_tests {
    //! A lost connection never takes the app-wide banner ([`is_transport_loss`]),
    //! with or without the `<kind>: ` prefix `ActionResult::Failed` adds; any
    //! other failure still does.
    use super::is_transport_loss;
    use crate::i18n::strings::error::protocol::{DISCONNECTED, TIMEOUT};

    #[test]
    fn a_lost_connection_is_kept_off_the_banner_and_other_failures_are_not() {
        assert!(is_transport_loss(DISCONNECTED));
        assert!(is_transport_loss(&format!(
            "fauna.spam.get_preferences: {DISCONNECTED}"
        )));
        assert!(!is_transport_loss(&format!(
            "fauna.spam.get_preferences: {TIMEOUT}"
        )));
        assert!(!is_transport_loss("fauna.profile.handle.change: taken"));
    }
}

#[cfg(test)]
mod custody_warning_tests {
    //! A later custody-leg run that confirms custody takes down the custody
    //! warning a warned run painted, in linux's words, and nothing else
    //! (`box-recovery.md` § The plane-era recovery floor, *(c)*).
    use super::custody_warning_retires;

    #[test]
    fn the_cleared_mark_retires_only_a_shown_custody_warning() {
        let warning = fauna_client_config::custody_leg_unattempted_warning()
            .resolve(crate::i18n::strings::lookup);
        assert!(custody_warning_retires(true, &warning));
        assert!(!custody_warning_retires(false, &warning));
        assert!(!custody_warning_retires(true, "an unrelated warning"));
    }
}

#[cfg(test)]
mod window_clamp_tests {
    //! Regression for the "window far too wide for the screen" bug: a saved
    //! geometry larger than the current monitor was restored verbatim.
    use super::{MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, clamp_dims};

    #[test]
    fn oversized_saved_geometry_is_capped_to_the_screen() {
        // The exact reported case: 3959×1150 saved (from a larger display),
        // restored on a 1710×1073 screen — must not exceed the screen.
        let (w, h) = clamp_dims(3959, 1150, 1710, 1073);
        assert!(w <= 1710, "width {w} still exceeds the 1710px screen");
        assert!(h <= 1073, "height {h} still exceeds the 1073px screen");
        assert_eq!(w, 1641); // 0.96 * 1710
        assert_eq!(h, 1030); // 0.96 * 1073, below the saved 1150
    }

    #[test]
    fn geometry_within_screen_is_left_unchanged() {
        assert_eq!(clamp_dims(1100, 700, 1710, 1073), (1100, 700));
    }

    #[test]
    fn clamp_never_drops_below_the_minimum_request() {
        // Even a pathologically small monitor yields at least the min size.
        assert_eq!(
            clamp_dims(1100, 700, 300, 200),
            (MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT)
        );
    }

    #[test]
    fn no_monitor_info_trusts_the_saved_size() {
        assert_eq!(clamp_dims(3959, 1150, 0, 0), (3959, 1150));
    }
}

/// Build and return the main application window plus shared state and widget
/// handles. The caller should call `.present()` on `result.window`.
/// Build the signed-in app — in `host`, the window the launch ran in, when
/// there is one (`onboarding.md` § Wizard exit handling → *The wizard becomes
/// the app in place*: its content changes, the window stays), else in a new
/// window.
pub fn build_main_window(
    app: &adw::Application,
    fauna_client: &Rc<FaunaClient>,
    host: Option<adw::ApplicationWindow>,
) -> MainWindowResult {
    let state = Rc::new(RefCell::new(AppState::default()));

    // Load persisted window state (falls back to defaults if file absent).
    let saved_state = crate::window_state::load_window_state().unwrap_or_default();

    // -----------------------------------------------------------------------
    // Content stack — one child per sidebar section
    // -----------------------------------------------------------------------
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.set_transition_duration(150);
    // Size the content area to the VISIBLE page only. A GtkStack is homogeneous
    // by default, so it requests the max width/height over ALL pages — meaning a
    // single wide page (e.g. the calendar, or a page with an over-wide element)
    // forces the whole window wide even while a narrow page is shown. The pages
    // here are deliberately heterogeneous, and AdwClamp already governs the
    // visible content width, so per-page sizing is correct.
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);

    // Conversations — observer-driven, owns its own state via the
    // shared ConversationsManager singleton (linux is in-process Rust).
    // The tokio runtime is passed so the compose bar's send buttons can
    // submit outbound mail through the manager (the SMTP rail is
    // session-registered at AuthSuccess and reads the live self-address
    // cell at send time). The member-review roster is the one exception to
    // "owns its own state": it is this window's, shared with the contacts badge.
    // A room-search post hit opens the feed page's `post_detail` through the
    // relay door (`room-search.md` § The surface → *Opening a hit*). The feed
    // view is built below, so the door is a slot filled once it exists; hits
    // only happen after this function returns.
    #[allow(clippy::type_complexity)]
    let feed_post_detail_from_slot: Rc<RefCell<Option<Rc<dyn Fn(String, Option<String>)>>>> =
        Rc::new(RefCell::new(None));
    let open_room_post: Rc<dyn Fn(String, Option<String>)> = {
        let stack = stack.clone();
        let slot = Rc::clone(&feed_post_detail_from_slot);
        Rc::new(move |post_id: String, home: Option<String>| {
            let open = slot.borrow().clone();
            if let Some(open) = open {
                stack.set_visible_child_name("feed");
                open(post_id, home);
            }
        })
    };
    let conversations_view = conversations::build_conversations_view(
        crate::conversations::manager(),
        Rc::clone(fauna_client),
        fauna_client.runtime_handle(),
        Rc::clone(&state.borrow().member_reviews),
        open_room_post,
    );
    stack.add_named(&conversations_view, Some("conversations"));

    let (
        contacts_view,
        knocks_list_box,
        contacts_list_box,
        find_results_list_box,
        contacts_filter_index,
        address_book,
        switch_to_addressbook_segment,
        switch_to_people_segment,
    ) = views::contacts::build_contacts_view(Rc::clone(fauna_client));
    stack.add_named(&contacts_view, Some("contacts"));

    // Profile — the canonical per-user detail surface (profile.md). Rebuilt per
    // target by `open_profile`: None = the viewer's own profile (SELF, Slice-A
    // author management on the Tiers tab), Some(hex) = another actor's profile by
    // tap-through (Slice-B subscriber-browse offers). The current page's
    // Tiers/offers refresh closure lives in a slot so the on-visible hook + each
    // rebuild drive the live page.
    // `profile-start-dm-button` (OTHER profile) seeds the Conversations
    // new-thread composer (in the profile view) and then switches the content
    // stack to the Conversations page. Stack-only nav — mirrors `open_profile`
    // below, which likewise switches the stack child without syncing the sidebar
    // selection (the sidebar_list isn't built yet at this point anyway).
    let on_open_conversations: Rc<dyn Fn()> = {
        let stack = stack.clone();
        Rc::new(move || stack.set_visible_child_name("conversations"))
    };
    // A Posts-tab card activation opens the feed page's `post_detail` through
    // the door a search result uses (`profile.md` § The Posts tab → *What a row
    // is*). The feed view is built below, so the door is a slot filled once it
    // exists; activations only happen after this function returns.
    #[allow(clippy::type_complexity)]
    let feed_post_detail_slot: Rc<RefCell<Option<Rc<dyn Fn(String)>>>> =
        Rc::new(RefCell::new(None));
    let open_post_from_profile: Rc<dyn Fn(String)> = {
        let stack = stack.clone();
        let slot = Rc::clone(&feed_post_detail_slot);
        Rc::new(move |post_id: String| {
            let open = slot.borrow().clone();
            if let Some(open) = open {
                stack.set_visible_child_name("feed");
                open(post_id);
            }
        })
    };
    // What the page's becoming visible re-reads: the header, the Tiers tab's
    // sections and the Posts tab's author window.
    let on_profile_visible = |handles: views::profile::ProfileHandles| -> Rc<dyn Fn()> {
        Rc::new(move || {
            (handles.refresh_header)();
            (handles.refresh_tiers)();
            (handles.open_posts)();
        })
    };
    let profile_refresh_slot: Rc<RefCell<Rc<dyn Fn()>>> = {
        let (profile_view, profile_handles) = views::profile::build_profile_view(
            fauna_client,
            None,
            None,
            Rc::clone(&on_open_conversations),
            Rc::clone(&open_post_from_profile),
        );
        stack.add_named(&profile_view, Some("profile"));
        Rc::new(RefCell::new(on_profile_visible(profile_handles)))
    };
    let open_profile: views::profile::OpenProfile = {
        let stack = stack.clone();
        let client = Rc::clone(fauna_client);
        let slot = Rc::clone(&profile_refresh_slot);
        let on_open_conversations = Rc::clone(&on_open_conversations);
        let open_post_from_profile = Rc::clone(&open_post_from_profile);
        Rc::new(move |target: Option<String>, home: Option<String>| {
            if let Some(existing) = stack.child_by_name("profile") {
                stack.remove(&existing);
            }
            let (view, handles) = views::profile::build_profile_view(
                &client,
                target,
                home,
                Rc::clone(&on_open_conversations),
                Rc::clone(&open_post_from_profile),
            );
            stack.add_named(&view, Some("profile"));
            *slot.borrow_mut() = on_profile_visible(handles);
            stack.set_visible_child_name("profile");
        })
    };

    views::profile::register_opener(Rc::clone(&open_profile));

    // Re-read the visible profile page when it becomes visible (mirrors the Peers
    // refresh above). The page is observer-free, so a pending subscribe request
    // that arrived while the author was elsewhere surfaces on return. "profile"
    // is not the stack's initial visible child, so this never fires during
    // construction — only on a real nav to the profile page.
    // Every page opens on its first view: an arrival closes the overflow
    // (`crate::presentation`; `ui/README.md` § Offer only what is possible →
    // *The three containers*).
    stack.connect_visible_child_name_notify(|_| crate::presentation::close_every_overflow());
    {
        let slot = Rc::clone(&profile_refresh_slot);
        stack.connect_visible_child_name_notify(move |s| {
            if s.visible_child_name().as_deref() == Some("profile") {
                let refresh = slot.borrow().clone();
                refresh();
            }
        });
    }

    // Tap-through: clicking a contact row opens that actor's profile (the
    // canonical list -> detail nav, profile.md § Relationship to Contacts). The
    // row's widget_name carries the peer actor_id (contacts/list.rs).
    {
        let open_profile = Rc::clone(&open_profile);
        contacts_list_box.connect_row_activated(move |_lb, row| {
            let actor_id = row.widget_name().to_string();
            if !actor_id.is_empty() {
                // Door 3: the row carries the home the contact edge recorded.
                let home = views::contacts::list::home_nest_url_of(&actor_id);
                open_profile(Some(actor_id), home);
            }
        });
    }

    // Devices + Folders now live as Settings sub-pages (built by the settings
    // shell below, off one shared `DevicesMachine`); the former top-level "Peers"
    // stack child + its per-nav refresh are gone. The shell's pages self-refresh
    // the machine on `connect_map` (becoming visible); the initial on-auth load is
    // wired via `widgets.devices_machine` in the AuthSucceeded handler.

    let (events_view, events_handles) = views::events::build_events_view(Rc::clone(fauna_client));
    stack.add_named(&events_view, Some("events"));

    // Build (or rebuild, on re-auth) the process-wide feed manager over the
    // authed nest + the local actor's secret before the Feed view consumes it.
    crate::feed::host::init(fauna_client.nest_rpc().clone(), fauna_client.secret_bytes());
    let (feed_view, feed_handles) = views::feed::build_feed_view(fauna_client);
    stack.add_named(&feed_view, Some("feed"));
    *feed_post_detail_slot.borrow_mut() = Some(feed_handles.open_post_detail.clone());
    *feed_post_detail_from_slot.borrow_mut() = Some(feed_handles.open_post_detail_from.clone());

    // Build (or rebuild, on re-auth) the process-wide search manager before the
    // Search view consumes it — the same one-manager-per-login shape as the
    // feed manager above.
    crate::search::host::init(fauna_client.nest_rpc().clone());

    let bridges_snapshot: views::bridges::BridgesSnapshot = Default::default();
    // Share the very same snapshot with the settings subsystem: the Bluesky
    // page's Linked-account panel renders the "bluesky" provider's link
    // surface off it (ui/atproto.md § Layout & flow) rather than issuing a
    // second `fauna.bridges.list`.
    crate::settings::set_bridges_snapshot(&bridges_snapshot);
    let (bridges_view, bridges_handles) =
        views::bridges::build_bridges_view(fauna_client, Rc::clone(&bridges_snapshot));
    stack.add_named(&bridges_view, Some("bridges"));

    let (media_view, media_handles) = views::media::build_media_view(fauna_client);
    stack.add_named(&media_view, Some("media"));

    let (moderation_view, moderation_handles) =
        views::moderation::build_moderation_view(fauna_client);
    stack.add_named(&moderation_view, Some("moderation"));

    let (backups_view, backups_handles) = views::backups::build_backups_view(fauna_client);
    stack.add_named(&backups_view, Some("backups"));

    let (notifications_view, notifications_handles) =
        views::notifications::build_notifications_view();
    stack.add_named(&notifications_view, Some("notifications"));

    // The Settings shell is a sidebar-swap (settings.md § Navigation model, the
    // desktop shape mirroring admin): `settings_view` is the content (the
    // "settings" stack child — a sub-stack of all settings pages); the rail takes
    // over the split-view sidebar slot while settings shows (wired below via the
    // content-stack visible-child notify). The former standalone status view +
    // the `adw::PreferencesWindow` modal are both gone — status is the shell's
    // first sub-page. `settings_handles.status` carries the live `StatusHandles`
    // the message handlers update (identity / quota / node), threaded into
    // `widgets` exactly as the old standalone status view's were.
    let on_navigate_to_feed: Rc<dyn Fn()> = {
        let stack = stack.clone();
        Rc::new(move || stack.set_visible_child_name("feed"))
    };
    let (settings_view, settings_sidebar, settings_handles) =
        views::settings_shell::build_settings_shell(fauna_client, on_navigate_to_feed);
    stack.add_named(&settings_view, Some("settings"));
    let views::settings_shell::SettingsShellHandles {
        nav_back: settings_nav_back,
        sub_stack: settings_sub_stack,
        status: status_handles,
        devices_folders: devices_folders_handles,
        personalization: personalization_handles,
        store_resync: settings_store_resync,
    } = settings_handles;

    // The admin shell is a sidebar-swap: `admin_view` is the content (the
    // "admin" stack child); `admin_sidebar` is the vertical admin rail that
    // takes over the split-view sidebar slot while admin shows (wired below via
    // the content-stack visible-child notify). admin.md § Navigation model.
    let (admin_view, admin_sidebar, admin_handles) = views::admin::build_admin_view(fauna_client);
    stack.add_named(&admin_view, Some("admin"));
    let admin_sub_stack = admin_handles.sub_stack.clone();

    // The `family` page (family-safety.md § App surface) — an ordinary
    // top-level content-stack child (no sidebar swap), reached from the GATED
    // `family-tab` sidebar row and from the global `supervised-indicator`. The
    // e2e nav protocol passes an unknown canonical view name straight through to
    // the GTK stack child name (`test_agent::canonical_to_gtk`), so the child
    // literally named "family" needs no mapping entry.
    let family_view = views::family::build_family_view(fauna_client);
    stack.add_named(&family_view, Some("family"));

    // The cross-page navigation `search-result-item` activation dispatches
    // into, one per `SearchNav` destination (`ui/search.md` § Where logic
    // lives → Result navigation (deep link)) — see `views::search::SearchNavHandles`.
    let search_nav = views::search::SearchNavHandles {
        stack: stack.clone(),
        open_post_detail: feed_handles.open_post_detail.clone(),
        switch_to_addressbook_segment: Rc::clone(&switch_to_addressbook_segment),
        media_machine: std::sync::Arc::clone(&media_handles.media_machine),
    };
    let (search_view, search_handles) = views::search::build_search_view(fauna_client, search_nav);
    // Search is accessible via Ctrl+F or can be added to sidebar in future.
    // For now, add as a named stack page.
    stack.add_named(&search_view, Some("search"));

    // Start on the last-used section, but never launch *into* a shell you "step
    // into" (Settings / Admin) — see `window_state::initial_sidebar_item`.
    let initial_view = crate::window_state::initial_sidebar_item(&saved_state.sidebar_item);
    stack.set_visible_child_name(&initial_view);

    // Refresh data when navigating to data-driven views. This ensures the
    // list is up-to-date even when changes happened outside the app (e.g.
    // a group created via the API while the app was on another page).
    {
        let client_for_nav = Rc::clone(fauna_client);
        // A fresh arrival on the Backups page must not still be reporting the
        // LAST restore (see the "backups" arm below). tui's plain page refresh
        // already lands `restore-progress` back on its idle prompt because the
        // state is a field its load rewrites; linux's is a label that keeps
        // whatever was last written to it, so the reset has to be explicit.
        let restore_progress_for_nav = backups_handles.restore.progress.clone();
        let restore_warning_for_nav = backups_handles.restore.warning.clone();
        stack.connect_visible_child_name_notify(move |s| {
            if let Some(name) = s.visible_child_name() {
                match name.as_str() {
                    // The Feed page self-refreshes via its `FeedManager` observer
                    // loop + the split's `connect_map` (re-list feeds + reload on
                    // becoming visible) — no nav-handler fetch needed.
                    "feed" => crate::conversations::conv_backend::refresh_archive_comments(),
                    // Refresh the moderation queue (a flag may have landed since
                    // login / last visit — the actions are nest-authoritative).
                    "moderation" => client_for_nav.fetch_moderation_actions(),
                    // The bridge list and, under it, the plugin cards.
                    "bridges" => views::bridges::refresh(&client_for_nav),
                    // Notifications are fetched per view (`notifications.md`
                    // § Persistence — apps hold no durable cache): a row minted
                    // while no push reached this session (an admin's doorbell
                    // rung before they signed in) shows on arrival.
                    "notifications" => client_for_nav.fetch_notifications_for_view(),
                    // Roster, knocks and the review badge — the same door the
                    // test agent's navigate takes (`main.rs`).
                    "contacts" => client_for_nav.refresh_contacts_page(),
                    // The `Archive` rail's imported threads, re-read per visit
                    // so an import finished since login lists there.
                    "conversations" => {
                        crate::conversations::conv_backend::refresh_archive_threads()
                    }
                    // Re-list calendars (which cascades into per-calendar event
                    // fetches) so calendars/events created *outside* the app —
                    // e.g. via the macOS Calendar app talking CalDAV to the MDA
                    // — appear on return to the Events page, not only after a
                    // re-login. The test-agent nav path (`main.rs`) already does
                    // this; the real UI handler had silently omitted it, so e2e
                    // green hid the gap.
                    "events" => client_for_nav.fetch_calendars(),
                    "backups" => {
                        // The snapshot half re-reads itself: the page's
                        // `connect_map` refreshes `BackupsMachine`, which
                        // reloads the folder selector and the selected set's
                        // snapshots. What still needs firing here are the
                        // restore surfaces: history (+ per-row divergence,
                        // fired from the RestoreHistoryLoaded arm) and the
                        // local-snapshot picker.
                        client_for_nav.fetch_restore_history();
                        client_for_nav.fetch_message_kind_snapshots();
                        // Arriving on the page is not the end of a restore: a
                        // stale "Done — restart the bridge." would tell an owner
                        // who has just walked in that something finished while
                        // they were away.
                        restore_progress_for_nav
                            .set_text(crate::i18n::strings::backups::RESTORE_PROGRESS_IDLE);
                        restore_warning_for_nav.set_visible(false);
                    }
                    // The test-agent nav path (`main.rs`) already refreshes
                    // the admin shell on nav; the real sidebar-click path had
                    // silently omitted it, same class of gap as "events"
                    // above — see `FaunaClient::refresh_admin_shell`'s doc
                    // comment for the full fetch list and rationale.
                    "admin" => client_for_nav.refresh_admin_shell(),
                    _ => {}
                }
            }
        });
    }

    // Poll the encrypted CalDAV store while the Events page is the visible child,
    // so a calendar/event created by an *external* CalDAV client (macOS Calendar
    // → mail-bridge MDA → `bridge_caldav_*`) appears *while the user sits on the
    // page*, not only on navigate-away-and-back (the visible-child-notify above)
    // or re-login — the manual-test gap, 2026-06-13. This is the poll half of the
    // goal-doc mechanism (events.md § Where logic lives); it reuses the existing
    // full `fetch_calendars()` re-list, which preserves per-calendar visibility
    // and the selected date/view/open-detail across a refresh
    // (`calendar_sidebar::update_calendar_sidebar` only adds *new* calendars and
    // never clears the selection). The gate on the visible child keeps the poll
    // idle on every other page. The delta-optimised `sync_calendar_since` form +
    // a calendar-change push are the follow-on (events.md § Implementation status
    // today).
    {
        let client_for_poll = Rc::clone(fauna_client);
        let stack_for_poll = stack.clone();
        glib::timeout_add_local(
            std::time::Duration::from_secs(CALENDAR_POLL_INTERVAL_SECS),
            move || {
                if stack_for_poll
                    .visible_child_name()
                    .is_some_and(|n| n.as_str() == "events")
                {
                    client_for_poll.fetch_calendars();
                }
                glib::ControlFlow::Continue
            },
        );
    }

    // The unsent-changes re-read edge (`account-offline-mutation.md` § The
    // offline-mutation contract → *The unsent-changes surface*; tui's
    // `session::spawn_unsent_refresh`): the runtime's generic drain tells the
    // app nothing when it parks or sends an intent, so while the Feed or
    // Conversations page is the visible child, re-read the outbox every
    // `UNSENT_REFRESH_INTERVAL` — the feed manager's like-state projection
    // and the conversations manager's queued own copies, each of which
    // notifies its observer (and so repaints) only when it moved. Both are
    // reads of this device's store: no nest is needed, and none is asked. The
    // Account page's list re-reads itself while mapped
    // (`settings::unsent_changes`).
    {
        let rt = fauna_client.runtime_handle();
        // Weak, and gated on the stack being mapped: a window an account
        // switch replaced stops re-reading, and its tick ends with it.
        let stack_for_unsent = stack.downgrade();
        glib::timeout_add_local(
            crate::settings::unsent_changes::REFRESH_INTERVAL,
            move || {
                let Some(stack) = stack_for_unsent.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if !stack.is_mapped() {
                    return glib::ControlFlow::Continue;
                }
                match stack.visible_child_name().as_deref() {
                    Some("feed") => {
                        if let Some(feed) = crate::feed::host::manager() {
                            rt.spawn(async move {
                                if let Err(why) = feed.refresh_unsent_likes().await {
                                    tracing::debug!("unsent likes not re-read: {why}");
                                }
                            });
                        }
                    }
                    Some("conversations") => {
                        rt.spawn(async move {
                            crate::conversations::manager().refresh_unsent_sends().await;
                        });
                    }
                    _ => {}
                }
                glib::ControlFlow::Continue
            },
        );
    }

    // -----------------------------------------------------------------------
    // Sidebar
    // -----------------------------------------------------------------------
    let stack_for_sidebar = stack.clone();
    let open_profile_for_sidebar = Rc::clone(&open_profile);
    let sidebar_list = build_sidebar(move |item| {
        // The profile row always opens the viewer's OWN profile — rebuild as SELF
        // so a prior tap-through to another actor's profile is reset.
        if item.stack_name() == "profile" {
            open_profile_for_sidebar(None, None);
        } else {
            stack_for_sidebar.set_visible_child_name(item.stack_name());
        }
    });

    // Notifications tap-through (`notifications.md` § Deep-link destinations):
    // a `notification-item` activation routes the shared decision's typed target
    // into the destination page's own gesture. Wired here because the sidebar
    // (the Family gate) exists only from this point.
    views::notifications::connect_row_activation(
        &notifications_handles.list_box,
        &notifications_handles.destinations,
        views::notifications::NotificationNav {
            stack: stack.clone(),
            open_post_detail: feed_handles.open_post_detail.clone(),
            switch_to_people_segment: Rc::clone(&switch_to_people_segment),
            sidebar_list_box: sidebar_list.clone(),
        },
    );
    // `fauna.family.status` can open the Family gate after the first paint:
    // re-derive which rows are controls the moment the row appears.
    if let Some(family_row) = sidebar_list.row_at_index(SidebarItem::ALL.len() as i32 + 1) {
        let list_box = notifications_handles.list_box.clone();
        let destinations = Rc::clone(&notifications_handles.destinations);
        family_row.connect_visible_notify(move |row| {
            views::notifications::sync_activatable(&list_box, &destinations, row.is_visible());
        });
    }

    // Sync sidebar selection to the restored stack page (`initial_view` already
    // mapped shells → the primary view, so this never selects a shell row).
    {
        let initial_index = SidebarItem::ALL
            .iter()
            .position(|i| i.stack_name() == initial_view.as_str())
            .unwrap_or(0);
        if let Some(row) = sidebar_list.row_at_index(initial_index as i32) {
            sidebar_list.select_row(Some(&row));
        }
    }

    // `admin-nav-back` (admin.md § Navigation model): the rail-top button leaves
    // the admin shell back to the non-admin app. Admin is a top-level nav peer
    // (reached via the `admin_pages` nav entry, not nested under Settings), so it
    // lands on the primary view (Conversations) — mirroring `settings-nav-back`
    // below, the parallel "leave shell" affordance. (Was: landed on the Settings
    // shell; corrected so exiting admin returns to the main view, not Settings.)
    {
        let stack_for_back = stack.clone();
        let sidebar_for_back = sidebar_list.clone();
        let conv_index = SidebarItem::ALL
            .iter()
            .position(|i| i.stack_name() == "conversations")
            .unwrap_or(0);
        admin_handles.nav_back.connect_clicked(move |_| {
            stack_for_back.set_visible_child_name("conversations");
            if let Some(row) = sidebar_for_back.row_at_index(conv_index as i32) {
                sidebar_for_back.select_row(Some(&row));
            }
        });
    }

    // `settings-nav-back` (settings.md § Navigation model): the rail-top button
    // leaves the Settings shell back to the non-settings app. Lands on the
    // primary view (Conversations) and syncs the sidebar selection.
    {
        let stack_for_back = stack.clone();
        let sidebar_for_back = sidebar_list.clone();
        let conv_index = SidebarItem::ALL
            .iter()
            .position(|i| i.stack_name() == "conversations")
            .unwrap_or(0);
        settings_nav_back.connect_clicked(move |_| {
            stack_for_back.set_visible_child_name("conversations");
            if let Some(row) = sidebar_for_back.row_at_index(conv_index as i32) {
                sidebar_for_back.select_row(Some(&row));
            }
        });
    }

    let sidebar_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .width_request(200)
        .vexpand(true)
        .child(&sidebar_list)
        .build();

    // Global connection-status indicator pinned to the top of the sidebar —
    // always-visible live state of the nest WS-RPC connection (driven by the
    // `ConnectionState` watch via the WsEvent pump). Starts Disconnected; the
    // first state event updates it.
    let connection_status_icon = gtk::Image::from_icon_name("network-offline-symbolic");
    let connection_status_label = gtk::Label::new(Some(common::DISCONNECTED));
    connection_status_label.set_xalign(0.0);
    crate::testid::set_test_id(&connection_status_label, ids::CONNECTION_STATUS);
    let connection_status_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    connection_status_box.set_margin_top(8);
    connection_status_box.set_margin_bottom(8);
    connection_status_box.set_margin_start(12);
    connection_status_box.set_margin_end(12);
    connection_status_box.append(&connection_status_icon);
    connection_status_box.append(&connection_status_label);

    // Global sync-agent-status indicator, just below connection-status —
    // health of the LOCAL fauna-sync-agent process (sync-agent.md § Local
    // agent health). Starts "Not running"; the first status poll updates it
    // (`sync_agent.rs::start_status_poll`). A dim version/uptime subtitle line
    // sits underneath, populated on the same poll.
    let sync_agent_status_icon = gtk::Image::from_icon_name("emblem-synchronizing-symbolic");
    let sync_agent_status_label =
        gtk::Label::new(Some(crate::i18n::strings::status::sync_agent::NOT_RUNNING));
    sync_agent_status_label.set_xalign(0.0);
    crate::testid::set_test_id(&sync_agent_status_label, ids::SYNC_AGENT_STATUS);
    let sync_agent_status_primary_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    sync_agent_status_primary_box.append(&sync_agent_status_icon);
    sync_agent_status_primary_box.append(&sync_agent_status_label);

    let sync_agent_status_version_label = gtk::Label::new(None);
    sync_agent_status_version_label.set_xalign(0.0);
    sync_agent_status_version_label.add_css_class("dim-label");
    sync_agent_status_version_label.add_css_class("caption");
    crate::testid::set_test_id(
        &sync_agent_status_version_label,
        ids::SYNC_AGENT_STATUS_VERSION,
    );
    let sync_agent_status_uptime_label = gtk::Label::new(None);
    sync_agent_status_uptime_label.set_xalign(0.0);
    sync_agent_status_uptime_label.add_css_class("dim-label");
    sync_agent_status_uptime_label.add_css_class("caption");
    crate::testid::set_test_id(
        &sync_agent_status_uptime_label,
        ids::SYNC_AGENT_STATUS_UPTIME,
    );
    let sync_agent_status_detail_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    sync_agent_status_detail_box.append(&sync_agent_status_version_label);
    sync_agent_status_detail_box.append(&sync_agent_status_uptime_label);

    let sync_agent_status_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sync_agent_status_box.set_margin_bottom(8);
    sync_agent_status_box.set_margin_start(12);
    sync_agent_status_box.set_margin_end(12);
    sync_agent_status_box.append(&sync_agent_status_primary_box);
    sync_agent_status_box.append(&sync_agent_status_detail_box);

    let sidebar_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar_box.append(&sidebar_scroll);

    // Sidebar-swap container: the split-view's sidebar slot holds a Stack with
    // the normal app nav ("main") and the vertical admin rail ("admin"). The
    // admin shell is a sidebar-swap — entering admin replaces the main nav with
    // the admin rail in place (no horizontal sub-tabs, no second rail), which is
    // what removes the admin page's horizontal width pressure (admin.md
    // § Navigation model). The swap is driven below off the content stack's
    // visible-child so it fires for the sidebar Admin row, the test agent's
    // name-based nav, and Ctrl+<n> alike — always keeping `admin-nav-back` shown.
    // Both the admin shell and the settings shell are sidebar-swaps, so the slot
    // holds three rails: "main" (normal nav), "settings", "admin". Entering
    // either shell replaces the main nav with that shell's rail in place.
    let sidebar_stack = gtk::Stack::new();
    // The showing rail asks only its own width: homogeneous, the labelled
    // Settings and Admin rails would hold the medium class's icon rail to
    // their width.
    sidebar_stack.set_hhomogeneous(false);
    sidebar_stack.add_named(&sidebar_box, Some("main"));
    sidebar_stack.add_named(&settings_sidebar, Some("settings"));
    sidebar_stack.add_named(&admin_sidebar, Some("admin"));
    sidebar_stack.set_visible_child_name(match initial_view.as_str() {
        "admin" => "admin",
        "settings" => "settings",
        _ => "main",
    });

    // -----------------------------------------------------------------------
    // OverlaySplitView — sidebar on left, content on right
    // -----------------------------------------------------------------------
    let split_view = adw::OverlaySplitView::new();
    // The global status indicators sit ABOVE the rail stack, not inside the
    // "main" rail, so connection-status and sync-agent-status stay visible on
    // every authenticated page — the settings and admin shells swap the rail
    // but not this chrome (transport-connection.md § Connection-status
    // indicator (app UI)). One widget, one `update_connection_indicator`.
    sidebar_stack.set_vexpand(true);
    let sidebar_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar_column.append(&connection_status_box);
    sidebar_column.append(&sync_agent_status_box);
    sidebar_column.append(&sidebar_stack);
    split_view.set_sidebar(Some(&sidebar_column));
    // The every-page critical-alerts banner sits ABOVE the page stack, so it
    // is visible whatever page shows (critical-alerts.md; ui.yaml `global:`).
    let content_with_alerts = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content_with_alerts.append(&crate::critical_alerts::build_banner());
    // The ward's `screen-time-lock` covers the page stack — deliberately NOT
    // the header bar, so the `supervised-indicator` button stays clickable and
    // the Family page stays reachable read-only while locked (family-safety.md
    // § Screen time). It hides itself on the family page; see `screen_lock`.
    let screen_lock_overlay = crate::screen_lock::build_lock_overlay();
    let stack_overlay = gtk::Overlay::new();
    stack_overlay.set_child(Some(&stack));
    stack_overlay.add_overlay(&screen_lock_overlay);
    stack_overlay.set_vexpand(true);
    content_with_alerts.append(&stack_overlay);
    stack.set_vexpand(true);
    split_view.set_content(Some(&content_with_alerts));
    split_view.set_collapsed(false);

    // Swap the sidebar rail whenever the content stack enters/leaves a shell
    // ("admin" → admin rail, "settings" → settings rail, otherwise the main nav).
    {
        let sidebar_stack = sidebar_stack.clone();
        let lock_for_nav = screen_lock_overlay.clone();
        let settings_sub_stack = settings_sub_stack.clone();
        let admin_sub_stack = admin_sub_stack.clone();
        let sidebar_list_for_nav = sidebar_list.clone();
        stack.connect_visible_child_name_notify(move |s| {
            let rail = match s.visible_child_name().as_deref() {
                Some("admin") => "admin",
                Some("settings") => "settings",
                _ => "main",
            };
            sidebar_stack.set_visible_child_name(rail);
            // Every door into a page moves the main sidebar's selection with it,
            // so the row of a page left by another door stays pressable
            // (`views::sidebar::sync_selection_to_page`).
            if let Some(page) = s.visible_child_name() {
                views::sidebar::sync_selection_to_page(&sidebar_list_for_nav, &page);
            }
            // Entering a shell lands on its canonical entry — Settings → Status,
            // Admin → Dashboard (`docs/goal/ui/README.md` § Navigation model,
            // ratified 2026-08-13): a shell's sub-page is shell state, not session
            // state, so it never survives leaving the shell.
            //
            // This notify IS the nav edge the rule asks for — it fires only when the
            // content stack's visible child actually CHANGES — which gets the rule's
            // two qualifications for free: switching sub-pages within a visit drives
            // the shell's own sub-stack and never reaches here, and the two-element
            // deep link (`{"view":"settings","id":"<page>"}`) seats its sub-page in
            // `main.rs`'s nav patch *after* `set_visible_child_name` fires this, so
            // the deep link still wins.
            //
            // It also puts the reset on the path a HUMAN takes. `main.rs`'s nav patch
            // already resolved a bare `{"view":"admin"}` to the Dashboard, matching
            // macOS + Windows — but only for the test agent, so the sidebar-clicking
            // user kept landing on the stale sub-page and no e2e test could see it
            // (the agent's own nav had already reset what it was about to assert).
            // Sweep 4 in `walk.rs` drives the real sidebar for exactly that reason.
            match rail {
                "settings" => settings_sub_stack
                    .set_visible_child_name(views::settings_shell::CANONICAL_ENTRY),
                "admin" => admin_sub_stack.set_visible_child_name(views::admin::CANONICAL_ENTRY),
                _ => {}
            }
            // The lock is page-dependent (the family page is exempt), so it
            // re-evaluates on every navigation, not just on a status read.
            crate::screen_lock::refresh(&lock_for_nav, s.visible_child_name().as_deref());
            // AFTER the canonical-entry reset above, so re-entering Settings
            // never reads the last visit's `account` sub-page as a visit.
            // Leaving the shell from Account is leaving Account
            // (`settings::stolen_hold::AccountVisit`).
            crate::settings::note_shell_page(rail == "settings");
        });
        crate::settings::note_shell_page(stack.visible_child_name().as_deref() == Some("settings"));
    }

    // Re-evaluate the lock once a minute so a ward already in the app crosses
    // into (or out of) their usage window without needing to navigate.
    crate::screen_lock::start_lock_tick(screen_lock_overlay.clone(), stack.clone());
    // Register the mounted surface so the heartbeat (and anything else that
    // moves the verdict) can repaint without threading both widgets through.
    crate::screen_lock::register_surface(&screen_lock_overlay, &stack);

    // -----------------------------------------------------------------------
    // Header bar with title and sidebar toggle
    // -----------------------------------------------------------------------
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&gtk::Label::new(Some("Fauna"))));

    let toggle_btn = gtk::ToggleButton::new();
    toggle_btn.set_icon_name("sidebar-show-symbolic");
    toggle_btn.set_active(true);
    toggle_btn.set_tooltip_text(Some(common::TOGGLE_SIDEBAR));

    // Bind toggle button to split view.
    let sv = split_view.clone();
    toggle_btn.connect_toggled(move |btn| {
        sv.set_show_sidebar(btn.is_active());
    });

    header.pack_start(&toggle_btn);

    // `supervised-indicator` (ui.yaml `global.elements`) — the permanent,
    // non-dismissable "This account is supervised by X" chrome, present on EVERY
    // authenticated page and navigating to the `family` page
    // (family-safety.md § App surface; § The trust shape invariant 4 —
    // supervision is never silent). Hidden until `fauna.family.status` reports a
    // guardian (`DataMessage::FamilyStatusLoaded`).
    //
    // Placement is the **header bar**, deliberately not the sidebar: the sidebar
    // slot is a `sidebar_stack` that the Settings and Admin shells swap out
    // (below), so a sidebar-only indicator would vanish on exactly the pages a
    // supervised user is most likely to go looking at. The header is outside the
    // split view and shows on every stack child, shells included — the linux peer
    // of the page-level overlay windows used for the same reason.
    let supervised_indicator = gtk::Button::new();
    supervised_indicator.add_css_class("suggested-action");
    supervised_indicator.set_visible(false);
    crate::testid::set_test_id(&supervised_indicator, ids::SUPERVISED_INDICATOR);
    {
        let stack_for_indicator = stack.clone();
        let sidebar_for_indicator = sidebar_list.clone();
        supervised_indicator.connect_clicked(move |_| {
            stack_for_indicator.set_visible_child_name("family");
            // Keep the sidebar selection in step with the page (the gated Family
            // row is the last one — `SidebarItem::from_index`).
            let family_index = SidebarItem::ALL.len() as i32 + 1;
            if let Some(row) = sidebar_for_indicator.row_at_index(family_index) {
                sidebar_for_indicator.select_row(Some(&row));
            }
        });
    }
    header.pack_end(&supervised_indicator);

    // The header cogwheel ("Preferences" → `adw::PreferencesWindow` modal) has
    // been REMOVED. Settings is reached from the left-menu "Settings" item, which
    // swaps in the inline Settings sidebar-swap shell (settings.md § Navigation
    // model); `Ctrl+,` is kept as a shortcut to it (wired below). No modal.

    // -----------------------------------------------------------------------
    // Message banner labels — hidden by default; shown via set_error_message()
    // or the test agent's messages patch.
    // -----------------------------------------------------------------------
    let error_label = gtk::Label::new(None);
    error_label.set_halign(gtk::Align::Fill);
    error_label.set_xalign(0.0);
    error_label.set_wrap(true);
    error_label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    error_label.set_selectable(true);
    error_label.add_css_class("error-banner");
    error_label.set_visible(false);
    crate::testid::set_test_id(&error_label, ids::ERROR_MESSAGE);

    // `notification-mark-read` resets the badge; `notification-clear` deletes
    // every row up to the newest one painted. Each press first asks its shared
    // answer and refuses onto `error-message` (`notifications.md` § Errors &
    // edge cases, *The page-wide actions wait on the first read*).
    {
        let badge = notifications_handles.count_badge.clone();
        let client = Rc::clone(fauna_client);
        notifications_handles.actions.connect(
            &error_label,
            move || badge.set_text(&crate::i18n::strings::common::unread_count("0")),
            move |bound| client.clear_notifications(bound),
        );
    }

    let warning_label = gtk::Label::new(None);
    warning_label.set_halign(gtk::Align::Fill);
    warning_label.set_xalign(0.0);
    warning_label.set_wrap(true);
    warning_label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    warning_label.set_selectable(true);
    warning_label.add_css_class("warning-banner");
    warning_label.set_visible(false);
    crate::testid::set_test_id(&warning_label, ids::WARNING_MESSAGE);

    let info_label = gtk::Label::new(None);
    info_label.set_halign(gtk::Align::Fill);
    info_label.set_xalign(0.0);
    info_label.set_wrap(true);
    info_label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    info_label.set_selectable(true);
    info_label.add_css_class("info-banner");
    info_label.set_visible(false);
    crate::testid::set_test_id(&info_label, ids::INFO_MESSAGE);

    // The report acknowledgement (`report-status` — moderation.md
    // § User-initiated reporting → What the reporter is told): present only
    // after a landed send, OUTSIDE the closed sheet, until the next sheet opens.
    let report_status_label = gtk::Label::new(None);
    report_status_label.set_halign(gtk::Align::Fill);
    report_status_label.set_xalign(0.0);
    report_status_label.set_wrap(true);
    report_status_label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    report_status_label.set_selectable(true);
    report_status_label.add_css_class("info-banner");
    report_status_label.set_visible(false);
    crate::testid::set_test_id(&report_status_label, ids::REPORT_STATUS);
    crate::report::register_banners(&error_label, &report_status_label);

    // Wrap split_view and banner labels in a vertical box so banners
    // appear at the top of the content area, below the header bar.
    let content_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content_box.append(&error_label);
    content_box.append(&warning_label);
    content_box.append(&info_label);
    content_box.append(&report_status_label);
    // The nest's one-line changed notice (`nest-rules.md` § A change is
    // announced) — no element id of its own; a way to the rules surface.
    content_box.append(&crate::nest_rules::build_notice());
    content_box.append(&split_view);

    // -----------------------------------------------------------------------
    // Toast overlay — wraps the main content so toasts appear
    // -----------------------------------------------------------------------
    let toast_overlay = adw::ToastOverlay::new();

    // -----------------------------------------------------------------------
    // Toolbar view wrapping header + content box
    // -----------------------------------------------------------------------
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content_box));

    toast_overlay.set_child(Some(&toolbar));

    // -----------------------------------------------------------------------
    // Layout class — the window's one width observer and the shell's shape per
    // class (`docs/goal/ui/README.md` § Navigation model; `layout_class.rs`)
    // -----------------------------------------------------------------------
    // The compact bar: Conversations / Feed / Contacts / More. Each entry goes
    // through the sidebar's own row selection, the one nav door every page
    // already takes; More opens the hub page.
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.set_homogeneous(true);
    bar.add_css_class("toolbar");
    bar.set_visible(false);
    let select_item = {
        let sidebar_list = sidebar_list.clone();
        move |item: SidebarItem| {
            let index = (0..=SidebarItem::ALL.len() + 1)
                .find(|i| SidebarItem::from_index(*i) == Some(item))
                .unwrap_or(0);
            if let Some(row) = sidebar_list.row_at_index(index as i32) {
                sidebar_list.unselect_all();
                sidebar_list.select_row(Some(&row));
            }
        }
    };
    let bar_entry = |icon: &str, label: &str, id: &str| {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 2);
        content.append(&gtk::Image::from_icon_name(icon));
        let text = gtk::Label::new(Some(label));
        text.add_css_class("caption");
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.append(&text);
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.set_child(Some(&content));
        crate::testid::set_test_id(&button, id);
        button
    };
    for item in [
        SidebarItem::Conversations,
        SidebarItem::Feed,
        SidebarItem::Contacts,
    ] {
        let button = bar_entry(item.icon_name(), item.label(), item.tab_widget_name());
        let select_item = select_item.clone();
        button.connect_clicked(move |_| select_item(item));
        bar.append(&button);
    }
    {
        let button = bar_entry("view-more-symbolic", common::MORE, ids::MORE_TAB);
        let stack = stack.clone();
        button
            .connect_clicked(move |_| stack.set_visible_child_name(crate::layout_class::MORE_PAGE));
        bar.append(&button);
    }
    content_with_alerts.append(&bar);

    // The More hub: `more-view` and one `{page}-tab` row per destination the
    // bar does not carry (the gated Admin and Family sit inside Settings in
    // compact — ui.yaml `navigation.gated_tabs`).
    {
        let hub = gtk::Box::new(gtk::Orientation::Vertical, 12);
        hub.set_margin_top(12);
        hub.set_margin_bottom(12);
        hub.set_margin_start(12);
        hub.set_margin_end(12);
        let heading = gtk::Label::new(Some(common::MORE));
        heading.add_css_class("title-2");
        heading.set_xalign(0.0);
        crate::testid::set_test_id(&heading, ids::MORE_VIEW);
        hub.append(&heading);
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        let destinations: Vec<SidebarItem> = SidebarItem::ALL
            .into_iter()
            .filter(|item| crate::layout_class::is_more_destination(item.stack_name()))
            .collect();
        for item in &destinations {
            let row = adw::ActionRow::builder()
                .title(item.label())
                .activatable(true)
                .build();
            row.add_prefix(&gtk::Image::from_icon_name(item.icon_name()));
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            crate::testid::set_test_id(&row, item.tab_widget_name());
            list.append(&row);
        }
        let select_item = select_item.clone();
        list.connect_row_activated(move |_, row| {
            if let Some(item) = destinations.get(row.index() as usize) {
                select_item(*item);
            }
        });
        hub.append(&list);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&hub)
            .vexpand(true)
            .build();
        stack.add_named(&scroll, Some(crate::layout_class::MORE_PAGE));
    }

    // `more-back-button`: a More destination's way back to the hub, in the
    // header while the window is compact.
    let more_back = gtk::Button::from_icon_name("go-previous-symbolic");
    more_back.set_tooltip_text(Some(common::BACK));
    more_back.set_visible(false);
    crate::testid::set_test_id(&more_back, ids::MORE_BACK_BUTTON);
    {
        let stack = stack.clone();
        more_back
            .connect_clicked(move |_| stack.set_visible_child_name(crate::layout_class::MORE_PAGE));
    }
    header.pack_start(&more_back);

    // The indicators' slot in the page column, for the classes whose sidebar
    // carries no labels.
    let page_status_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page_status_slot.set_visible(false);
    content_with_alerts.prepend(&page_status_slot);

    // The gated `admin-tab` / `family-tab` on the Settings root in compact
    // (ui.yaml `navigation.gated_tabs`), under the rail's way back and above
    // its sub-page rows; each follows its sidebar row's gate.
    let compact_gated =
        views::sidebar::build_compact_gated_entries(&sidebar_list, select_item.clone());
    settings_sidebar.insert_child_after(&compact_gated, settings_sidebar.first_child().as_ref());

    let shell = Rc::new(crate::layout_class::Shell {
        split: split_view.clone(),
        sidebar_column: sidebar_column.clone(),
        // The list inside the "main" rail, never the rail itself: a GtkStack whose
        // visible child is hidden switches to another child (the Settings rail).
        main_nav: sidebar_scroll.clone().upcast(),
        sidebar_scroll: sidebar_scroll.clone(),
        sidebar_list: sidebar_list.clone(),
        status: vec![
            connection_status_box.clone().upcast(),
            sync_agent_status_box.clone().upcast(),
        ],
        page_status_slot,
        bar,
        toggle: toggle_btn.clone(),
        more_back,
        stack: stack.clone(),
        compact_gated: compact_gated.upcast(),
        class: std::cell::Cell::new(crate::layout_class::current()),
    });
    {
        let shell = Rc::clone(&shell);
        stack.connect_visible_child_name_notify(move |_| shell.page_changed());
    }
    for sub_stack in [&settings_sub_stack, &admin_sub_stack] {
        let shell = Rc::clone(&shell);
        sub_stack.connect_visible_child_name_notify(move |_| shell.shell_row_chosen());
    }
    let layout_watch = {
        let shell = Rc::clone(&shell);
        crate::layout_class::WidthWatch::wrap(&toast_overlay, move |class| shell.apply(class))
    };
    let (floor_width, floor_height) = crate::layout_class::floor_px();

    // -----------------------------------------------------------------------
    // Window
    // -----------------------------------------------------------------------
    // Restore the saved size, but never larger than the current screen — a
    // stale geometry from a bigger display would otherwise open off-screen-wide.
    let (win_width, win_height) = clamp_to_monitor(saved_state.width, saved_state.height);
    let window = match host {
        Some(host) => {
            host.set_title(Some("Fauna"));
            host.set_resizable(true);
            host.set_size_request(floor_width, floor_height);
            host.set_default_size(win_width, win_height);
            crate::window_host::host_content(&host, &layout_watch);
            host
        }
        None => adw::ApplicationWindow::builder()
            .application(app)
            .title("Fauna")
            .default_width(win_width)
            .default_height(win_height)
            .width_request(floor_width)
            .height_request(floor_height)
            .content(&layout_watch)
            .build(),
    };
    // Sign-out targets this widget_name when it iterates `app.windows()` to
    // tear the authenticated UI down.
    window.set_widget_name("fauna-main-window");
    crate::window_host::set_root_surface(&window, fauna_e2e_agent::ROOT_SURFACE_APP);

    // -----------------------------------------------------------------------
    // Keyboard shortcuts: Ctrl+1 through Ctrl+8 switch sidebar sections
    // -----------------------------------------------------------------------
    let shortcut_controller = gtk::ShortcutController::new();
    shortcut_controller.set_scope(gtk::ShortcutScope::Managed);

    for (i, item) in SidebarItem::ALL.iter().enumerate() {
        if i >= 9 {
            break; // GTK only supports single-digit shortcuts (<Control>1 through <Control>9)
        }
        let trigger_str = format!("<Control>{}", i + 1);
        let trigger =
            gtk::ShortcutTrigger::parse_string(&trigger_str).expect("valid shortcut trigger");

        let stack_ref = stack.clone();
        let sidebar_ref = sidebar_list.clone();
        let stack_name = item.stack_name().to_string();

        let action = gtk::CallbackAction::new(move |_widget, _args| {
            stack_ref.set_visible_child_name(&stack_name);
            // Also update sidebar selection to match.
            if let Some(row) = sidebar_ref.row_at_index(i as i32) {
                sidebar_ref.select_row(Some(&row));
            }
            glib::Propagation::Stop
        });

        let shortcut = gtk::Shortcut::new(Some(trigger), Some(action));
        shortcut_controller.add_shortcut(shortcut);
    }

    // Ctrl+N — start new conversation in the in-pane recipient picker.
    {
        let trigger =
            gtk::ShortcutTrigger::parse_string("<Control>n").expect("valid shortcut trigger");
        let action = gtk::CallbackAction::new(move |_widget, _args| {
            crate::conversations::manager().start_new_conversation();
            glib::Propagation::Stop
        });
        let shortcut = gtk::Shortcut::new(Some(trigger), Some(action));
        shortcut_controller.add_shortcut(shortcut);
    }

    // Ctrl+, — open Settings (navigate the content stack to the inline Settings
    // shell; the sidebar rail swaps via the content-stack notify). Replaces the
    // removed `adw::PreferencesWindow` modal.
    {
        let trigger =
            gtk::ShortcutTrigger::parse_string("<Control>comma").expect("valid shortcut trigger");
        let stack_ref = stack.clone();
        let sidebar_ref = sidebar_list.clone();
        let settings_index = SidebarItem::ALL
            .iter()
            .position(|i| i.stack_name() == "settings")
            .unwrap_or(0);
        let action = gtk::CallbackAction::new(move |_widget, _args| {
            stack_ref.set_visible_child_name("settings");
            if let Some(row) = sidebar_ref.row_at_index(settings_index as i32) {
                sidebar_ref.select_row(Some(&row));
            }
            glib::Propagation::Stop
        });
        let shortcut = gtk::Shortcut::new(Some(trigger), Some(action));
        shortcut_controller.add_shortcut(shortcut);
    }

    // Ctrl+W — close window (hide-to-tray when enabled, otherwise quit).
    {
        let trigger =
            gtk::ShortcutTrigger::parse_string("<Control>w").expect("valid shortcut trigger");
        let win_ref = window.clone();
        let action = gtk::CallbackAction::new(move |_widget, _args| {
            if tray::should_hide_to_tray() {
                win_ref.set_visible(false);
            } else {
                win_ref.close();
            }
            glib::Propagation::Stop
        });
        let shortcut = gtk::Shortcut::new(Some(trigger), Some(action));
        shortcut_controller.add_shortcut(shortcut);
    }

    // Ctrl+K — open Quick Switcher dialog.
    {
        let trigger =
            gtk::ShortcutTrigger::parse_string("<Control>k").expect("valid shortcut trigger");
        let win_ref = window.clone();
        let action = gtk::CallbackAction::new(move |_widget, _args| {
            let qs = build_quick_switcher(&win_ref);
            qs.present();
            glib::Propagation::Stop
        });
        let shortcut = gtk::Shortcut::new(Some(trigger), Some(action));
        shortcut_controller.add_shortcut(shortcut);
    }

    // Ctrl+F — switch to Search view and focus the search entry.
    // We can't capture search_entry here (built after shortcuts), so we
    // store a clone in a Cell that is filled in after build.
    let search_entry_cell: Rc<RefCell<Option<gtk::SearchEntry>>> = Rc::new(RefCell::new(None));
    {
        let trigger =
            gtk::ShortcutTrigger::parse_string("<Control>f").expect("valid shortcut trigger");
        let stack_ref = stack.clone();
        let sidebar_ref = sidebar_list.clone();
        let entry_cell = Rc::clone(&search_entry_cell);
        let action = gtk::CallbackAction::new(move |_widget, _args| {
            stack_ref.set_visible_child_name("search");
            // Deselect all sidebar rows since search isn't a sidebar item.
            sidebar_ref.unselect_all();
            // Grab focus on the search entry if available.
            if let Some(entry) = entry_cell.borrow().as_ref() {
                entry.grab_focus();
            }
            glib::Propagation::Stop
        });
        let shortcut = gtk::Shortcut::new(Some(trigger), Some(action));
        shortcut_controller.add_shortcut(shortcut);
    }

    // Ctrl+Shift+H — hide window to system tray. Only honoured when a tray host
    // is present to restore from; otherwise hiding would strand the window.
    {
        let trigger = gtk::ShortcutTrigger::parse_string("<Control><Shift>h")
            .expect("valid shortcut trigger");
        let win_ref = window.clone();
        let action = gtk::CallbackAction::new(move |_widget, _args| {
            if tray::tray_host_available() {
                win_ref.set_visible(false);
            }
            glib::Propagation::Stop
        });
        let shortcut = gtk::Shortcut::new(Some(trigger), Some(action));
        shortcut_controller.add_shortcut(shortcut);
    }

    // Escape — minimize to tray when close-to-tray is enabled.
    {
        let trigger = gtk::ShortcutTrigger::parse_string("Escape").expect("valid shortcut trigger");
        let win_ref = window.clone();
        let action = gtk::CallbackAction::new(move |_widget, _args| {
            if tray::should_hide_to_tray() {
                win_ref.set_visible(false);
                glib::Propagation::Stop
            } else {
                // Close-to-tray off, or no tray host to restore from — Escape
                // does nothing (never hide with no way back).
                glib::Propagation::Proceed
            }
        });
        let shortcut = gtk::Shortcut::new(Some(trigger), Some(action));
        shortcut_controller.add_shortcut(shortcut);
    }

    window.add_controller(shortcut_controller);

    // -----------------------------------------------------------------------
    // Assemble widget handles
    // -----------------------------------------------------------------------
    // Fill in the search entry cell now that we have the handle.
    *search_entry_cell.borrow_mut() = Some(search_handles.search_entry.clone());

    let widgets = Rc::new(WidgetHandles {
        connection_status_icon,
        connection_status_label,
        sync_agent_status_icon,
        sync_agent_status_label,
        sync_agent_status_version_label,
        sync_agent_status_uptime_label,
        status_actor_id_row: status_handles.actor_id_row,
        status_handle_row: status_handles.handle_row,
        status_node_url_row: status_handles.node_url_row,
        status_connection_row: status_handles.connection_row,
        status_tier_row: status_handles.tier_row,
        status_quota_inbox_row: status_handles.quota_inbox_row,
        status_quota_storage_row: status_handles.quota_storage_row,
        status_quota_devices_row: status_handles.quota_devices_row,
        status_quota_section_marker: status_handles.quota_section_marker,
        status_quota_inbox_marker: status_handles.quota_inbox_marker,
        status_quota_storage_marker: status_handles.quota_storage_marker,
        status_quota_devices_marker: status_handles.quota_devices_marker,
        status_feature_limits_group: status_handles.feature_limits_group,
        status_feature_limits_rows_box: status_handles.feature_limits_rows_box,
        status_feature_limits_section_marker: status_handles.feature_limits_section_marker,
        status_region_rows_box: status_handles.region_rows_box,
        status_node_domain_row: status_handles.node_domain_row,
        status_node_version_row: status_handles.node_version_row,
        status_files_row: status_handles.files_row,
        status_last_sync_row: status_handles.last_sync_row,
        status_legs: status_handles.legs,
        notifications_list_box: notifications_handles.list_box,
        notifications_count_badge: notifications_handles.count_badge,
        notifications_destinations: notifications_handles.destinations,
        notifications_actions: notifications_handles.actions,
        knocks_list_box,
        contacts_list_box,
        find_results_list_box,
        contacts_filter_index,
        address_book,
        events_handles,
        bridges_list_box: bridges_handles.list_handles.list_box,
        bridges_plugins: bridges_handles.plugins,
        bridges_split: bridges_handles.split,
        bridges_snapshot,
        bridges_open_detail: bridges_handles.open_detail,
        moderation_page: moderation_handles.page,
        folder_list_box: devices_folders_handles.folder_list_box,
        folder_pending_shares_group: devices_folders_handles.pending_shares_group,
        folder_pending_shares_box: devices_folders_handles.pending_shares_box,
        #[cfg(feature = "p2p-share")]
        offline_share: devices_folders_handles.offline_share,
        #[cfg(feature = "p2p-share")]
        offline_share_state: devices_folders_handles.offline_share_state,
        #[cfg(feature = "p2p-share")]
        repaint_group_scopes: devices_folders_handles.repaint_group_scopes,
        #[cfg(feature = "p2p-share")]
        share_transfer: devices_folders_handles.share_transfer,
        devices_machine: devices_folders_handles.devices_machine,
        labeler_catalog_machine: personalization_handles.labeler_catalog_machine,
        media_machine: media_handles.media_machine,
        media_page: media_handles.media_page,
        backups_machine: backups_handles.machine,
        snapshot_file_list_box: backups_handles.snapshot_file_list_box,
        backup_detail_header: backups_handles.detail_header,
        backups_restore: backups_handles.restore,
        backups_destinations_refresh: backups_handles.destinations_refresh,
        search_entry: search_handles.search_entry,
        toast_overlay,
        error_label,
        warning_label,
        info_label,
        window: window.clone(),
        admin_handles,
        sidebar_list_box: sidebar_list.clone(),
        supervised_indicator,
        screen_lock_overlay,
        content_stack: stack.clone(),
        settings_sub_stack: settings_sub_stack.clone(),
        settings_store_resync,
    });

    // `snapshot-check-button` is wired inside the Backups page itself now: it
    // dispatches `BackupsMachine::check`, which knows the selected set and
    // whose reply drives both the verdict surface and each row's derived
    // integrity. Reaching in from here to read a dropdown was the shape that
    // made the check a page-external gesture with its own busy story.

    MainWindowResult {
        window,
        state,
        widgets,
        stack,
        open_profile,
    }
}

// ---------------------------------------------------------------------------
// Handle incoming UiMessages — called from the polling loop in main.rs
// ---------------------------------------------------------------------------

/// Process a single `UiMessage`, updating `AppState` and the live widgets.
pub fn handle_ui_message(
    msg: &UiMessage,
    state: &Rc<RefCell<AppState>>,
    widgets: &Rc<WidgetHandles>,
    fauna_client: &Rc<FaunaClient>,
) {
    match msg {
        UiMessage::Data(data_msg) => match data_msg {
            DataMessage::SessionEstablished { actor_id } => {
                // The LOCAL half of the session's post-auth hooks: everything that reads
                // only this device's state, run once per signed-in session at the
                // authenticated shell's build (`launch_authenticated` posts this message
                // before it starts the bearer refresh), whether or not the nest answers —
                // tui's `session::establish` order (`account-client-lifecycle.md` § The
                // client-side lifecycle). The NETWORK half stays on `AuthSuccess` below,
                // which a launch with the nest down does not reach until the nest comes
                // back; hosting the account runtime here is what lets such a launch answer
                // a never-listed scope with its first-listing refusal (§ *The first
                // listing*) instead of a store that never mounts.
                //
                // Breadcrumbs: this arm is the longest stretch of GTK-main-thread work in
                // the app; see the note in `views::onboarding::launch_main_app_after_signin`.
                tracing::info!("[launch] SessionEstablished: acquiring the session instance");
                // The (OS login, account) single-instance guard — become this
                // account's one instance BEFORE opening any of its scoped
                // state below (MLS db, P2P stores, sync agent), reusing the
                // held lock on a same-account rebuild and swapping on an
                // in-process switch (account-scoping.md § Concurrent
                // instances). Refusal is terminal for primary and bound alike:
                // GApplication's D-Bus uniqueness only guards PLAIN launches
                // (and not at all under e2e's NON_UNIQUE), so this is the
                // guard that holds for bound launches, bare-binary races, and
                // bus-less sessions — apple's `refuseLaunch` contract. stderr
                // as well as tracing: `exit` skips the log appender's flush.
                if let Err(refusal) = crate::account_scope::become_session_instance(actor_id) {
                    refusal.exit(actor_id);
                }

                state.borrow_mut().actor_id = actor_id.clone();
                widgets.status_actor_id_row.set_subtitle(actor_id);
                // The identity cell paints from the registry's cache only
                // (`settings.md` § Layout & flow item 1), never a nest reply.
                views::status::paint_identity_cell(
                    &widgets.status_handle_row,
                    &widgets.status_tier_row,
                );

                // The post-succession aftermath — FIRST among the post-auth hooks,
                // and the ordering is deliberate: the pass is spawned ahead of the
                // account-state readers below (the muted-keyword preload) — tui's
                // `establish` order. A head start, not a barrier: each of those
                // readers self-heals on its next read. An ordinary identity pays
                // one in-memory registry walk and starts nothing.
                fauna_client.run_succession_aftermath();

                // Preload the sealed muted-keyword list into the conversation
                // collapse cache (moderation.md § Muted keywords) at session
                // establishment, so a matching DM collapses on a fresh launch
                // without first visiting the "Muted words" Settings page.
                fauna_client.load_muted_keywords();

                // …and the reporter-side hide list (moderation.md § Corollary),
                // never awaited on a surface's mount path: it lands when the
                // account store answers and repaints the open feed / thread.
                crate::report::load_hidden_content(fauna_client);

                // The in-process file-sync driver starts further down, *after*
                // the MLS engine is initialized — it shares the one
                // `Arc<MlsEngine>` (device-sync channel + key-package state).

                // Initialize MLS engine. Per-account state dir
                // (account-scoping.md § The scoping taxonomy), resolved once
                // here so the P2P init below reuses the SAME directory.
                let account_dir = crate::account_scope::account_state_dir(&state.borrow().actor_id);
                let mls_db_path = account_dir.join("mls_state.db");

                let secret_hex = fauna_client.secret_hex().to_string();
                if let Ok(identity) =
                    fauna_core::identity::ActorKeypair::from_secret_hex(&secret_hex)
                {
                    // Release-before-build: the hand-over `account-data-plane.md`
                    // § Multi-instance concurrency ruled in-process, which linux
                    // reaches through its own factory rather than the shared FFI
                    // one. Without it, a re-login for THIS account is refused by
                    // its own predecessor's still-registered rail and the arm
                    // below arms the standing refusal over a live engine.
                    match crate::conversations::conv_backend::build_session_engine(
                        &crate::conversations::host::manager(),
                        identity,
                        &mls_db_path,
                    ) {
                        Ok(mgr) => {
                            tracing::info!("MLS engine initialized at {}", mls_db_path.display());
                            state.borrow_mut().mls = Some(mgr);
                            crate::conversations::host::manager()
                                .set_engine_served_elsewhere(false);
                            crate::conversations::host::manager()
                                .set_engine_state_needs_newer_app(false);
                        }
                        // A newer build wrote this account's `mls_state.db` with a breaking
                        // change — the store is intact and untouched (nothing written);
                        // the standing `state_needs_newer_app` notice rides the manager's
                        // flag, and everything non-conversations proceeds with
                        // `state.mls` staying `None` (`ui/conversations.md` § Errors &
                        // edge cases, the sixth standing truth).
                        Err(fauna_mls::error::MlsError::SchemaIncompatible { .. }) => {
                            tracing::warn!(
                                "MLS engine: this account's conversation state was written \
                                 by a newer build — refusing to open it"
                            );
                            crate::conversations::host::manager()
                                .set_engine_served_elsewhere(false);
                            crate::conversations::host::manager()
                                .set_engine_state_needs_newer_app(true);
                        }
                        // The conversations-engine role is held by another instance —
                        // the honest standing refusal, not a failure: the state is
                        // intact and the holder is serving it (`account-data-plane.md`
                        // § Multi-instance concurrency). Surfaced on `error-message` via
                        // the manager's top-precedence flag; everything non-conversations
                        // proceeds normally with `state.mls` staying `None`.
                        Err(fauna_mls::error::MlsError::ServedElsewhere) => {
                            tracing::info!(
                                "MLS engine: this account's conversations are served in \
                                 another instance — refusing the engine role honestly"
                            );
                            crate::conversations::host::manager().set_engine_served_elsewhere(true);
                            crate::conversations::host::manager()
                                .set_engine_state_needs_newer_app(false);
                        }
                        Err(e) => {
                            tracing::error!("MLS engine init failed: {e}");
                            crate::conversations::host::manager()
                                .set_engine_served_elsewhere(false);
                            crate::conversations::host::manager()
                                .set_engine_state_needs_newer_app(false);
                        }
                    }
                }

                // (Login-time key-package replenish is session-owned: the shared
                // `start_receive_loop` — reached via `start_conversations_session`
                // below — runs `ensure_keypackages` AFTER the replica restore,
                // through the durable notify→autosave surface. A pre-restore mint
                // here would lose its private init keys to the restore's provider
                // swap — the very hazard `devices.md` § Cross-device MLS
                // group-state sync forbids — so the former "legacy DM path"
                // auto-publish is deleted.)

                // Install the external sync-agent surface (A3 cutover,
                // `sync-agent.md` § Control plane split): ensure the per-user
                // agent runs (systemd user unit; e2e → direct child spawn),
                // start the shared provisioning convergence loop (RenewBearer
                // grant + capability push), and start the folder-binding model,
                // which the agent's reconcile populates. Resident sync engines live in
                // the agent from here on — file sync keeps running app-dead.
                crate::sync_agent::install(fauna_client);
                start_sync_agent_status_poll(widgets);

                // Build the shared conversations session (FaunaMls + SMTP + inbound
                // mail) over the singleton manager and start its unified receive
                // loop — the SEND / membership / receive path all native apps
                // drive (the `fauna-ffi` factory twin), replacing linux's former
                // bespoke FaunaMls loop + inbound-mail poll loop (conversations.md §
                // Architectural rules #2). `self_address = <handle>@<domain>` from
                // the account cache seeds the session's live cell (empty until
                // populated — the `IdentityRefreshed` handler pushes the resolved
                // address when the background silent sign-in lands it).
                // Resolved ONCE and shared with every plane below (the `__mls`
                // replica and all three drafts rails) — never a second registry
                // walk, mirroring tui's single `succession_predecessor_backup_keys`
                // session-hook resolve (`FaunaClient::predecessor_backup_keys`'s
                // own doc comment).
                let succession_predecessors = fauna_client.predecessor_backup_keys();
                if let Some(ref mls) = state.borrow().mls {
                    let (handle, domain, _tier) = crate::client::load_account_cache();
                    let self_address = match (handle, domain) {
                        (Some(h), Some(d)) if !h.is_empty() && !d.is_empty() => {
                            format!("{h}@{d}")
                        }
                        _ => String::new(),
                    };
                    crate::conversations::conv_backend::start_conversations_session(
                        crate::conversations::host::manager(),
                        mls.engine(),
                        std::sync::Arc::clone(fauna_client.nest_rpc()),
                        self_address,
                        fauna_client.secret_hex(),
                        &fauna_client.runtime_handle(),
                        succession_predecessors.clone(),
                        // The same walk's actor half (cached pairs), for the
                        // restore door's park of a retired leaf.
                        fauna_client
                            .predecessor_chain()
                            .into_iter()
                            .map(|(actor, _)| actor)
                            .collect(),
                        fauna_client.ui_sender(),
                    );
                }

                // The W3 (account-data-plane.md § Workstreams) account-store runtime, hosted by this app
                // (`crate::account_runtime`; `account-data-plane.md` § The
                // account store → The client-side lifecycle). Installed AFTER
                // the conversations session above so the very first pump pass
                // can already answer the membership question — the member half
                // of the content-scope set is read off that session's live MLS
                // engine, which the bearer-only agent structurally cannot link,
                // so this process is the only one that makes joined `__conv`
                // channels get walked at all. Best-effort and fully spawned:
                // a failed assembly leaves every store-backed surface failing.
                //
                // The co-present ceremony's per-sign-in state is minted FIRST:
                // the share plane binds through its `SessionSeat`, the slot the
                // panel's own bind goes through (`p2p.md` § Offline share
                // initiation → *One seat per session*). Painted further down,
                // with the rest of this hook's offline-share half.
                #[cfg(feature = "p2p-share")]
                {
                    *widgets.offline_share_state.borrow_mut() =
                        crate::offline_share::init(fauna_client.secret_hex());
                    let share_seat = widgets.offline_share_state.borrow().session_seat.clone();
                    crate::account_runtime::install(fauna_client, share_seat);
                }
                #[cfg(not(feature = "p2p-share"))]
                crate::account_runtime::install(fauna_client);

                // Draft-persistence v2 (file-sync.md § Drafts Sync): restore the
                // user's conversation compose drafts from the `__drafts` reserved
                // folder on launch, and autosave (debounced) after each compose
                // edit so they survive restart and reach the user's other devices.
                // Independent of MLS — drafts seal under the owner's BackupKey.
                crate::conversations::drafts::start(
                    crate::conversations::host::manager(),
                    std::sync::Arc::clone(fauna_client.nest_rpc()),
                    fauna_client.secret_hex(),
                    &fauna_client.runtime_handle(),
                    &succession_predecessors,
                );

                // Draft-persistence v2, the `posts` rail (feed.md § Persistence):
                // same mechanism as the conversations leg above, one rail over.
                // `feed::host::init` already built the singleton during
                // `build_main_window`, so this is normally `Some`; a missing
                // manager is logged and skipped rather than failing login.
                if let Some(feed_manager) = crate::feed::host::manager() {
                    crate::feed::drafts::start(
                        feed_manager,
                        std::sync::Arc::clone(fauna_client.nest_rpc()),
                        fauna_client.secret_hex(),
                        &fauna_client.runtime_handle(),
                        &succession_predecessors,
                    );
                } else {
                    tracing::warn!("feed drafts: no feed manager yet; persistence disabled");
                }

                // Draft-persistence v2, the `events` rail (events.md
                // § Persistence): the third and last constant of
                // `fauna_protocol::drafts::DRAFT_RAILS`. Unlike the two above it
                // takes no manager — the Events compose lives in a transient
                // dialog, so the rail itself holds the draft (see that module's
                // header) — but the wiring point and the outside-every-MLS-gate
                // rule are identical.
                crate::views::events::drafts::start(
                    std::sync::Arc::clone(fauna_client.nest_rpc()),
                    fauna_client.secret_hex(),
                    &fauna_client.runtime_handle(),
                    &succession_predecessors,
                );

                // Initialize P2P service. Reuses `account_dir`, already
                // resolved + adopted above alongside the MLS engine — both are
                // loose files under the same actor-scoped `fauna/` base.
                {
                    let actor_hex = state.borrow().actor_id.clone();
                    let actor_secret_hex = fauna_client.secret_hex();
                    match crate::p2p::P2pService::new(
                        &actor_hex,
                        actor_secret_hex,
                        &account_dir,
                        fauna_client.runtime_handle(),
                    ) {
                        Ok(p2p) => {
                            tracing::info!("P2P service initialized");
                            crate::settings::set_p2p(p2p.clone());
                            state.borrow_mut().p2p = Some(p2p.clone());
                            // P2P cell removed — peers now live in settings.
                        }
                        Err(e) => tracing::error!("P2P service init failed: {e}"),
                    }
                }

                // The co-present offline-share ceremony's identity half
                // (`p2p.md` § Offline share initiation, row 334). Same
                // no-work-here posture as tui's own `session.rs` post-auth
                // hook, one step further: it does not even prepare a fetch —
                // this only resolves the actor id whose hex IS the compare
                // code, which is what makes the two entry buttons render; the
                // ceremony LISTENER binds only when the user opens a panel.
                // Then a repaint (the entry buttons become visible for the
                // first time) and the group-share surface's own fetch,
                // mirroring `fetch_folder_pending_shares` exactly.
                // (The state itself was minted above, before the account
                // runtime's install took its seat slot.)
                #[cfg(feature = "p2p-share")]
                {
                    views::devices_folders::folders::render_offline_share(
                        &widgets.offline_share,
                        &widgets.offline_share_state.borrow().view(),
                    );
                }
                // Clause 2 of the unfetched-policy ruling (family-safety.md
                // § Content policy): restore the last-known supervision
                // snapshot BEFORE the read below. "Read failed" and "read says
                // unsupervised" are different facts, and rendering the second
                // while the network is down is what let a ward walk past a
                // bedtime lock by going offline (§ Screen time is enforced by
                // pure client-local clock). Restores nothing when this device
                // has never completed one successful read — clause 3's declared
                // residual — so it costs an unsupervised user nothing.
                //
                // `own_policy`'s linux analogue (the ward's read-only policy
                // summary) is deliberately NOT restored: the snapshot carries
                // only the three client-enforced pillars, and synthesizing a
                // ReachPolicy from it would show default REACH knobs the
                // guardian never set. Those arrive with the read.
                if let Some(snapshot) = crate::supervision_snapshot::load() {
                    let guardian = snapshot.supervised_by.as_ref().map(|g| g.handle.clone());
                    // `usage_today_minutes` is None: the day's cross-device
                    // total is nest-accounted and unknowable offline. The
                    // window half still binds; the budget half resumes at the
                    // first heartbeat reply.
                    crate::screen_lock::set_ward_screen_time(
                        snapshot.screen_time,
                        guardian.clone(),
                        None,
                    );
                    crate::content_policy::set_ward_content_policy(snapshot.content_policy);
                    crate::content_policy::set_ward_content_notify(snapshot.content_notify);
                    if let Some(guardian) = guardian {
                        // § Screen time requires the Family page stay reachable
                        // read-only while a lock is up, so a restored lock must
                        // bring its explanation surface with it.
                        views::sidebar::show_family_sidebar_row(&widgets.sidebar_list_box);
                        widgets
                            .supervised_indicator
                            .set_label(&family::supervised_indicator(&guardian));
                        widgets.supervised_indicator.set_visible(true);
                    }
                }
            }

            DataMessage::AuthSuccess { handle } => {
                // The NETWORK half of the post-auth hooks: the bearer is in hand, so the
                // WS-RPC connection starts and the nest reads go out. Everything local —
                // the session instance, the MLS engine, the account runtime, the drafts
                // rails — already ran at `SessionEstablished`, once, whatever the nest did;
                // nothing below may install a second account runtime (`account_runtime::install`
                // would supersede the first).
                {
                    let mut s = state.borrow_mut();
                    s.handle = handle.clone();
                    s.connected = true;
                }

                // Update tray connection state.
                *crate::tray::tray_state().connected.lock().unwrap() = true;

                widgets
                    .status_connection_row
                    .set_subtitle(common::CONNECTED);

                // An `AuthFailed` before this success left its line on the
                // sticky banner; the session it described is signed in now, so
                // the line is stale. Retire only that line — any other writer's
                // text stays standing (seen on a manual walk at 0.1.7: the
                // "Authentication error: …" banner outlived the sign-in by a
                // day).
                if widgets
                    .error_label
                    .text()
                    .starts_with(errors::auth_error("").as_str())
                {
                    clear_error_message(widgets);
                }

                // Start WS-RPC: connects the shared NestClient and spawns
                // the connection-state + push pumps. Replaces the legacy
                // raw `?token=` push socket (WS-RPC adoption, tracked internally).
                tracing::info!("[launch] AuthSuccess: starting WS-RPC");
                fauna_client.start_ws_rpc();

                // The deployment-seed custody leg's post-auth edge
                // (box-recovery.md § The plane-era recovery floor → (c) The
                // writes): runs now only if the account store is already up;
                // otherwise `account_runtime::install`'s store-ready edge below,
                // landing second, runs it. A run ending with custody unconfirmed
                // for an admin surfaces as the custody-warning toast.
                fauna_client.run_deployment_seed_custody_leg();

                // The mail connect-time refresh, now and after every reconnect
                // of this client (encryption-at-rest.md § Capability tiering →
                // Content-sealing epochs; mail-credentials.md § Hard revoke →
                // *Published before the nest moves*, rule (4)) — the shared
                // trigger tui's `establish` spawns too. Best-effort / log-only;
                // a no-op when mail is disabled.
                fauna_client.spawn_mail_epoch_refresh_on_every_connect();

                // Publish the subscriber encapsulation-key registry entry at the
                // same hook (`post-quantum.md` § surface B); best-effort / log-only.
                fauna_client.publish_subscriber_encaps_key();

                // Run the feeders that have no page of their own, at the same
                // universal post-auth hook (`critical-alerts.md` § Goal — a
                // set-and-forget deployment must still raise its banner).
                // tui's `session::establish` call is the reference; this is
                // linux's leg.
                fauna_client.run_critical_alert_sweep();

                // Push (`common.md` § Registration): announce this device on
                // every connection and re-arm the row when — and only when —
                // this install opted in.
                if let Some(actor) = fauna_client.actor_id() {
                    crate::push::on_session_start(
                        std::sync::Arc::clone(fauna_client.nest_rpc()),
                        actor,
                        fauna_client.runtime_handle(),
                    );
                }

                // No in-app backup upload driver is started here: the slice-5
                // flip (2026-07-29) made the owner's **source nest** the sole
                // segment-backup writer, so this app no longer uploads segments
                // at all. The nest's own `NestBackupWorker` sweeps every enrolled
                // owner with each app asleep; this page only *reads* that
                // work via `fauna.backup.status`, and audits it independently
                // (`crate::backup_audit`).
                // `message-segment-store.md` § Cross-location backup protocol.

                // Author-side subscription reconcile loop (monetization.md § The
                // unifying model, grant path 2 + § Pillar 1): on connect (+ a poll
                // backstop) auto-approve queued `auto_approve` follows and re-drive
                // any crash-staged subscriber removal. Makes an encrypted-mode
                // FOLLOW frictionless — the nest can't mint the KeyBlob, so the
                // follow enqueues (`Queued`) until this loop mints + grants it.
                // Independent of MLS (subscriptions custody seals under the owner's
                // BackupKey), so it sits outside the conversations `mls` gate above.
                crate::subscriptions_author::start(
                    std::sync::Arc::clone(fauna_client.nest_rpc()),
                    fauna_client.secret_bytes(),
                    &fauna_client.runtime_handle(),
                );

                // Trigger contacts, calendars, feeds, quota, node-info fetch.
                fauna_client.fetch_knocks();
                fauna_client.fetch_contacts();
                // (The review roster is read at the account store's ready edge,
                // by the post-store-ready pass's re-read — the succession ledger
                // it lives on does not exist before then;
                // `crate::succession_aftermath::run_ledger`.)
                fauna_client.fetch_calendars();
                // Feed + bridge feeds load via the Feed view's observer loop +
                // `connect_map` when the page is shown (FeedManager-driven).
                fauna_client.fetch_bridges();
                fauna_client.fetch_quota();
                fauna_client.fetch_account();
                fauna_client.fetch_node_leg();
                crate::feature_editor::bind_client(fauna_client);
                fauna_client.fetch_features();
                // The region relay: the first ask at login, then the shared
                // cadence (`REFRESH_INTERVAL_SECS`) on a minute tick.
                fauna_client.fetch_region(true);
                start_region_refresh_poll(fauna_client);
                // The session nest's published rules (`nest-rules.md` § The
                // nest content policy → *Carriage*): read at sign-in through
                // the connection's memo, again past it on each `nest_info`
                // push and reconnect (`apply_stale`).
                fauna_client.fetch_nest_rules(false);
                // Initial Backups-page load — the snapshot half renders off the
                // shared `BackupsMachine` snapshot; nav-to-Backups refreshes it
                // again. This replaces the old pair of reads, one of which
                // (`fetch_snapshots("default")`) named a folder that need not
                // exist: selection is the machine's, and its default is the
                // first row of the real list.
                {
                    let machine = std::sync::Arc::clone(&widgets.backups_machine);
                    fauna_client
                        .runtime_handle()
                        .spawn(async move { machine.refresh().await });
                }
                // After `sync_agent::install` above has seeded the folder-binding
                // model `current_locations()` reads (status.md footnote 4 — the
                // Sync section used to never leave its "0"/"Never" placeholder).
                fauna_client.fetch_sync_status_summary();
                fauna_client.check_for_updates();
                // Initial Devices-page load — the page renders off the shared
                // `DevicesMachine` snapshot; nav-to-Devices refreshes it again.
                {
                    let machine = std::sync::Arc::clone(&widgets.devices_machine);
                    fauna_client
                        .runtime_handle()
                        .spawn(async move { machine.refresh().await });
                }
                // Initial Personalization / Community-labelers load — both
                // sub-pages render off the shared `LabelerCatalogMachine`;
                // nav-to-either refreshes it again (`connect_map`).
                {
                    let machine = std::sync::Arc::clone(&widgets.labeler_catalog_machine);
                    fauna_client
                        .runtime_handle()
                        .spawn(async move { machine.refresh().await });
                }
                // Recipient-side pending folder shares — the page-level "Shared
                // with you" section (`folders.md` § Sharing, Recipient side).
                // Re-fetched when the Folders sub-page becomes visible.
                fauna_client.fetch_folder_pending_shares();
                // The group-share surface's own fetch (the co-present ceremony's
                // identity half painted at `SessionEstablished`).
                #[cfg(feature = "p2p-share")]
                fauna_client.fetch_group_shares();
                // Initial Media-page load — the explorer renders off the shared
                // `MediaMachine` (cross-set `fauna.media.list`); nav-to-Media
                // refreshes it again (`connect_map`).
                {
                    let machine = std::sync::Arc::clone(&widgets.media_machine);
                    let backup_key =
                        fauna_core::crypto::BackupKey::derive(&fauna_client.secret_bytes())
                            .to_bytes()
                            .to_vec();
                    fauna_client
                        .runtime_handle()
                        .spawn(async move { machine.refresh(Some(backup_key)).await });
                }
                fauna_client.check_admin_status();
                // The two GATED family surfaces are driven by one post-auth
                // `fauna.family.status` read (family-safety.md § App surface:
                // "Driven by fauna.family.status read at login"): the `family-tab`
                // sidebar row and the global `supervised-indicator`.
                fauna_client.check_family_status();
                // Hydrate the viewer's own spam/phishing thresholds for content-policy
                // render enforcement (family-safety.md § Content policy — the every-user
                // own-threshold collapse). The reply (`SpamPreferencesLoaded`) caches
                // into `content_policy`, so a feed/thread rendered later this session
                // composes the viewer's own thresholds without opening the privacy page.
                fauna_client.fetch_spam_preferences();

                // ── The succession ceremony's CLOSING ACT
                //    (`identity-succession.md` § The RecoveryKey → *At
                //    succession*): the successor's own first authenticated
                //    session mints a fresh RecoveryKey and SHOWS it.
                //
                //    Not a nicety, and not a background chore. The succession
                //    transaction deletes the old `recovery_escrow` row and
                //    retires the old kit, so from the moment the statement lands
                //    until this mint the account has **no kit and no escrow at
                //    all** — for a user who has just proven they are a theft
                //    target. A silent mint cannot close that window either:
                //    custody forbids persisting the secret, so an unshown mint
                //    registers a kit **nobody holds**, which the § names as
                //    strictly worse than never-created. Mint *and show*, or not
                //    at all.
                //
                //    **Ordering, both halves load-bearing.** The navigation is
                //    synchronous and comes FIRST: entering Account clears any kit
                //    on screen (the shown-once custody rule), so navigating after
                //    the mint landed would wipe the very thing this exists to
                //    show. And the spawn comes last in this arm — the minted-kit
                //    fold reads the session's actor id and handle to build the
                //    `fauna://recovery` payload (`recovery_kit::recovery_kit_uri`),
                //    so minting before the session is attached would produce a kit
                //    whose URI names no account.
                //
                //    Costs an ordinary sign-in one mutex read. `claim_succession_kit`
                //    answers false for every session that is not the successor a
                //    ceremony just named, and takes the obligation exactly once.
                {
                    let successor = state.borrow().actor_id.clone();
                    // A relaunch adoption also owes the group sweep its lost
                    // ceremony never ran (`succession-propagation.md`
                    // § Propagation → *Own device fleet*, the relaunch-adoption
                    // clause): an unbidden press of the sweep retry, ahead of
                    // the kit, whose fold parks the report the answer chooses.
                    if crate::settings::recovery_kit::claim_succession_sweep(&successor) {
                        tracing::info!(
                            "[succession] discharging the owed group sweep for {successor}"
                        );
                        fauna_client.discharge_owed_sweep();
                    }
                    if crate::settings::recovery_kit::claim_succession_kit(&successor) {
                        tracing::info!(
                            "[succession] discharging the owed successor kit for {successor}"
                        );
                        // The settings shell, then its inner walk to Account —
                        // `navigate_shell_subpage` is the same door the e2e
                        // agent's nav arm takes (`main.rs`), never a second copy.
                        widgets.content_stack.set_visible_child_name("settings");
                        navigate_shell_subpage(&widgets.content_stack, "settings", "account");
                        // `create_recovery_kit` resolves the escrow blob's
                        // predecessor section from the registry's own succession
                        // link (`client.rs`'s `escrow_predecessor_seeds`, written
                        // by `record_succession` in the ceremony), so the
                        // device-loss backstop rides along with no extra
                        // plumbing here (§ Seed escrow).
                        fauna_client.create_recovery_kit();
                    }
                }
            }

            DataMessage::AuthFailed { error } => {
                {
                    let mut s = state.borrow_mut();
                    s.connected = false;
                }

                // Update tray connection state.
                *crate::tray::tray_state().connected.lock().unwrap() = false;

                widgets
                    .status_connection_row
                    .set_subtitle(errors::AUTH_FAILED);
                let auth_err_msg = errors::auth_error(error);
                show_toast(widgets, &auth_err_msg);
                set_error_message(widgets, &auth_err_msg);
            }

            DataMessage::NestIdentityChanged => {
                // `security.md` § Post-auth surfacing: route the verdict to the
                // SAME blocking launch surface the launch path renders — no
                // banner, no badge, no toast. Deliberately NOT the error/toast
                // treatment two arms above: those are for faults the session
                // can survive, and this session cannot (its connections can no
                // longer graduate), so a soft surface over it would be a
                // generic-error mystery instead of the honest verdict.
                //
                // The handler (registered in `main.rs`, holding the
                // `adw::Application` the way sign-out and account-switch do)
                // tears the session down and re-enters the launch flow.
                crate::settings::escalate_to_launch("nest-identity-changed");
            }

            DataMessage::IdentitySuperseded { actor_id_hex } => {
                // The second terminal verdict, and the SAME escalation — one
                // handler, because the teardown is verdict-agnostic and the
                // launch flow re-derives which surface to render. Credentials
                // are kept here too: the old secret is still the user's, and it
                // is what a successor ceremony and any later re-import reason
                // about. The account moved, not the person.
                //
                // Except when this device's own stolen-identity ceremony caused
                // it: escalating would shut the client runtime down under the
                // ceremony task, so its fold — adopt the successor, or park the
                // key it could not store — would never run. The hold performs
                // it once that flow is done (`settings::stolen_hold`).
                if !crate::settings::defer_own_supersession(actor_id_hex.as_deref()) {
                    crate::settings::escalate_to_launch("identity-superseded");
                }
            }

            DataMessage::SignInRefused => {
                // The third terminal verdict, the same escalation: suspended
                // or removed while signed in. Credentials kept — the identity
                // is still the user's, and the admin's restore plus the
                // surface's Retry is the way back in.
                crate::settings::escalate_to_launch("sign-in-refused");
            }

            DataMessage::AppOutdated => {
                // The version verdict, the same escalation: the nest was
                // upgraded past this app, so every connection is refused before
                // the upgrade. Credentials kept — an updated app signs straight
                // back in.
                crate::settings::escalate_to_launch("app-too-old");
            }

            DataMessage::NestOutdated => {
                // The nest needs updating: the same escalation, whose re-run
                // challenge lands the non-retry update surface. Credentials kept
                // — nothing is wrong with the identity.
                crate::settings::escalate_to_launch("nest-outdated");
            }

            DataMessage::AccountLocked => {
                // Locked while signed in: the same escalation, because the lock
                // revoked every bearer and the nest mints no new one — a banner
                // would sit over a dead session. Credentials KEPT: the
                // stolen-identity ceremony on the locked surface needs the seed.
                crate::settings::escalate_to_launch("account-locked");
            }

            DataMessage::KnocksLoaded { knocks } => {
                state.borrow_mut().knocks = knocks.clone();
                views::contacts::list::update_knocks_list(
                    &widgets.knocks_list_box,
                    knocks,
                    fauna_client,
                );
            }

            DataMessage::KnockAcceptQueued { peer_id } => {
                let knocks = {
                    let mut st = state.borrow_mut();
                    st.knocks.retain(|k| &k.peer_actor_id != peer_id);
                    st.knocks.clone()
                };
                views::contacts::list::update_knocks_list(
                    &widgets.knocks_list_box,
                    &knocks,
                    fauna_client,
                );
            }

            DataMessage::ContactsLoaded { contacts } => {
                state.borrow_mut().contacts = contacts.clone();
                views::contacts::list::update_contacts_list(
                    &widgets.contacts_list_box,
                    &widgets.contacts_filter_index,
                    contacts,
                    &state.borrow().member_reviews.reviews(),
                    &state.borrow().archive_views,
                    fauna_client,
                );
            }

            DataMessage::MemberReviewsLoaded { reviews } => {
                // The roster's one writer (`settings::member_review::Roster`).
                // Setting it repaints the conversations page's member-chip pair,
                // which subscribed at build; the contacts badge is repainted here
                // off the same roster (`identity-succession.md` § Propagation →
                // *MLS groups*, item 3a). The `Rc` is cloned out first so no
                // `AppState` borrow is held across the repaint.
                let roster = Rc::clone(&state.borrow().member_reviews);
                roster.set(reviews.clone());
                let (contacts, archive_views) = {
                    let st = state.borrow();
                    (st.contacts.clone(), st.archive_views.clone())
                };
                views::contacts::list::update_contacts_list(
                    &widgets.contacts_list_box,
                    &widgets.contacts_filter_index,
                    &contacts,
                    reviews,
                    &archive_views,
                    fauna_client,
                );
            }

            DataMessage::ContactOverlaysChanged => {
                let (contacts, knocks, roster, archive_views) = {
                    let st = state.borrow();
                    (
                        st.contacts.clone(),
                        st.knocks.clone(),
                        Rc::clone(&st.member_reviews),
                        st.archive_views.clone(),
                    )
                };
                views::contacts::list::update_knocks_list(
                    &widgets.knocks_list_box,
                    &knocks,
                    fauna_client,
                );
                views::contacts::list::update_contacts_list(
                    &widgets.contacts_list_box,
                    &widgets.contacts_filter_index,
                    &contacts,
                    &roster.reviews(),
                    &archive_views,
                    fauna_client,
                );
            }

            DataMessage::ArchiveLinkViews {
                views: archive_views,
            } => {
                // Unchanged views (the tick re-reads after every drive pass)
                // repaint nothing: a rebuild would drop a row's focus.
                let moved = state.borrow().archive_views != *archive_views;
                if moved {
                    let (contacts, roster) = {
                        let mut st = state.borrow_mut();
                        st.archive_views = archive_views.clone();
                        (st.contacts.clone(), Rc::clone(&st.member_reviews))
                    };
                    views::contacts::list::update_contacts_list(
                        &widgets.contacts_list_box,
                        &widgets.contacts_filter_index,
                        &contacts,
                        &roster.reviews(),
                        archive_views,
                        fauna_client,
                    );
                }
            }

            DataMessage::RefusedChangesLoaded { rows } => {
                let client = std::rc::Rc::clone(fauna_client);
                crate::views::events::refused_changes::refresh(
                    &widgets.events_handles.calendar.refused_panel,
                    rows,
                    std::rc::Rc::new(move |key| client.dismiss_refused_change(key)),
                );
            }

            DataMessage::CalendarsLoaded {
                read,
                calendars,
                unreadable,
            } => {
                tracing::debug!("CalendarsLoaded: {:?}, {} calendars", read, calendars.len());
                // The gate is repainted on every read, whether or not the
                // calendar set changed (ruling 3): `new-event-btn` and the
                // list's empty state follow the read's answer.
                {
                    let cal_handles = &widgets.events_handles.calendar;
                    let notice = {
                        let mut s = cal_handles.state.borrow_mut();
                        s.create_gate.read = read.clone();
                        s.unreadable_notice(*unreadable)
                    };
                    // A calendar that would not unseal is said, never only
                    // logged (*The other calendar writes*, rule 3).
                    if let Some(notice) = notice {
                        set_error_message(widgets, &notice);
                    }
                }
                // Fetch events for each calendar so grids can display them. The
                // EventsLoaded handler skips the grid rebuild when a calendar's
                // events are unchanged, so the Events-page poll stays a UI no-op
                // in steady state.
                for cal in calendars.iter() {
                    fauna_client.fetch_events(&cal.id);
                }
                let cal_handles = &widgets.events_handles.calendar;
                let state = &cal_handles.state;
                // Only rebuild the sidebar when the calendar set actually changed.
                // The poll re-lists on a fixed cadence; rebuilding an unchanged
                // list would destroy/recreate `calendar-item` widgets every
                // interval (flicker + a race with a list click in progress). On a
                // real change (a new external calendar, a rename) the set differs
                // and we rebuild — so external creates still "appear quickly".
                let calendars_changed =
                    rows_differ_by_id(&state.borrow().displayed_calendars, calendars, |c| {
                        c.id.as_str()
                    });
                if calendars_changed {
                    state.borrow_mut().displayed_calendars = calendars.clone();
                    let mgc = &cal_handles.month_grid_container;
                    // Refreshing every surface — the three grids AND the agenda
                    // — is what a scope change (visibility toggle or calendar
                    // selection) means. The agenda used to be omitted here while
                    // `calendar_view.rs`'s own build-time callback included it,
                    // so once a `CalendarsLoaded` rebuilt the rows the agenda
                    // stopped tracking the checkboxes.
                    let refresh_all_views = {
                        let mgc2 = mgc.clone();
                        let wgc2 = cal_handles.week_grid_container.clone();
                        let dgc2 = cal_handles.day_grid_container.clone();
                        let agc2 = cal_handles.agenda_container.clone();
                        let st2 = std::rc::Rc::clone(state);
                        let cl2 = std::rc::Rc::clone(fauna_client);
                        let hooks2 = cal_handles.month_hooks.clone();
                        move || {
                            crate::views::events::month_grid::refresh_month_grid(
                                &mgc2, &st2, &cl2, &hooks2,
                            );
                            crate::views::events::week_grid::refresh_week_grid(&wgc2, &st2, &cl2);
                            crate::views::events::day_grid::refresh_day_grid(&dgc2, &st2, &cl2);
                            crate::views::events::event_list::refresh_agenda_view(
                                &agc2, &st2, &cl2,
                            );
                        }
                    };
                    let on_select = {
                        // `calendar-item` click → select that calendar
                        // (goal/ui/events.md § User actions). Repaint the
                        // selection marker in place rather than rebuilding the
                        // rows we were just clicked through.
                        let st3 = std::rc::Rc::clone(state);
                        let list_box = cal_handles.calendar_list_box.clone();
                        let refresh = refresh_all_views.clone();
                        let detail_panel = cal_handles.detail_panel.clone();
                        let cl3 = std::rc::Rc::clone(fauna_client);
                        move |calendar_id: String| {
                            {
                                let mut s = st3.borrow_mut();
                                s.selected_calendar = Some(calendar_id.clone());
                                s.selected_event = None;
                            }
                            crate::views::events::calendar_sidebar::mark_selected_calendar(
                                &list_box,
                                Some(&calendar_id),
                            );
                            refresh();
                            // The cleared selection closes the opened event, so
                            // a detail pushed beside the calendars pops back to
                            // the grid (`layout_class::three_regions`).
                            crate::views::events::event_detail::refresh_event_detail_panel(
                                &detail_panel,
                                &st3,
                                &cl3,
                            );
                        }
                    };
                    crate::views::events::calendar_sidebar::update_calendar_sidebar(
                        &cal_handles.calendar_list_box,
                        calendars,
                        state,
                        refresh_all_views,
                        on_select,
                    );
                    // Refresh active grid with updated calendar colors.
                    let view_mode = state.borrow().view_mode;
                    match view_mode {
                        crate::views::events::calendar_view::ViewMode::Month => {
                            crate::views::events::month_grid::refresh_month_grid(
                                mgc,
                                state,
                                fauna_client,
                                &cal_handles.month_hooks,
                            );
                        }
                        crate::views::events::calendar_view::ViewMode::Week => {
                            crate::views::events::week_grid::refresh_week_grid(
                                &cal_handles.week_grid_container,
                                state,
                                fauna_client,
                            );
                        }
                        crate::views::events::calendar_view::ViewMode::Day => {
                            crate::views::events::day_grid::refresh_day_grid(
                                &cal_handles.day_grid_container,
                                state,
                                fauna_client,
                            );
                        }
                        crate::views::events::calendar_view::ViewMode::Agenda => {}
                    }
                }
                crate::views::events::calendar_view::paint_create_gate(
                    &widgets.events_handles.calendar,
                );
            }

            DataMessage::EventsLoaded {
                calendar_id,
                events,
            } => {
                state.borrow_mut().events = events.clone();
                let cal_handles = &widgets.events_handles.calendar;
                let view_mode = cal_handles.state.borrow().view_mode;
                // Events are fetched per-calendar; replace only this calendar's
                // slice of the cache so the agenda/grids see the union across all
                // visible calendars (not just the last-fetched one). An empty
                // calendar_id (cross-calendar query) replaces no slice. Detect
                // whether the slice actually changed: the Events-page poll
                // re-fetches on a fixed cadence, and re-running the reminder
                // check + rebuilding the event-card grid on identical data would
                // spam reminder notifications every interval and race a card
                // click in progress. On a real change (an external write) the
                // slice differs and we refresh — so external events still
                // "appear quickly".
                let events_changed = {
                    let mut s = cal_handles.state.borrow_mut();
                    let prev: Vec<crate::rows::EventRow> = if calendar_id.is_empty() {
                        Vec::new()
                    } else {
                        s.events_cache
                            .iter()
                            .filter(|e| e.calendar_id.as_str() == calendar_id.as_str())
                            .cloned()
                            .collect()
                    };
                    let changed = rows_differ_by_id(&prev, events, |e| e.id.as_str());
                    if !calendar_id.is_empty() {
                        s.events_cache
                            .retain(|e| e.calendar_id.as_str() != calendar_id.as_str());
                    }
                    s.events_cache.extend(events.clone());
                    changed
                };
                if !events_changed {
                    return;
                }
                check_event_reminders(events);
                // Refresh the active grid with new events.
                match view_mode {
                    crate::views::events::calendar_view::ViewMode::Month => {
                        crate::views::events::month_grid::refresh_month_grid(
                            &cal_handles.month_grid_container,
                            &cal_handles.state,
                            fauna_client,
                            &cal_handles.month_hooks,
                        );
                    }
                    crate::views::events::calendar_view::ViewMode::Week => {
                        crate::views::events::week_grid::refresh_week_grid(
                            &cal_handles.week_grid_container,
                            &cal_handles.state,
                            fauna_client,
                        );
                    }
                    crate::views::events::calendar_view::ViewMode::Day => {
                        crate::views::events::day_grid::refresh_day_grid(
                            &cal_handles.day_grid_container,
                            &cal_handles.state,
                            fauna_client,
                        );
                    }
                    crate::views::events::calendar_view::ViewMode::Agenda => {
                        crate::views::events::event_list::refresh_agenda_view(
                            &cal_handles.agenda_container,
                            &cal_handles.state,
                            fauna_client,
                        );
                    }
                }
            }

            DataMessage::AddressbooksLoaded { read, addressbooks } => {
                tracing::debug!("AddressbooksLoaded: {read:?}, {} books", addressbooks.len());
                crate::views::contacts::address_book::update_book_list(
                    &widgets.address_book,
                    *read,
                    addressbooks,
                    fauna_client,
                );
            }

            DataMessage::CardsLoaded {
                addressbook_id,
                cards,
            } => {
                tracing::debug!("CardsLoaded: book={addressbook_id}, {} cards", cards.len());
                crate::views::contacts::address_book::update_card_list(
                    &widgets.address_book,
                    addressbook_id,
                    cards,
                );
            }

            DataMessage::CardLocated { addressbooks, open } => {
                tracing::debug!(
                    "CardLocated: {} books, found={}",
                    addressbooks.len(),
                    open.is_some()
                );
                // The stack + Address Book segment are already switched
                // synchronously by the search-result click that fired this
                // locate (`views::search::open_search_result`) — this handler
                // only paints the resolve's result.
                crate::views::contacts::address_book::open_located_card(
                    &widgets.address_book,
                    addressbooks,
                    open.clone(),
                    fauna_client,
                );
                // No book holds that `uid_hash` any more: the card was deleted
                // between being indexed and being clicked. Say so on
                // `error-message` — the same DROPPED outcome a query-time
                // resolve gives, except this one has a user waiting on it, and
                // a silently-repainted picker would read as a dead row
                // (`ui/search.md` § Where logic lives → Result navigation
                // (deep link), the Contact bullet's DROPPED clause; matches
                // tui's `Outcome::CardLocated` handling).
                if open.is_none() {
                    set_error_message(widgets, contacts::address_book::CARD_NOT_FOUND);
                }
            }

            DataMessage::EventAttendeesLoaded {
                event_id,
                attendees,
            } => {
                tracing::debug!(
                    "EventAttendeesLoaded: event_id={}, {} attendees",
                    event_id,
                    attendees.len()
                );
                // Cache attendees, then re-render the detail panel if this is the
                // currently-selected event (observer-driven, per goal/ui/events.md
                // arch rule #1) — so a freshly-RSVP'd attendee appears without
                // re-opening anything.
                let cal_handles = &widgets.events_handles.calendar;
                let is_selected = {
                    let mut s = cal_handles.state.borrow_mut();
                    s.attendees_cache
                        .insert(event_id.clone(), attendees.clone());
                    s.selected_event.as_ref().map(|e| e.id.as_str()) == Some(event_id.as_str())
                };
                if is_selected {
                    crate::views::events::event_detail::refresh_event_detail_panel(
                        &cal_handles.detail_panel,
                        &cal_handles.state,
                        fauna_client,
                    );
                }
            }

            DataMessage::EventReminderLoaded { event_id, offset } => {
                // Cache the reminder offset and re-render the detail panel when
                // this is the selected event (same observer-driven pattern as
                // EventAttendeesLoaded), so the reminder control flips between
                // its set/unset states without re-opening.
                let cal_handles = &widgets.events_handles.calendar;
                let is_selected = {
                    let mut s = cal_handles.state.borrow_mut();
                    s.reminders_cache.insert(event_id.clone(), offset.clone());
                    s.selected_event.as_ref().map(|e| e.id.as_str()) == Some(event_id.as_str())
                };
                if is_selected {
                    crate::views::events::event_detail::refresh_event_detail_panel(
                        &cal_handles.detail_panel,
                        &cal_handles.state,
                        fauna_client,
                    );
                }
            }

            DataMessage::EventSelected { event } => {
                // An event card was clicked (or selection cleared). Store it and
                // re-render the persistent detail panel.
                let cal_handles = &widgets.events_handles.calendar;
                cal_handles.state.borrow_mut().selected_event = event.clone();
                crate::views::events::event_detail::refresh_event_detail_panel(
                    &cal_handles.detail_panel,
                    &cal_handles.state,
                    fauna_client,
                );
                // Load the reminder for the freshly-selected event so the detail
                // panel's reminder control shows the right state (mirrors web's
                // openDetail → getReminder). Cleared selection (None) needs no
                // fetch.
                if let Some(ev) = event {
                    fauna_client.get_reminder(&ev.calendar_id, &ev.id);
                }
            }

            DataMessage::PluginsLoaded { plugins } => {
                widgets.bridges_plugins.update(plugins.clone());
            }

            DataMessage::PluginCardsLoaded { cards } => {
                widgets.bridges_plugins.update_cards(cards.clone());
            }

            DataMessage::BridgesLoaded { bridges } => {
                // Retain the snapshot (id → BridgeStatus) for EVERY provider —
                // including the dedicated-page ones the Bridges list itself
                // filters out — so the detail pane can render the
                // metadata-driven link form from `link_modes` on row
                // activation, and the AT Protocol settings page can render the same
                // components as its Linked-account panel.
                {
                    let mut snap = widgets.bridges_snapshot.borrow_mut();
                    snap.clear();
                    for b in bridges {
                        snap.insert(b.id.clone(), b.clone());
                    }
                }
                // Repaint any settings page embedding a bridge surface (the
                // Bluesky Linked panel) — a link/unlink completed on the
                // Bridges page must not leave it stale.
                crate::settings::notify_bridges_changed();
                // `update_bridge_list` applies the unified-page filter itself.
                views::bridges::update_bridge_list(&widgets.bridges_list_box, bridges);

                // If any bridge is Bluesky and linked, kick off notification
                // polling.  The first call fires immediately; subsequent calls
                // happen every 60 s via a glib timer set up here.
                // NOTE: this reads the UNFILTERED list on purpose — Bluesky is
                // excluded from the unified Bridges page, so filtering upstream
                // would silently disable this trigger for every linked user.
                let has_linked_bluesky = bridges
                    .iter()
                    .any(|b| (b.id.contains("bluesky") || b.id.contains("atproto")) && b.linked);
                if has_linked_bluesky {
                    // The endpoint is unified, but the trigger condition is
                    // still Bluesky-link-only. Fauna-native polling triggers
                    // are a follow-up .
                    start_notification_poll(fauna_client);
                }
            }

            DataMessage::ModerationActionsLoaded { rows } => {
                views::moderation::update_moderation_queue(&widgets.moderation_page, rows);
            }

            // The page's arrival re-reads the queue (the nav handler's
            // "moderation" arm); `update_moderation_queue` then opens the draft.
            DataMessage::OpenWithheldAppeal { content_id } => {
                views::moderation::queue_appeal(&widgets.moderation_page, content_id);
                widgets.content_stack.set_visible_child_name("moderation");
            }

            DataMessage::BridgeFollowsLoaded { bridge_id, follows } => {
                tracing::debug!(
                    "BridgeFollowsLoaded: bridge_id={}, {} follows",
                    bridge_id,
                    follows.len()
                );
                // Repaint the Bridges page's own detail pane, but only when it
                // is currently open ON this bridge — a reply for a bridge the
                // user has since navigated away from must not repaint a
                // follows_list that belongs to a different (or torn-down)
                // detail.
                if let Some((open_id, open)) = widgets.bridges_open_detail.borrow().as_ref()
                    && open_id == bridge_id
                {
                    let c = Rc::clone(fauna_client);
                    let bid = bridge_id.clone();
                    views::bridges::detail::populate_follows_list(
                        &open.follows_list,
                        follows,
                        move |follow_id| c.remove_bridge_follow(&bid, follow_id),
                    );
                }
                // Repaint the AT Protocol settings page's embedded panel, if it
                // registered a hook — a no-op when that page has never been
                // built this session.
                crate::settings::notify_bridge_follows_loaded(bridge_id, follows);
            }

            DataMessage::BridgeFollowRequestsLoaded { bridge_id, rows } => {
                views::bridges::detail::cache_follow_requests(bridge_id, rows);
                // Same open-on-this-bridge guard as the follows repaint: a reply
                // for a bridge the user has navigated away from paints nothing.
                if let Some((open_id, open)) = widgets.bridges_open_detail.borrow().as_ref()
                    && open_id == bridge_id
                {
                    let c = Rc::clone(fauna_client);
                    let bid = bridge_id.clone();
                    views::bridges::detail::populate_follow_requests(
                        &open.follow_requests,
                        rows,
                        move |id, approve| c.resolve_bridge_follow_request(&bid, id, approve),
                    );
                }
            }

            DataMessage::FeedSourceRefused {
                bridge_id,
                operation,
                target,
            } => {
                // Rule (b): the refusal STAYS on `error-message` — the operation
                // did not happen — it just stops being a dead end: the open
                // bridge card now offers the ask for exactly this triple.
                crate::ward_asks::note_feed_refusal(bridge_id, operation, target);
                set_error_message(widgets, crate::i18n::strings::bridges::SOURCE_BLOCKED);
                views::bridges::detail::repaint_source_asks();
                views::contacts::list::repaint_entry_gate();
            }

            DataMessage::NotificationsLoaded { notifications } => {
                // Desktop toast for each unread row, saying what the row says —
                // the OS-level notification is localized exactly like the row
                // it announces (`behavior/notifications.md` § Localized body).
                // A row a muted word collapses raises none (§ Muted words rule
                // 6): a toast cannot be revealed.
                let muted = crate::conversations::muted_keywords_cache();
                for item in notifications.iter().filter(|n| {
                    !n.is_read && !fauna_client_notifications::notification_muted(&muted, n)
                }) {
                    crate::notifications::notify_unified(
                        &item.notif_type,
                        &crate::i18n::notification_text(item),
                    );
                }
                // Render them. Before 2026-07-12 this handler only counted +
                // toasted, so the notifications *page* stayed empty on every
                // path — the rows had nowhere to land. Rebuilding here (the
                // `KnocksLoaded` pattern) makes the page live while mounted:
                // this arm runs on the `fauna.notification` push, so a
                // notification arriving under the user's eyes now appears.
                let unread = views::notifications::update_notifications_list(
                    &widgets.notifications_list_box,
                    &widgets.notifications_count_badge,
                    &widgets.notifications_destinations,
                    views::sidebar::family_sidebar_row_shown(&widgets.sidebar_list_box),
                    notifications,
                    &widgets.notifications_actions,
                    fauna_client,
                );
                state.borrow_mut().notifications_unread_count = unread;
                tracing::debug!(
                    "NotificationsLoaded: {} items ({} unread)",
                    notifications.len(),
                    unread
                );
            }

            DataMessage::NotificationsPageLoaded { notifications } => {
                // The page's own read: paint, count, no toasts.
                let unread = views::notifications::update_notifications_list(
                    &widgets.notifications_list_box,
                    &widgets.notifications_count_badge,
                    &widgets.notifications_destinations,
                    views::sidebar::family_sidebar_row_shown(&widgets.sidebar_list_box),
                    notifications,
                    &widgets.notifications_actions,
                    fauna_client,
                );
                state.borrow_mut().notifications_unread_count = unread;
            }

            DataMessage::SyncFilesLoaded { folder: _, files } => {
                // Per-set sync-file state feeds the Backups state report
                // (`data.sync.files`); the Media page no longer consumes it (the
                // explorer reads the cross-set `fauna.media.list` via MediaMachine).
                state.borrow_mut().sync_files = files.clone();
            }

            DataMessage::FolderMembersLoaded { name, members } => {
                retire_row_read_error(widgets, state, "fauna.folders.members.list", name);
                // The device roster is a lazy row-detail read (not owned by the
                // `DevicesMachine`); populate it into the expander row by name.
                // It paints the place EDITOR, so it needs the machine (the
                // `set_folder_place` write) and the client (the roster re-read
                // that repaints from nest truth afterwards).
                views::devices_folders::folders::populate_folder_members(
                    &widgets.folder_list_box,
                    name,
                    members,
                    &widgets.devices_machine,
                    fauna_client,
                );
            }

            DataMessage::FolderActorsLoaded {
                name,
                members,
                channel_id,
            } => {
                retire_row_read_error(widgets, state, "fauna.folders.members.list_actors", name);
                // The cross-user actor roster ("Shared with") is a lazy/eager
                // row-detail read; populate the section + `folder-shared-badge`
                // by name and wire each `folder-member-remove-button` (needs the
                // client + the set's derived channel id).
                //
                // The published-folder writer warning is state-based: each
                // member row asks the shared `writer_grant_reach` with the set's
                // audience as the machine's snapshot has it right now.
                let reach = views::devices_folders::folders::WriterReach::for_set(
                    &widgets.devices_machine,
                    name,
                );
                views::devices_folders::folders::populate_folder_actors(
                    &widgets.folder_list_box,
                    name,
                    members,
                    channel_id.as_deref(),
                    fauna_client,
                    &reach,
                );
            }

            DataMessage::FolderDevicesLoaded { name, devices } => {
                retire_row_read_error(widgets, state, "fauna.folders.devices", name);
                // The device-activity roster is a lazy/push-refreshed row-detail
                // read (not owned by the `DevicesMachine`); populate it into the
                // expander row by name — same shape as the member roster above,
                // just re-runnable in place since `PushEvent::SyncChanged` (below)
                // sends this again on every recorded change while the row stays
                // expanded.
                views::devices_folders::folders::populate_folder_devices(
                    &widgets.folder_list_box,
                    name,
                    devices,
                );
            }

            DataMessage::FolderDestinationsLoaded {
                name,
                folder_id,
                places,
            } => {
                retire_row_read_error(widgets, state, "fauna.backup.destination.list", name);
                // The destination-places section is a lazy/mutation-refreshed
                // row-detail read; populate it into the expander row by name
                // (needs `folder_id` + the client to wire the attach/detach
                // handlers).
                views::devices_folders::folders::populate_folder_destinations(
                    &widgets.folder_list_box,
                    name,
                    *folder_id,
                    places,
                    fauna_client,
                );
            }

            DataMessage::FolderRowReadFailed { name, read, error } => {
                // The banner text an `ActionResult::Failed` with this context
                // painted before the read had its own message — same words,
                // same toast — now also remembered as the read's own.
                let message = format!("{read}: {error}");
                show_toast(widgets, &message);
                set_error_message(widgets, &message);
                if widgets.error_label.text().as_str() == message {
                    state
                        .borrow_mut()
                        .folder_row_read_errors
                        .put(read, name, message);
                }
            }

            DataMessage::FolderPendingSharesLoaded { shares } => {
                // The recipient-side "Shared with you" staged shares — a
                // page-level read (not `DevicesMachine` state); cached (not
                // just re-painted) because the co-present ceremony's own
                // invitations continue the SAME indexed `folder-pending-share`
                // list, and the two are independent async round-trips that
                // must never clobber each other's already-painted rows.
                let mut s = state.borrow_mut();
                s.folder_pending_shares = shares.clone();
                views::devices_folders::folders::populate_pending_shares(
                    &widgets.folder_pending_shares_box,
                    &s.folder_pending_shares,
                    fauna_client,
                );
                #[cfg(feature = "p2p-share")]
                {
                    views::devices_folders::folders::populate_group_invitations(
                        &widgets.folder_pending_shares_box,
                        &s.group_shares.invitations,
                        fauna_client,
                        &widgets.offline_share_state,
                    );
                    widgets.folder_pending_shares_group.set_visible(
                        !s.folder_pending_shares.is_empty()
                            || !s.group_shares.invitations.is_empty(),
                    );
                }
                #[cfg(not(feature = "p2p-share"))]
                widgets
                    .folder_pending_shares_group
                    .set_visible(!s.folder_pending_shares.is_empty());
            }

            // The co-present ceremony's group-share surface — pending
            // consent-card invitations AND the shared sets this device can
            // actually read (`p2p.md` § Offline share initiation, row 334).
            // Cached for the same reason `FolderPendingSharesLoaded` caches
            // its half — see that arm's comment.
            #[cfg(feature = "p2p-share")]
            DataMessage::GroupSharesLoaded { views: group_views } => {
                let mut s = state.borrow_mut();
                s.group_shares = group_views.clone();
                views::devices_folders::folders::populate_pending_shares(
                    &widgets.folder_pending_shares_box,
                    &s.folder_pending_shares,
                    fauna_client,
                );
                views::devices_folders::folders::populate_group_invitations(
                    &widgets.folder_pending_shares_box,
                    &s.group_shares.invitations,
                    fauna_client,
                    &widgets.offline_share_state,
                );
                widgets.folder_pending_shares_group.set_visible(
                    !s.folder_pending_shares.is_empty() || !s.group_shares.invitations.is_empty(),
                );
                drop(s);
                // The same read's other half: the shared sets this device can
                // read list as `folder-row`s, painted from here and nowhere
                // else, so a card and its landed set never disagree.
                (widgets.repaint_group_scopes)(&group_views.scopes);
            }

            // A bind door came back with this session's seat — the panel's,
            // after `offline-share-button` / `offline-receive-button` opened
            // it, or the share plane's driver. Nothing to fold: both went
            // through the panel state's `SessionSeat`, so the seat is already
            // the panel's in either order. Repaint.
            #[cfg(feature = "p2p-share")]
            DataMessage::OfflineShareSeatBound | DataMessage::SharePlaneSeatBound => {
                views::devices_folders::folders::render_offline_share(
                    &widgets.offline_share,
                    &widgets.offline_share_state.borrow().view(),
                );
            }

            // A pump pass moved the transfer surface's state cell: repaint the
            // six ids from it. Payload-free — the cell is the truth, and the
            // driver posts this only on actual change.
            #[cfg(feature = "p2p-share")]
            DataMessage::SharePlaneChanged => {
                let state = crate::share_glue::state();
                views::devices_folders::folders::render_share_transfers(
                    &widgets.share_transfer,
                    state.as_ref(),
                );
            }

            // The account store may have changed under an open page: re-drive
            // that page's own load (reload semantics — the same refetch a
            // same-page nav fires). Any other page reads fresh on its next
            // visit, so nothing runs for it.
            // The account store came up: what an open surface read before it
            // and was refused not-ready reads again — the Mail page's custody,
            // which its enable toggle and the rail's mail rows wait on
            // (`ui/mail-settings.md` § Errors & edge cases, *Controls wait for
            // their reads*; tui's `App::store_ready_page_ops`).
            DataMessage::AccountStoreReady => crate::settings::account_store_ready(),

            DataMessage::AccountStoreChanged => {
                use crate::store_surfaces::StoreSurface;
                // The reporter-side hide list is a render source on every
                // page, not a page's own data, so it re-reads whatever page
                // is open — another own device may have hidden or shown an
                // account again (`moderation.md` § Corollary; tui's
                // `report::spawn_load_hidden` on the same notice).
                crate::report::load_hidden_content(fauna_client);
                // An unresolved mail custody re-reads: where this app is a
                // plain reader/writer of a store the sync agent hosts, its
                // reads are refused not-ready until the agent's first listing
                // of the fleet scope lands — a sibling's commit, this notice,
                // which can come after `AccountStoreReady` (`ui/mail-settings.md`
                // § *Controls wait for their reads*; tui's
                // `App::store_changed_settings_ops`). A resolved read is never
                // read again.
                crate::settings::account_store_changed();
                // An unresolved Address Book read re-runs: custody's first
                // listing — and the key the first-connect mint writes — land
                // as a store walk, which is this notice (`ui/contacts.md`
                // § Errors & edge cases; tui's `contacts::store_resync_op`).
                if widgets.address_book.is_showing()
                    && widgets.address_book.read.get()
                        == fauna_client_carddav::AddressbooksReadState::Unresolved
                {
                    fauna_client.fetch_addressbooks();
                }
                let open = crate::store_surfaces::open_surface(
                    widgets.content_stack.visible_child_name().as_deref(),
                    widgets.settings_sub_stack.visible_child_name().as_deref(),
                );
                match open {
                    // The sealed scorers load only inside the manager's
                    // reload; Trending is preserved (not a `selected_feed`).
                    Some(StoreSurface::Feed) => {
                        if let Some(m) = crate::feed::host::manager() {
                            fauna_client
                                .runtime_handle()
                                .spawn(async move { m.refresh_current_feed().await });
                        }
                    }
                    // The destination list, its succession marks and live
                    // status; the snapshot half reads nest state.
                    Some(StoreSurface::Backups) => (widgets.backups_destinations_refresh)(),
                    // The refused-change list only — the calendars beside it
                    // are the nest's, not the store's — unless the calendar
                    // read is still unresolved: custody's first listing lands
                    // as a store walk, which is this notice, so the whole load
                    // re-runs then (`ui/events.md` § *No calendar to hold an
                    // event*, ruling 2; tui's `store_resync_op`). A settled
                    // read is left to the page's poll.
                    Some(StoreSurface::Events) => {
                        let unresolved = widgets
                            .events_handles
                            .calendar
                            .state
                            .borrow()
                            .create_gate
                            .read
                            == fauna_client_caldav::CalendarsReadState::Unresolved;
                        if unresolved {
                            fauna_client.fetch_calendars();
                        } else {
                            fauna_client.fetch_refused_changes();
                        }
                    }
                    Some(surface) => (widgets.settings_store_resync)(surface),
                    None => {}
                }
            }

            // This side's ceremony progressed — begin / consent / decline all
            // report through this one variant.
            #[cfg(feature = "p2p-share")]
            DataMessage::OfflineShareProgressed { status } => {
                widgets.offline_share_state.borrow_mut().status = *status;
                views::devices_folders::folders::render_offline_share(
                    &widgets.offline_share,
                    &widgets.offline_share_state.borrow().view(),
                );
                // A ceremony that landed a scope lists it on the page the user
                // is looking at: re-read the group listing now, not at the
                // next nav edge.
                if status.lands_a_scope() {
                    fauna_client.fetch_group_shares();
                }
            }

            // A ceremony step failed — the brake refused, the dial failed, or
            // a consent/decline round-trip errored. A bind that never
            // produced a seat closes the panel again: the open was
            // optimistic, and a panel over a listener that never came up
            // would invite the user to type a code that can never work. A
            // ceremony that failed on a LIVE seat keeps its panel — there the
            // user can read the error and try again without re-navigating
            // (mirrors tui's `Outcome::OfflineShareFailed`).
            #[cfg(feature = "p2p-share")]
            DataMessage::OfflineShareFailed { message } => {
                let mut s = widgets.offline_share_state.borrow_mut();
                if s.seat().is_none() {
                    s.panel =
                        fauna_client_capabilities::group_ceremony_view::OfflineSharePanel::Closed;
                    s.peer_code_input.clear();
                }
                // The terminal status flip tui's own `Outcome::OfflineShareFailed`
                // makes (settings/mod.rs) — missing here left a failed ceremony
                // showing only the transient global banner while the panel's own
                // status readout stayed on whatever it was before the failure,
                // never reaching `Failed` at all (measured:
                // `test_offline_share_two_seat.py`'s three ceremony-outcome tests).
                s.status = fauna_client_capabilities::group_ceremony_view::CeremonyStatus::Failed;
                drop(s);
                views::devices_folders::folders::render_offline_share(
                    &widgets.offline_share,
                    &widgets.offline_share_state.borrow().view(),
                );
                // The global banner — the same `ActionResult::FailedLocalized`
                // path `accept_folder_share`/`decline_folder_share` already use
                // for a folder-sharing failure.
                set_error_message(widgets, message);
            }

            DataMessage::MessageKindSnapshotsLoaded { snapshots } => {
                views::backups::restore::populate_snapshot_select(
                    &widgets.backups_restore,
                    snapshots,
                );
            }

            DataMessage::MessageKindRestored { config_present } => {
                show_toast(widgets, &common::success_detail("message_kind_restored"));
                // The restore wrote a restore_history row; refresh the history
                // section (which re-fires per-row divergence).
                fauna_client.fetch_restore_history();
                // `restore-progress` reaches its TERMINAL state here and nowhere
                // else — the click arms `Running` — and `restore-warning` is
                // decided in the same pass, so a reader that sees DONE sees the
                // advisory's final verdict (`../../docs/goal/ui/backups.md`
                // § Restore from backup destination).
                widgets
                    .backups_restore
                    .progress
                    .set_text(crate::i18n::strings::backups::RESTORE_PROGRESS_DONE);
                widgets.backups_restore.warning.set_visible(!config_present);
            }

            DataMessage::RestoreHistoryLoaded { rows } => {
                views::backups::restore::populate_restore_history(
                    &widgets.backups_restore,
                    rows,
                    fauna_client,
                );
                // Fire one divergence fetch per row to fill the banners.
                for row in rows {
                    fauna_client.fetch_restore_divergence(row.snapshot_id);
                }
            }

            DataMessage::RestoreDivergenceLoaded { snapshot_id, rows } => {
                views::backups::restore::populate_divergence(
                    &widgets.backups_restore,
                    *snapshot_id,
                    rows,
                );
            }

            DataMessage::AccountLoaded { handle } => {
                // Persist the handle so the status bar and account settings
                // page don't show "(not loaded)" after a fresh sign-in. The
                // auth-token response doesn't carry the handle, so we fetch
                // /api/v1/account separately after auth success.
                crate::settings::set_handle(handle.clone());
                // No cache write and no identity-cell paint here: the
                // server-data cache has ONE writer, the verify reply
                // (`long-term-store.md` § Cross-app server-data cache), and
                // `IdentityRefreshed` repaints the cell from it.
                if let Some(h) = handle.as_deref() {
                    state.borrow_mut().handle = h.to_string();
                }
            }

            DataMessage::IdentityRefreshed {
                handle,
                domain,
                tier,
            } => {
                // Authoritative refresh from /api/v1/auth/verify on launch:
                // overwrite both the in-memory state and the libsecret
                // cache (already written by FaunaClient::silent_sign_in
                // before this message; this branch updates the UI and the
                // conversations session's live self-address cell).
                crate::settings::set_handle(Some(handle.clone()));
                state.borrow_mut().handle = handle.clone();
                // The identity cell re-reads the cache this reply just wrote
                // (handle, domain AND tier — `settings.md` § Layout & flow
                // item 1).
                views::status::paint_identity_cell(
                    &widgets.status_handle_row,
                    &widgets.status_tier_row,
                );
                // The ONE self-heal call (`conversations.md` § State & data
                // shape → *Self-address: live, never baked*): a session built
                // before this refresh landed (empty cache) starts sending, and
                // a server-side handle rename reaches the SMTP `From:`, the MLS
                // same-nest routing domain, and the reply-all self-drop — no
                // backend rebuilt, no compose-path re-register. Only a full
                // `<handle>@<domain>` is pushed; while unresolved the empty
                // cell keeps the honest local-refusal floor.
                if !handle.is_empty()
                    && !domain.is_empty()
                    && let Some(session) = crate::conversations::conv_backend::active_session()
                {
                    session.set_self_address(format!("{handle}@{domain}"));
                }
                // The profile SELF header shows `<handle>@<current primary>`,
                // read at render time — repaint it now the cache has moved.
                views::profile::repaint_self_headers();
                let _ = tier; // the identity cell re-read the cache above
            }

            DataMessage::QuotaLoaded { quota } => {
                views::status::update_quota(&widgets.status_handles(), quota);
            }

            DataMessage::NodeLegLoaded { node } => {
                views::status::update_node_leg(&widgets.status_handles(), node);
            }

            DataMessage::FeaturesLoaded { rows } => {
                views::status::update_features(&widgets.status_handles(), rows);
            }

            DataMessage::FeatureLimitsAuthored { host, result } => {
                crate::feature_editor::set_surface(*host, result.clone());
                repaint_feature_limits(*host);
            }

            DataMessage::FeatureLimitWritten {
                host,
                status,
                editor,
            } => {
                crate::feature_editor::set_written(
                    *host,
                    status.clone(),
                    editor.as_deref().cloned(),
                );
                // The re-read IS the confirmation: the summaries (admin) and the
                // transparency rows above them (self) repaint from the nest.
                match host {
                    crate::feature_editor::Host::Admin => fauna_client.fetch_feature_limits(*host),
                    crate::feature_editor::Host::SelfTier => fauna_client.fetch_features(),
                    // The Family page's own status re-read re-folds the rows.
                    crate::feature_editor::Host::Guardian => views::family::refresh_page(),
                }
                repaint_feature_limits(*host);
            }

            DataMessage::RegionReplies { replies } => {
                // Verified and folded in shared Rust; the device record is
                // persisted and the render engine re-armed inside. The feed and
                // thread surfaces compose the new rule sets on their next build,
                // exactly as a guardian-floor change does.
                crate::region::apply_replies(replies.clone());
                crate::region::paint_settings(&widgets.status_region_rows_box);
            }

            DataMessage::NestInfoRead { info } => {
                // Verified and kept in shared Rust; the book is persisted, the
                // render engine re-armed, the social surfaces repainted, and
                // the notice and the rules surface repainted inside.
                crate::nest_rules::apply_info(info);
            }

            DataMessage::SyncStatusSummaryLoaded { files_synced } => {
                views::status::update_files_synced(&widgets.status_handles(), *files_synced);
            }

            DataMessage::HandleResolved { result } => {
                // Populate the contact-find results list with the resolved actor.
                let list = &widgets.find_results_list_box;
                while let Some(child) = list.first_child() {
                    list.remove(&child);
                }
                if let Some(actor_id) = result.get("actor_id").and_then(|v| v.as_str()) {
                    let handle = result
                        .get("handle")
                        .and_then(|v| v.as_str())
                        .unwrap_or(actor_id);
                    // The nest echoes the resolved domain (the typed `@domain` for a
                    // multi-domain handle, else its canonical/identity domain), so the
                    // row shows `bob@domain2` — parity with the web find-result span
                    // (contacts/+page.svelte `{handle}@{domain}`). Guard the rare
                    // empty-domain case (a search result with no domain) back to the bare `@handle`.
                    let domain = result.get("domain").and_then(|v| v.as_str()).unwrap_or("");
                    // The row's `contact-actor-id-result` carries the full id, so
                    // this label is the address alone.
                    let display = if handle == actor_id {
                        actor_id.to_string()
                    } else if domain.is_empty() {
                        format!("@{handle}")
                    } else {
                        format!("{handle}@{domain}")
                    };
                    // The nest the lookup resolved on — present only for a peer
                    // actor — travels with the row into its knock.
                    let nest_url = result
                        .get("nest_url")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let row = views::contacts::find::build_find_result_row(
                        &display,
                        actor_id,
                        nest_url,
                        fauna_client,
                    );
                    list.append(&row);
                    list.set_visible(true);
                } else {
                    // No result — show a "not found" label.
                    let label =
                        gtk::Label::new(Some(crate::i18n::strings::contacts::HANDLE_NOT_FOUND));
                    label.add_css_class("dim-label");
                    label.set_margin_top(8);
                    label.set_margin_bottom(8);
                    let row = gtk::ListBoxRow::new();
                    row.set_child(Some(&label));
                    row.set_selectable(false);
                    list.append(&row);
                    list.set_visible(true);
                }
            }

            DataMessage::KeyPackageCountLoaded { count } => {
                // Paint only — tui's shape (its count read never mints). This
                // count is fetched when the build-once settings shell mounts at
                // login, i.e. BEFORE the session's `__mls` replica restore, and a
                // mint then loses its private init keys to the restore's
                // provider swap while its packages stay published: after a
                // succession the replica holds the predecessor's provider, so
                // every invitation to the recovered account then found a
                // package no device could open. Login replenish is the
                // session's own, after the restore (`start_receive_loop`); the
                // Encryption page's refresh button is the manual one.
                crate::settings::encryption::update_key_count(*count);
                // The same read is the Status page's MLS leg (`status-mls-*`).
                views::status::update_key_packages(&widgets.status_handles(), u64::from(*count));
            }

            DataMessage::KeyPackageCountFailed { error } => {
                // The Status page's MLS leg stays absent (`status.md` § State &
                // data shape: `None` until the read resolves); the Encryption
                // page says why on its own `error-message`.
                tracing::warn!("fauna.conversations.keypackage.count: {error}");
                crate::settings::encryption::show_count_error(error);
            }

            DataMessage::MessagesLoaded {
                conversation_id,
                messages,
            } => {
                // Individual message loading is used by the conversation detail view.
                // The detail pane manages its own display; we just log receipt here.
                tracing::debug!(
                    "MessagesLoaded: conversation_id={}, {} messages",
                    conversation_id,
                    messages.len()
                );
            }

            DataMessage::InboxModeLoaded { mode } => {
                // Record the account's REAL mode and repaint the Privacy page's
                // radio group. Until 2026-08-05 this arm logged and dropped the
                // reply while the group painted a hard-coded "open", so Settings
                // → Privacy told every account its inbox was open to everyone. Enforcement is nest-side, so what
                // broke was the user's ability to see and trust the setting —
                // which on a privacy control is not cosmetic.
                crate::settings::apply_loaded_inbox_mode(mode);
                tracing::debug!("InboxModeLoaded: mode={mode}");
            }

            DataMessage::HandleChanged { new_handle } => {
                // User changed their handle via the settings account tab.
                // Update status view, state, and the settings cache so a
                // re-opened Settings → Account shows the new value.
                {
                    let mut s = state.borrow_mut();
                    s.handle = new_handle.clone();
                }
                crate::settings::set_handle(Some(new_handle.clone()));
                // The identity cell stays on the cache until the session's
                // identity follow lands the renamed handle there.
                views::status::paint_identity_cell(
                    &widgets.status_handle_row,
                    &widgets.status_tier_row,
                );
            }

            DataMessage::RecoveryStatusLoaded { result } => {
                crate::settings::apply_recovery_status(result.clone());
            }

            DataMessage::PendingActionsLoaded { result } => {
                crate::settings::apply_pending_actions(result.clone());
            }

            DataMessage::RecoveryKitMinted { result } => {
                crate::settings::apply_recovery_kit_minted(result.clone());
            }

            DataMessage::RecoveryKitRepaired { result } => {
                crate::settings::apply_recovery_repaired(result.clone());
            }

            DataMessage::RecoverySucceeded { outcome } => {
                crate::settings::apply_recovery_succeeded(outcome);
            }

            DataMessage::SweepRetried { result } => {
                crate::settings::apply_sweep_retried(result);
            }

            DataMessage::OwedSweepDischarged { result, successor } => {
                crate::settings::apply_owed_sweep_discharged(result, successor);
            }

            DataMessage::AftermathProgress(update) => {
                crate::settings::apply_aftermath_progress(update.clone());
            }

            // Fired under the previous identity (an account switch while the read was in
            // flight): its thresholds must not bind the incoming account
            // (family-client-enforcement.md § Content policy).
            DataMessage::SpamPreferencesLoaded { generation, .. }
                if !crate::actor_scope::poll_still_current(*generation) => {}

            DataMessage::SpamPreferencesLoaded { prefs, .. } => {
                // Cache the viewer's own spam/phishing thresholds for content-policy
                // render enforcement (family-safety.md § Content policy — the every-user
                // own-threshold collapse that un-darks moderation.md § Categories &
                // enforcement item 1). `content_policy::verdict_for` composes these into
                // both the feed and conversations render, strictest-wins with any
                // guardian floor. Fetched at login (below, beside check_family_status)
                // so it is live before the first feed/thread render, and re-set on every
                // privacy-page save.
                crate::content_policy::set_spam_preferences(Some(prefs.clone()));
                // The Privacy page's thresholds and `save-spam-prefs` follow the
                // nest-confirmed value (fetch reply or save echo).
                crate::settings::apply_loaded_spam_preferences(Some(prefs));
                // (The settings privacy-page widgets are built locally in
                // settings/privacy.rs and aren't reachable from here, so the slider
                // load-back stays a parity follow-up — tracked internally.)
                tracing::debug!(
                    "SpamPreferencesLoaded: spam={} phishing={}",
                    prefs.spam_threshold,
                    prefs.phishing_threshold
                );
            }

            DataMessage::UpdateAvailable { version, url } => {
                // The sign-in look paints the same Settings → General notice the
                // asked check does; the toast is its attention-getter.
                crate::settings::general::show_update_notice(version, url);
                let toast = adw::Toast::new(&format!(
                    "Fauna {}",
                    crate::i18n::strings::settings::general_page::update_available(version)
                ));
                toast.set_button_label(Some(common::DOWNLOAD));
                toast.set_timeout(0); // persistent
                let url_clone = url.clone();
                toast.connect_button_clicked(move |_| {
                    gtk::UriLauncher::new(&url_clone).launch(
                        gtk::Window::NONE,
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                });
                widgets.toast_overlay.add_toast(toast);
            }

            DataMessage::OpenUrl { url } => {
                gtk::UriLauncher::new(url).launch(
                    gtk::Window::NONE,
                    gio::Cancellable::NONE,
                    |_| {},
                );
            }

            DataMessage::AdminStatusLoaded { is_admin } => {
                tracing::debug!("AdminStatusLoaded: is_admin={}", is_admin);
                widgets.bridges_plugins.set_admin(*is_admin);
                // The Admin sidebar row, painted from the shared admin-entry
                // answer: absent for a non-admin (`admin.md` § Errors & edge
                // cases, *Role and state gates answer one `Possibility` too*).
                views::sidebar::paint_admin_sidebar_row(&widgets.sidebar_list_box, *is_admin);
                if *is_admin {
                    fauna_client.fetch_plugins();
                    // The admin auto-default (long-term-store.md § Multi-account
                    // evolution: "Default off; a client turns it on for its admin
                    // identity"). This nav gate — the one that reveals the Admin row
                    // — is linux's `am-i-admin = true` observation, and a switch
                    // rebuilds the session, so it re-fires on every switch. The
                    // registry never learns admin-ness itself; the client decides.
                    // Idempotent, and it never overrides an explicit user choice
                    // (`require_confirm_user_set` pins an OFF forever).
                    auto_enable_require_confirm_for_active_admin();
                    // Report the nest's public host-address (admin-gated, once per
                    // session) so ACME HTTP-01 gates on the strong resolve-check
                    // (domains-and-tls-bootstrap.md § Host-address acquisition). The
                    // linux twin of the native FFI / web reportHostAddress; the
                    // shared fn never publishes a private/LAN address. Fire-and-forget.
                    fauna_client.report_host_address();
                    // Fetch admin data.
                    fauna_client.fetch_admin_users();
                    fauna_client.fetch_admin_tiers();
                    fauna_client.fetch_admin_membership_tiers();
                    fauna_client.fetch_own_membership_tier_names();
                    fauna_client.fetch_registration_mode();
                    fauna_client.fetch_nest_serving_port();
                    fauna_client.fetch_nest_region();
                    fauna_client.fetch_nest_web_app_origin();
                    fauna_client.fetch_nest_update_channel();
                    fauna_client.fetch_feature_limits(crate::feature_editor::Host::Admin);
                    fauna_client.fetch_oauth_issuer_keys();
                    fauna_client.fetch_nest_os_maintenance();
                    fauna_client.fetch_admin_invite_codes();
                    fauna_client.fetch_admin_invite_requests();
                    fauna_client.fetch_admin_pending_actions();
                    fauna_client.fetch_local_domains();
                    fauna_client.fetch_pending_bridges();
                    // No `fetch_custody_hosting` here: the page reads the
                    // registry on entry (`views::admin`), for the same reason
                    // as the Logs ring below.
                    fauna_client.fetch_dns_records();
                    fauna_client.fetch_admin_services();
                    fauna_client.fetch_forwarders();
                    // No `fetch_admin_logs` here: the Logs page fetches the ring
                    // on entry (`views::admin`), and a login-time fetch's reply,
                    // landing after an entry fetch's, would paint the older ring.
                    fauna_client.fetch_admin_audit(None);
                }
            }

            DataMessage::FamilyStatusLoaded {
                supervised_by,
                ward_count,
                incoming_transfer_count,
                snapshot,
                usage_today_minutes,
                own_policy,
                contact_requests,
                feed_requests,
            } => {
                // Clause 2 of the unfetched-policy ruling (family-safety.md
                // § Content policy): this read succeeded, so remember it. Only
                // a successful read reaches here — `family_status_loaded` maps
                // Err to no message at all — so clause 1 holds by construction.
                crate::supervision_snapshot::persist(snapshot);
                // The ward's own asks, for the refused-send surfaces — gated on
                // `supervised_by` for the same reason the content floor is: a
                // graduated account has no guardian to be waiting on.
                crate::ward_asks::set_from_status(
                    supervised_by.is_some(),
                    own_policy.as_ref(),
                    contact_requests.clone(),
                    feed_requests.clone(),
                );
                views::bridges::detail::repaint_source_asks();
                // Screen time (family-safety.md § Screen time): the supervised
                // viewer's own policy + guardian drive the global
                // `screen-time-lock`. Recorded on EVERY status read, so a
                // guardian's edit takes effect on the ward's next read; the
                // repaint below is what makes it visible without a navigation.
                crate::screen_lock::set_ward_screen_time(
                    snapshot.screen_time,
                    supervised_by.clone(),
                    *usage_today_minutes,
                );
                crate::screen_lock::refresh(
                    &widgets.screen_lock_overlay,
                    widgets.content_stack.visible_child_name().as_deref(),
                );
                // The budget half needs a heartbeat (§ Screen time: daily-budget
                // enforcement needs cross-device accounting). Armed on any status
                // read that finds a budget set, idempotently — the same shape as
                // the Guardian Notify flush below.
                if snapshot.screen_time.and_then(|p| p.daily_minutes).is_some() {
                    start_usage_heartbeat_poll(fauna_client);
                }
                // Render enforcement on both social surfaces (family-safety.md
                // § Content policy): the supervised viewer's own guardian content
                // floor drives whether the feed AND conversations collapse/block a
                // flagged item. Set before the next render (status is read
                // post-auth, ahead of feed/thread population); a rebuild after
                // login/nav/inject enforces it via `content_policy::verdict_for`.
                crate::content_policy::set_ward_content_policy(snapshot.content_policy.clone());
                // Guardian Notify (family-safety.md § Guardian Notify): the ward's
                // client counts its guardian-floor enforcement events only while the
                // knob is on, and the flush tick (started here, idempotently) reports
                // the batch ≤ hourly. Started on any status read that finds the knob
                // on, so enabling it on reconnect also arms reporting.
                let notify_on = snapshot.content_notify;
                crate::content_policy::set_ward_content_notify(notify_on);
                if notify_on {
                    start_notify_flush_poll(fauna_client);
                }
                // `family-tab` appears when `fauna.family.status` returns ANY
                // relationship — guardian or supervised — OR a pending/incoming
                // transfer (family-safety.md § Graduation & transfer →
                // Visibility: a proposed guardian with no other family
                // relationship must still reach the prompt; an outgoing pending
                // proposal implies wards > 0, already covered). The one rule is
                // the shared `has_family_surface`, never re-derived here.
                if fauna_client_family::forms::has_family_surface(
                    supervised_by.is_some(),
                    *ward_count,
                    *incoming_transfer_count,
                ) {
                    views::sidebar::show_family_sidebar_row(&widgets.sidebar_list_box);
                }
                // The global `supervised-indicator` is for the SUPERVISED side
                // only ("This account is supervised by X"), so a guardian who is
                // not themself supervised never sees it. Its label must carry the
                // guardian's handle.
                match supervised_by {
                    Some(guardian) => {
                        widgets
                            .supervised_indicator
                            .set_label(&family::supervised_indicator(guardian));
                        widgets.supervised_indicator.set_visible(true);
                    }
                    None => widgets.supervised_indicator.set_visible(false),
                }
            }

            DataMessage::AdminDashboardLoaded { snapshot } => {
                views::admin::update_admin_dashboard(&widgets.admin_handles, snapshot);
            }

            DataMessage::AdminUsersLoaded {
                reply,
                picker_users,
            } => {
                views::admin::update_users_page(&widgets.admin_handles, reply, fauna_client);
                // Every admin actor picker draws its options from every account on
                // the nest, never this page (admin.md § 2 → *Which accounts a
                // picker offers*): cache the list, then re-render admin-dns and
                // refill both guardian pickers. A failed every-account read leaves
                // the pickers on the list they had.
                if let Some(users) = picker_users {
                    views::admin::set_admin_picker_users(
                        &widgets.admin_handles,
                        users.as_slice(),
                        fauna_client,
                    );
                }
            }

            DataMessage::AdminTiersLoaded { reply } => {
                views::admin::update_tiers(&widgets.admin_handles, reply, fauna_client);
            }

            DataMessage::AdminUserUpdated => {
                // Refresh the list (at the current page) so the changed row
                // reflects its new tier / eviction state.
                fauna_client.fetch_admin_users_page(widgets.admin_handles.users_offset.get());
                // A roster grant / revoke schedules a pending admin action —
                // re-list so the Pending admin actions section shows it.
                fauna_client.fetch_admin_pending_actions();
            }

            DataMessage::AdminTierUpdated => {
                // Refetch so the edited row re-renders from the persisted caps
                // (the page stays authoritative on the nest's stored definition).
                fauna_client.fetch_admin_tiers();
            }

            DataMessage::AdminTierAdded => {
                // The form clears only now: a refused name keeps what was typed.
                views::admin::clear_tier_add_form(&widgets.admin_handles);
                // A refusal left on the banner by an earlier attempt is stale now.
                clear_error_message(widgets);
                fauna_client.fetch_admin_tiers();
            }

            DataMessage::AdminTierDeleted => {
                // A refusal left on the banner by an earlier attempt is stale now.
                clear_error_message(widgets);
                fauna_client.fetch_admin_tiers();
            }

            DataMessage::AdminMembershipTiersLoaded { reply } => {
                *widgets.admin_handles.last_membership_tiers.borrow_mut() = Some(reply.clone());
                views::admin::update_membership_tiers(&widgets.admin_handles, fauna_client);
            }

            DataMessage::OwnMembershipTierNamesLoaded { names } => {
                *widgets.admin_handles.own_membership_tier_names.borrow_mut() = names.clone();
                views::admin::update_membership_tiers(&widgets.admin_handles, fauna_client);
            }

            DataMessage::AdminMembershipTierUpdated => {
                // Refetch so the edited row re-renders from the persisted state
                // (the page stays authoritative on the nest's stored designation).
                fauna_client.fetch_admin_membership_tiers();
            }

            DataMessage::RegistrationModeLoaded {
                mode,
                max_free_users,
                age_verification_required,
            } => {
                views::admin::set_registration_mode(
                    &widgets.admin_handles,
                    mode.as_deref(),
                    *max_free_users,
                    *age_verification_required,
                );
            }

            DataMessage::RegistrationModeSaved => {
                // Re-seed the section from the persisted posture (the write
                // succeeded) — the re-read IS the confirmation.
                fauna_client.fetch_registration_mode();
            }

            DataMessage::NestServingPortLoaded { port, fronted } => {
                views::admin::set_nest_serving_port(&widgets.admin_handles, *port, *fronted);
            }

            DataMessage::NestServingPortSaved => {
                // Re-seed the entry from the persisted port (the write succeeded).
                fauna_client.fetch_nest_serving_port();
            }

            DataMessage::NestRegionLoaded { view } => {
                views::admin::set_nest_region(&widgets.admin_handles, view);
            }

            DataMessage::NestRegionSaved => {
                // Re-seed the section from the persisted declaration (the write
                // succeeded) — the re-read IS the confirmation.
                fauna_client.fetch_nest_region();
            }

            DataMessage::NestWebAppOriginLoaded { view } => {
                views::admin::set_nest_web_app_origin(&widgets.admin_handles, view);
            }

            DataMessage::NestUpdateChannelLoaded { view } => {
                views::admin::set_nest_update_channel(&widgets.admin_handles, view);
            }

            DataMessage::NestOsMaintenanceLoaded {
                host_status_present,
                security_updates_pending,
                reboot_pending,
            } => {
                views::admin::set_nest_os_maintenance(
                    &widgets.admin_handles,
                    *host_status_present,
                    *security_updates_pending,
                    *reboot_pending,
                );
            }

            DataMessage::NestHostRestartRequested => {
                // The flag is written; refetch so the indicator reflects it.
                fauna_client.fetch_nest_os_maintenance();
            }

            DataMessage::AdminServicesLoaded { reply } => {
                views::admin::update_services(&widgets.admin_handles, reply);
            }

            DataMessage::AdminLogsLoaded { reply } => {
                views::admin::update_admin_logs(&widgets.admin_handles, reply);
            }

            DataMessage::AdminAuditLoaded { result } => {
                views::admin::update_admin_audit(&widgets.admin_handles, result);
            }

            DataMessage::AdminServiceUpdated => {
                // Refetch so the toggle active state + status badge reflect the
                // applied flag (the nest echoes the write, but a refetch keeps the
                // page authoritative on the persisted intent).
                fauna_client.fetch_admin_services();
            }

            DataMessage::AdminInviteCodesLoaded { reply } => {
                views::admin::update_invite_codes(&widgets.admin_handles, reply, fauna_client);
            }

            DataMessage::AdminInviteCodeDeleted => {
                fauna_client.fetch_admin_invite_codes();
            }

            DataMessage::AdminLocalDomainsLoaded { snapshot } => {
                views::admin::set_local_domains_snapshot(
                    &widgets.admin_handles,
                    snapshot,
                    fauna_client,
                );
            }

            DataMessage::AdminPendingBridgesLoaded { snapshot, read } => {
                views::admin::update_pending_bridges(
                    &widgets.admin_handles,
                    snapshot,
                    *read,
                    fauna_client,
                );
            }

            DataMessage::AdminCustodyHostingLoaded { snapshot } => {
                views::admin::update_custody_hosting(
                    &widgets.admin_handles,
                    snapshot.clone(),
                    fauna_client,
                );
            }

            DataMessage::AdminForwardersLoaded { snapshot, read } => {
                views::admin::set_forwarders_snapshot(
                    &widgets.admin_handles,
                    snapshot,
                    *read,
                    fauna_client,
                );
            }

            DataMessage::AdminDnsRecordsLoaded { snapshot } => {
                views::admin::set_dns_snapshot(&widgets.admin_handles, snapshot, fauna_client);
            }

            DataMessage::AdminDnsFormSaved { form } => {
                views::admin::close_dns_form(&widgets.admin_handles, *form);
            }

            DataMessage::AdminInviteCodeCreated { reply } => {
                // Surface the minted token copyable, then refetch the list so
                // the new code appears as a row.
                views::admin::show_minted_invite_code(&widgets.admin_handles, reply);
                fauna_client.fetch_admin_invite_codes();
            }

            DataMessage::AdminInviteRequestsLoaded { reply } => {
                views::admin::update_invite_requests(&widgets.admin_handles, reply, fauna_client);
            }

            DataMessage::AdminPendingActionsLoaded { reply } => {
                views::admin::update_admin_pending_actions(
                    &widgets.admin_handles,
                    reply,
                    fauna_client,
                );
            }

            DataMessage::AdminPendingActionDecided => {
                fauna_client.fetch_admin_pending_actions();
            }

            DataMessage::AdminInviteRequestDecided => {
                // Refresh the list so the row is removed (approved) or the
                // status updated (denied).
                fauna_client.fetch_admin_invite_requests();
                // An *approve* ADMITS a user, so the Users section is stale too —
                // and with it both guardian pickers, whose options are exactly the
                // non-suspended users (`refresh_guardian_pickers`, fired from the
                // `AdminUsersLoaded` arm). Without this, admitting a guardian and
                // then admitting a ward *under* them in the same session would
                // find the fresh guardian missing from the picker.
                fauna_client.fetch_admin_users_page(widgets.admin_handles.users_offset.get());
            }

            DataMessage::FactoryResetComplete {
                claim_code,
                nest_url,
                secret_hex,
                handle,
            } => {
                // The nest replied with the post-reset claim code and is now
                // restarting into the wipe. Tear down the authenticated session
                // (keeping credentials) and re-seed onboarding at claim-code with
                // the code pre-filled. The handler is registered in main.rs.
                tracing::info!("FactoryResetComplete: re-seeding onboarding at claim-code");
                crate::settings::trigger_factory_reset(
                    claim_code.clone(),
                    nest_url.clone(),
                    secret_hex.clone(),
                    handle.clone(),
                );
            }
            DataMessage::FactoryResetFailed { error } => {
                // On the page's own `error-message`, in the failure's own words —
                // a refused reset whose claim code could not be kept says
                // exactly that (`FACTORY_RESET_PERSIST_FAILED`), as tui and web
                // say it; a generic toast told the admin nothing about why.
                tracing::error!("FactoryResetFailed: {error}");
                views::admin::render_page_error(
                    &widgets.admin_handles.nest_error,
                    Some(error.as_str()),
                );
            }
            DataMessage::ServingEnablementRefused(message) => {
                set_error_message(widgets, message);
            }
            DataMessage::SeedRotateRosterLoaded { state } => {
                views::admin::set_seed_rotate_roster(&widgets.admin_handles, state.clone());
            }
            DataMessage::SeedRotated { status } => {
                views::admin::set_seed_rotate_status(&widgets.admin_handles, status.clone());
            }
            DataMessage::OauthKeysLoaded { keys } => {
                views::admin::set_oauth_keys(&widgets.admin_handles, keys.clone());
            }
            DataMessage::OauthDone { status, keys } => {
                views::admin::set_oauth_done(&widgets.admin_handles, status.clone(), keys.clone());
            }
            DataMessage::TakedownSubmitted { status } => {
                views::admin::set_takedown_status(&widgets.admin_handles, status.clone());
            }
            DataMessage::AppealSubmitted { error } => {
                views::moderation::finish_appeal(&widgets.moderation_page, error.clone());
            }
        },

        UiMessage::Action(action_msg) => match action_msg {
            ActionResult::Success { context } => {
                // ICS import/export show custom toasts below; skip the generic one.
                if !context.starts_with("ics_exported:")
                    && !context.starts_with("ics_imported:")
                    && !context.starts_with("data_exported:")
                {
                    show_toast(widgets, &common::success_detail(context));
                }
                // Both delayed verbs this page hosts feed the pending-actions
                // section (`settings.md` § Pending actions) rather than
                // applying immediately — re-list so the standing section
                // shows the freshly scheduled row. Deliberately does NOT feed
                // the new handle into any cache: the change has not applied.
                if context == "handle_changed" || context == "account_deleted" {
                    fauna_client.fetch_pending_actions();
                }
                // "message_sent" no longer triggers a refresh here: conversation
                // threads render off the shared `ConversationsManager` snapshot,
                // whose observer refreshes the list (and the tray badge) on send.
                // Group-page success contexts ("group_created" /
                // "group_invited" / "group_reaction" / "group_message_sent")
                // disappeared with the standalone Groups page. Group threads
                // now live on the unified conversations page; their refresh
                // path is the snapshot observer.
                // A confirm changes the row's status the same way an accept
                // makes the row: without its re-read the roster kept reading
                // "Accepted" until a push or a nav edge happened by (caught by
                // `test_contacts_edge_actions.py`'s confirm witness, 2026-09-22).
                if context == "knock_accepted"
                    || context == "knock_blocked"
                    || context == "knock_dismissed"
                    || context == "contact_confirmed"
                {
                    fauna_client.fetch_knocks();
                    fauna_client.fetch_contacts();
                }
                // `calendar_created` needs no re-read here: the create's own
                // re-listing already sent `CalendarsLoaded` (`client.rs`
                // `create_calendar`).
                // A landed guardian ask (contacts Find User, bridges) retires the
                // refusal the page put on `error-message` — the send is no longer
                // a dead end, and the pair now reads pending (`family-safety.md`
                // § Child-initiated contact requests, § Feed-source approvals).
                if context == "contact_requested" || context == "feed_source_requested" {
                    clear_error_message(widgets);
                }
                // A reply that went out retires the refusal an earlier,
                // unconfirmed attempt put on `error-message` (restricted-posts.md
                // (e): refused unchecked, sent once the answer is given) — the
                // banner must not keep calling a landed reply refused, as tui's
                // dialog does not.
                if context == "post_reply" {
                    clear_error_message(widgets);
                }
                if context == "event_created" || context == "event_deleted" {
                    // Re-fetch calendars (which triggers event loading).
                    fauna_client.fetch_calendars();
                }
                if context == "event_created" {
                    // The event exists now, so it is no longer a draft: empty
                    // the `"events"` rail and tick it, or relaunching would
                    // restore the text of an event already on the calendar
                    // (`events.md` § Persistence). Deliberately here on the
                    // SUCCESS result rather than at the submit click — a create
                    // that failed leaves the user's text where they can still
                    // see and retry it.
                    crate::views::events::drafts::clear();
                }
                // `rsvp_event` pushes the updated roster straight to the detail
                // panel via `EventAttendeesLoaded` (it computes the new roster
                // during its read-mutate-rewrite), so no post-RSVP attendee
                // re-fetch is needed here.
                if let Some(path) = context.strip_prefix("ics_exported:") {
                    show_toast(widgets, &events::calendar_exported(path));
                }
                if let Some(summary) = context.strip_prefix("ics_imported:") {
                    show_toast(widgets, summary);
                    // Re-fetch calendars to show newly imported events.
                    fauna_client.fetch_calendars();
                }
                if let Some(path) = context.strip_prefix("data_exported:") {
                    show_toast(
                        widgets,
                        &crate::i18n::strings::status::data_export::exported_to(path),
                    );
                }
                // The snapshot mutations no longer report through this channel:
                // every one of them is a `BackupsMachine` gesture that ends in
                // the machine's own re-read, so there is nothing to re-fetch by
                // hand and no dropdown to interrogate for the set to re-fetch
                // *for*. The friction-bar modal likewise closes from the render
                // pass, when the row it targets actually leaves the list.
                // Feed CRUD + bridge-feed subscribe/unsubscribe now go through
                // the shared `FeedManager`, which refreshes the relevant list +
                // notifies its observer itself — no app.rs refresh needed.
                if context == "bridge_linked"
                    || context == "bridge_unlinked"
                    || context == "bridge_settings_updated"
                    || context == "bridge_follow_added"
                    || context == "bridge_follow_removed"
                {
                    fauna_client.fetch_bridges();
                }
                // A follow / unfollow made with no nest rests in the outbox
                // (`account-offline-mutation.md` § The offline-mutation
                // contract): the page error clears and no list changes — the
                // bridges page paints only what the nest persisted.
                if context == crate::client::BRIDGE_FOLLOW_QUEUED {
                    clear_error_message(widgets);
                }
                if context == "plugin_install_opened" {
                    widgets.bridges_plugins.install_opened();
                }
                if context == "plugin_uninstalled" {
                    fauna_client.fetch_plugins();
                    fauna_client.fetch_plugin_cards();
                }
                if context == "plugin_bind_opened" {
                    widgets.bridges_plugins.bind_opened();
                }
                if context == "plugin_disconnected" || context == "plugin_setting_set" {
                    fauna_client.fetch_plugin_cards();
                }
                if context == "bluesky_linked" {
                    // Start periodic notification polling now that a bridge
                    // is linked. The endpoint is unified; the trigger is
                    // still bluesky-link-only as a follow-up.
                    start_notification_poll(fauna_client);
                }
                // `post_interaction` needs no refresh here: `interact_with_post`
                // now goes through `FeedManager::interact`, which folds the
                // nest's post-act counters into the loaded window and notifies —
                // so the tapped count moves without the full feed re-query this
                // arm used to do (which re-ranked the window under the user's
                // finger, since a like moves `content_meta.score`).
            }
            ActionResult::Failed { context, error } => {
                let fail_msg = format!("{}: {}", context, error);
                show_toast(widgets, &fail_msg);
                // A failed notifications list read: before any read resolved,
                // the page-wide actions are blocked with load-failed.
                if context == "fauna.notifications.list" {
                    widgets.notifications_actions.read_failed();
                }
                // A failed spam-preferences read: `save-spam-prefs` says the
                // read failed rather than offering a save over unknown values.
                if context == "fauna.spam.get_preferences" {
                    crate::settings::apply_loaded_spam_preferences(None);
                }
                // A restore that failed is not still running: hand
                // `restore-progress` back to its idle prompt so the banner is
                // the only thing reporting the failure. Leaving "Restoring…"
                // standing would claim work that stopped.
                if context == "message_kind_restored" {
                    widgets
                        .backups_restore
                        .progress
                        .set_text(crate::i18n::strings::backups::RESTORE_PROGRESS_IDLE);
                }
                // The consolidated `admin-users` hub owns a dedicated error
                // surface (`admin-users-action-error`); its three sections' action
                // failures route there, not the app-wide `error-message` banner
                // (admin.md § Errors — "Users (all three sections):
                // admin-users-action-error"). Everything else still uses the
                // global banner.
                if views::admin::is_users_hub_context(context) {
                    views::admin::set_users_action_error(&widgets.admin_handles, Some(&fail_msg));
                } else {
                    set_error_message(widgets, &fail_msg);
                }
            }
            ActionResult::FailedLocalized { message } => {
                // Already complete — no prefix to append. (The admin-users hub
                // routing above keys on a raw RPC `context`, which a resolved
                // sentence never is, so these always take the global banner.)
                show_toast(widgets, message);
                set_error_message(widgets, message);
            }
            ActionResult::ApiFailed {
                endpoint,
                status,
                message,
            } => {
                tracing::error!("API error {} {}: {}", status, endpoint, message);
                let msg = errors::api_error(&status.to_string(), message);
                show_toast(widgets, &msg);
                set_error_message(widgets, &msg);
            }
        },

        UiMessage::Realtime(ws_event) => {
            handle_ws_event(ws_event, state, widgets, fauna_client);
        }

        UiMessage::RecoveryCustodyWarning(message) => {
            set_warning_message(widgets, message);
        }

        UiMessage::RecoveryCustodyCleared => {
            retire_custody_warning(widgets);
        }

        UiMessage::Noop => {}
    }
}

// ---------------------------------------------------------------------------
// Notification polling
// ---------------------------------------------------------------------------

/// The admin auto-default (`long-term-store.md` § Multi-account evolution:
/// *"Default off; a client turns it on for its admin identity"*): called at every
/// `am-i-admin = true` observation — linux's is the nav gate that reveals the Admin
/// sidebar row — to flip the ACTIVE account's `require_confirm_to_activate` on,
/// unless the user has ever touched that account's toggle (an explicit OFF sticks;
/// the registry enforces that via `require_confirm_user_set`, this is just the
/// client-side observation hook, since the registry never learns admin-ness).
///
/// Best-effort: a failed auto-default must never break the admin gate.
/// The apple twin is `FaunaAccounts.autoEnableRequireConfirmForActiveAdmin()`.
fn auto_enable_require_confirm_for_active_admin() {
    let registry = crate::account_registry();
    let Some(actor_id) = registry.active() else {
        return;
    };
    match registry.auto_enable_require_confirm(&actor_id) {
        Ok(true) => tracing::info!(
            "[admin-auto-default] require_confirm_to_activate auto-enabled for {actor_id}"
        ),
        Ok(false) => {}
        Err(e) => tracing::warn!(
            "[admin-auto-default] auto_enable_require_confirm({actor_id}) failed: {e:#}"
        ),
    }
}

/// Arm-slot for this actor's notification poll (`crate::actor_scope`).
static NOTIF_POLL_ARMED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Start a periodic 60-second timer that fetches unified notifications.
///
/// The first fetch fires immediately. Subsequent fetches run every 60 seconds.
/// Idempotent **within one actor** — calling it more than once per sign-in is a
/// no-op, while an actor change re-arms it against the incoming actor's client
/// (`crate::actor_scope`).
fn start_notification_poll(fauna_client: &Rc<FaunaClient>) {
    let Some(generation) = crate::actor_scope::claim_poll_slot(&NOTIF_POLL_ARMED) else {
        return; // this actor is already polling
    };

    tracing::info!("Starting notification poll (60 s interval)");

    // Fire the first fetch immediately.
    fauna_client.fetch_notifications();

    // Set up the periodic timer.
    let client = Rc::clone(fauna_client);
    glib::timeout_add_local(std::time::Duration::from_secs(60), move || {
        if !crate::actor_scope::poll_still_current(generation) {
            return glib::ControlFlow::Break;
        }
        client.fetch_notifications();
        glib::ControlFlow::Continue
    });
}

/// Arm-slot for this actor's Guardian Notify flush timer (`crate::actor_scope`).
static NOTIFY_FLUSH_ARMED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Start the Guardian Notify flush tick (`family-safety.md` § Guardian Notify): a
/// short periodic check that reports the ward's batched per-category enforcement
/// counts. The actual `fauna.family.notify_report` fires at most hourly (the
/// accumulator's own gate); this 5-second cadence only bounds the *latency* of the
/// first report after the ward flags something, so the check is cheap and the send
/// is rare. Started post-auth only once a supervised ward's `content_notify` knob is
/// on; idempotent within one actor.
///
/// The generation check is load-bearing beyond tidiness here: a Notify report
/// carries no identity of its own, so a tick left over from the outgoing ward
/// would drain *their* counts through whichever client is signed in now
/// (`crate::actor_scope`; the accumulator itself is dropped by
/// `content_policy::clear_for_identity_change`).
///
/// Under e2e (`crate::e2e_mode_enabled()`) the real tick is never armed at
/// all — the same "hasAgent" idiom web's `familyNotify.ts::ensureTimer()`
/// uses. A live 5s tick racing a multi-step test (WS-RPC round trips, page
/// loads) could flush for real, under the wrong moment, before the test
/// reaches its own switch step — exactly the wall-clock race testing.md
/// convention 14 forbids. Tests drive checks explicitly via the
/// `family_notify_check_now` e2e command instead.
fn start_notify_flush_poll(fauna_client: &Rc<FaunaClient>) {
    if crate::e2e_mode_enabled() {
        return;
    }
    let Some(generation) = crate::actor_scope::claim_poll_slot(&NOTIFY_FLUSH_ARMED) else {
        return; // this actor is already flushing
    };
    let client = Rc::clone(fauna_client);
    glib::timeout_add_local(std::time::Duration::from_secs(5), move || {
        if !crate::actor_scope::poll_still_current(generation) {
            return glib::ControlFlow::Break;
        }
        client.flush_notify_report();
        glib::ControlFlow::Continue
    });
}

/// Arm-slot for this actor's region relay refresh (`crate::actor_scope`).
static REGION_REFRESH_ARMED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The region relay's cadence tick (`region-blocking.md` § How an app obtains
/// its region's policy): every minute, ask again when the shared
/// `REFRESH_INTERVAL_SECS` is due (`crate::region::chain_to_refresh` decides;
/// this timer only bounds the resolution). Idempotent per actor, like the
/// Notify flush poll above.
fn start_region_refresh_poll(fauna_client: &Rc<FaunaClient>) {
    let Some(generation) = crate::actor_scope::claim_poll_slot(&REGION_REFRESH_ARMED) else {
        return;
    };
    let client = Rc::clone(fauna_client);
    glib::timeout_add_local(std::time::Duration::from_secs(60), move || {
        if !crate::actor_scope::poll_still_current(generation) {
            return glib::ControlFlow::Break;
        }
        client.fetch_region(false);
        glib::ControlFlow::Continue
    });
}

/// Arm-slot for this actor's screen-time heartbeat (`crate::actor_scope`).
static USAGE_HEARTBEAT_ARMED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Start the screen-time usage heartbeat (`family-safety.md` § Screen time —
/// *"Daily-budget enforcement needs cross-device accounting"*). Armed post-auth
/// only once a supervised ward's guardian has set a daily budget; idempotent.
///
/// The tick runs every minute, which is what
/// [`fauna_core::screen_time::MAX_ACCRUAL_STEP_SECS`] requires of a caller — the
/// engine credits at most one step per call, so a slower tick would under-count
/// real use. *Whether* a report actually goes out is the shared engine's own
/// cadence decision ([`fauna_core::screen_time::USAGE_REPORT_INTERVAL_SECS`]),
/// so this timer only bounds the resolution, exactly as the Notify flush poll
/// above bounds that batch's latency.
///
/// Foreground is the window's own focus (`is_active`) — the honest reading of
/// "the child is looking at this". The lock is repainted after every reply, so
/// crossing the budget shows up without waiting for the separate lock tick.
fn start_usage_heartbeat_poll(fauna_client: &Rc<FaunaClient>) {
    // Idempotent within one actor; an actor change re-arms it, so the incoming
    // ward's own screen-time budget is accounted rather than the outgoing
    // ward's continuing to accrue (`crate::actor_scope`).
    let Some(generation) = crate::actor_scope::claim_poll_slot(&USAGE_HEARTBEAT_ARMED) else {
        return; // this actor's heartbeat is already running
    };
    // Fire once immediately: the engine's first report is eager, and it is a
    // zero-minute READ that fetches the day's cross-device total. Waiting a
    // full tick for it would leave a ward who is already over budget on another
    // device unlocked for that minute.
    fauna_client.flush_usage_report(crate::screen_lock::window_focused());
    let client = Rc::clone(fauna_client);
    glib::timeout_add_local(std::time::Duration::from_secs(60), move || {
        if !crate::actor_scope::poll_still_current(generation) {
            return glib::ControlFlow::Break;
        }
        client.flush_usage_report(crate::screen_lock::window_focused());
        glib::ControlFlow::Continue
    });
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Show an adw::Toast in the main window.
///
/// A toast is "displayed to the user" (observability.md § What must be logged,
/// category 1), so the funnel logs it as it shows — at `info`, since toasts here
/// carry status/success ("Saved", "Backup complete"). One log call covers every
/// `show_toast` caller.
/// Repaint the shared `feature-policy-editor`'s host after its state changed.
fn repaint_feature_limits(host: crate::feature_editor::Host) {
    match host {
        crate::feature_editor::Host::Admin => views::admin::paint_feature_limits(),
        crate::feature_editor::Host::SelfTier => views::status::repaint_features(),
        crate::feature_editor::Host::Guardian => views::family::paint_feature_limits(),
    }
}

fn show_toast(widgets: &WidgetHandles, message: &str) {
    tracing::info!("{message}");
    let toast = adw::Toast::new(message);
    toast.set_timeout(5);
    widgets.toast_overlay.add_toast(toast);
}

/// The banner funnel's log half: a displayed error lands in the ring at
/// `error`. [`set_error_message`] calls it, and so does the test agent's
/// `messages` patch, which paints the current page's label directly — so the
/// displayed-banner→ring witness checks this line, not one of its own.
pub fn log_displayed_error(message: &str) {
    tracing::error!("{message}");
}

/// Set the persistent error banner to the given message and make it visible.
/// Call `clear_error_message` to hide it again.
///
/// The banner is "displayed to the user" (observability.md § category 1); the
/// funnel logs it at `error` as it shows, so it also lands in Settings → Logs.
pub fn set_error_message(widgets: &WidgetHandles, message: &str) {
    log_displayed_error(message);
    // On Settings → Account the banner IS that page's error surface, and a
    // pending stolen-ceremony persist-failure message — the only copy of the
    // successor's key — wins over every other writer there until the user
    // leaves (`settings.md` § Recovery kit → *The persist-failure message
    // survives the page*): an Account control whose result lands here (Export
    // my data) must not paint over it. Logged above, so nothing is lost.
    if crate::settings::account_error_slot_is_held() {
        return;
    }
    if is_transport_loss(message) {
        return;
    }
    crate::settings::render_error_label(&widgets.error_label, Some(message));
}

/// A "the connection to the nest was lost" result (`NestClientError::
/// RpcDisconnected`'s text, after any `<kind>: ` prefix) never takes the
/// app-wide banner — the display-boundary rule `ui/README.md` § *A
/// cancellation is not an error* states for a cancellation, applied to the
/// transport. The banner is sticky and app-wide, so a background read that
/// failed while the nest was down (the settings shell's mount-time reads among
/// them) would stand over every page the user opened afterwards, masking the
/// page's own `error-message` — the per-affordance reason, `common.needs_nest`,
/// that `account-offline-mutation.md` § The offline-mutation contract carries instead of
/// "a global 'you are offline' banner". The caller's toast still shows it and
/// the funnel above has logged it.
fn is_transport_loss(message: &str) -> bool {
    message.ends_with(crate::i18n::strings::error::protocol::DISCONNECTED)
}

/// Set the app-wide `warning-message` banner to `message` and make it visible.
/// A warning is "displayed to the user" too (observability.md § category 1),
/// so it is logged at `warn` as it shows.
pub fn set_warning_message(widgets: &WidgetHandles, message: &str) {
    tracing::warn!("{message}");
    widgets.warning_label.set_text(message);
    widgets.warning_label.set_visible(true);
}

/// A later custody-leg run confirmed custody: hide the `warning-message`
/// banner when it still shows a custody warning, and leave any other warning
/// standing.
fn retire_custody_warning(widgets: &WidgetHandles) {
    let shown = widgets.warning_label.text();
    if custody_warning_retires(widgets.warning_label.is_visible(), shown.as_str()) {
        widgets.warning_label.set_text("");
        widgets.warning_label.set_visible(false);
    }
}

/// Whether the banner showing `shown` (visible or not) is the custody
/// warning a cleared mark takes down, in linux's own words.
fn custody_warning_retires(visible: bool, shown: &str) -> bool {
    visible
        && fauna_client_config::is_custody_leg_warning(shown, |text| {
            text.resolve(crate::i18n::strings::lookup)
        })
}

/// Hide the persistent error banner and clear its text.
#[allow(dead_code)]
pub fn clear_error_message(widgets: &WidgetHandles) {
    crate::settings::render_error_label(&widgets.error_label, None);
}

/// A folder-row `read` answered for `set`: clear the banner when it still shows
/// the text that read put up, and leave anything else on it standing
/// ([`fauna_devices_machine::RowReadErrors`]).
fn retire_row_read_error(
    widgets: &WidgetHandles,
    state: &Rc<RefCell<AppState>>,
    read: &'static str,
    set: &str,
) {
    let shown = widgets.error_label.text();
    let retire = state
        .borrow_mut()
        .folder_row_read_errors
        .retire(read, set, shown.as_str());
    if retire {
        clear_error_message(widgets);
    }
}

/// Update the global top-of-sidebar connection-status indicator
/// (`connection-status`) from a WS event. Text is the user-facing signal;
/// the icon mirrors it. `Push` events don't change connection state. The
/// state → label decision is the shared `fauna_core::format::connection_state_label`
/// (transport.md § Connection-status indicator) — only the icon choice is
/// linux's own (presentation, not part of the shared decision).
fn update_connection_indicator(widgets: &Rc<WidgetHandles>, ws_event: &WsEvent) {
    let (state_word, icon) = match ws_event {
        WsEvent::Connected => ("connected", "network-idle-symbolic"),
        WsEvent::Connecting => ("connecting", "network-transmit-receive-symbolic"),
        WsEvent::Disconnected => ("disconnected", "network-offline-symbolic"),
        // A settled failure keeps the offline icon but says so in words — the
        // whole point is that the user can tell it from a passing blip.
        WsEvent::Unreachable => ("unreachable", "network-error-symbolic"),
        // Reconnected rides alongside Connected (which already set the indicator);
        // it only triggers the re-hydrate, not an indicator change.
        WsEvent::Reconnected => return,
        WsEvent::Push(_) => return,
    };
    // Every report is counted, repeats included — the offline gate below
    // early-returns on a repeated word, which is exactly the report the
    // stickiness proof needs (`fauna_e2e_agent::CONNECTION_REPORTS_KEY`).
    #[cfg(any(debug_assertions, feature = "e2e-agent"))]
    crate::automation::observables::observe_connection_report(state_word);
    widgets
        .connection_status_label
        .set_text(&crate::i18n::connection_state_label(state_word));
    widgets.connection_status_icon.set_icon_name(Some(icon));
    // The offline affordance gate reads the SAME word, from here, for the same
    // reason the label does — so what the indicator says and what the gate
    // greys can never disagree (`account-data-plane.md` § The offline-mutation
    // contract → *How a surface asks*; tui states the identical guarantee in
    // `App::connection_state_word`).
    crate::offline_gate::set_connection_state(state_word);
    // …and the offline composer reads it too, so a control the gate keeps
    // live is exactly a control whose gesture queues with no nest.
    crate::offline_outbox::set_connection_state(state_word);
}

/// Update the global `sync-agent-status` sidebar indicator (health of the
/// LOCAL fauna-sync-agent process — distinct from `connection-status`, the
/// nest WS-RPC link) from a `GetServiceStatus` poll attempt plus the
/// provisioner's own content-key retry (`keys_pending`).
/// `sync-agent.md` § Local agent health.
fn update_sync_agent_status_indicator(
    widgets: &Rc<WidgetHandles>,
    result: Result<fauna_ipc::sync::ServiceStatusInfo, fauna_client_sync::agent::AgentControlError>,
) {
    use crate::i18n::strings::status::sync_agent as strings;
    use fauna_client_sync::agent::AgentHealthState;

    crate::push::note_agent_status(&result);
    // The Status page's sync leg is this same reading (`status-sync-pending` /
    // `status-sync-last`); an agent that did not answer leaves the leg absent.
    views::status::update_sync_leg(
        &widgets.status_handles(),
        result
            .as_ref()
            .ok()
            .map(|s| fauna_client_status::SyncLeg::from(&s.sync)),
    );
    let state = fauna_client_sync::agent::agent_health_state(&result, env!("CARGO_PKG_VERSION"));
    let (text, icon) = match state {
        AgentHealthState::Running => (strings::RUNNING, "emblem-synchronizing-symbolic"),
        AgentHealthState::RestartPending => {
            (strings::RESTART_PENDING, "software-update-urgent-symbolic")
        }
        AgentHealthState::KeysPending => (strings::KEYS_PENDING, "dialog-password-symbolic"),
        AgentHealthState::NotEnrolled => (strings::NOT_ENROLLED, "system-users-symbolic"),
        AgentHealthState::NotRunning => (strings::NOT_RUNNING, "dialog-warning-symbolic"),
    };
    widgets.sync_agent_status_label.set_text(text);
    widgets.sync_agent_status_icon.set_icon_name(Some(icon));

    match &result {
        Ok(s) => {
            widgets.sync_agent_status_version_label.set_text(&s.version);
            widgets
                .sync_agent_status_uptime_label
                .set_text(&crate::i18n::duration_secs(s.uptime_secs));
        }
        Err(_) => {
            widgets.sync_agent_status_version_label.set_text("");
            widgets.sync_agent_status_uptime_label.set_text("");
        }
    }
}

/// Arm-slot for this actor's sync-agent-status poll (`crate::actor_scope`).
static SYNC_AGENT_STATUS_POLL_ARMED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Start a periodic poll of the local sync-agent's `GetServiceStatus`
/// (`sync-agent.md` § Local agent health). The agent has no health-push
/// channel (unlike per-file sync completion, which does — `spawn_event_listener`),
/// so polling is how `sync-agent-status` stays current. The first poll fires
/// immediately; idempotent within one actor — a second call is a no-op.
///
/// The tick captures **this window's** `WidgetHandles`, and an actor change
/// destroys the window it painted, so without the generation check the outgoing
/// actor's tick would keep writing status into a torn-down widget tree while the
/// incoming actor's window never got a poll of its own (`crate::actor_scope`).
fn start_sync_agent_status_poll(widgets: &Rc<WidgetHandles>) {
    let Some(generation) = crate::actor_scope::claim_poll_slot(&SYNC_AGENT_STATUS_POLL_ARMED)
    else {
        return; // this actor's window is already polling
    };

    let poll = {
        let widgets = Rc::clone(widgets);
        move || {
            let Some((provisioner, rt)) = crate::sync_agent::provisioner_and_runtime() else {
                return;
            };
            let widgets = Rc::clone(&widgets);
            crate::async_helper::spawn_with_snapshot(
                &rt,
                move || async move { provisioner.get_service_status().await },
                move |result| {
                    // The same reply says whether this host can serve an
                    // on-demand binding — what every bound row's
                    // `folder-location-mode-toggle` reads.
                    if let Ok(status) = &result {
                        crate::sync_agent::fold_service_status(status);
                    }
                    update_sync_agent_status_indicator(&widgets, result)
                },
            );
            // The mass-delete floor's per-set hold rides the same tick: it is
            // derived inside the agent on its own rescan cadence, so it needs a
            // watch rather than a reconcile hook (`sync_agent::refresh_engine_holds`).
            crate::sync_agent::refresh_engine_holds();
        }
    };

    poll();
    glib::timeout_add_local(std::time::Duration::from_secs(10), move || {
        if !crate::actor_scope::poll_still_current(generation) {
            return glib::ControlFlow::Break;
        }
        poll();
        glib::ControlFlow::Continue
    });
}

/// Re-read whatever a push (or a reconnect) has made stale.
///
/// The *decision* — which surfaces those are — is not made here: it comes from
/// `fauna_protocol`'s [`StaleSurfaces`], the one exhaustive match all seven apps
/// share. This function only says how linux serves each surface. Before the seam
/// existed both halves lived inline in [`handle_ws_event`], with tui's twin
/// carrying a doc comment asking a human to keep the two in step — and linux's
/// two recovery paths had silently drifted out of it, sweeping neither Media nor
/// the ATProto consent list.
///
/// Side effects stay at the call site. A desktop toast, the sync engine's
/// `pull_set_now` nudge and the payload-parameterized per-folder device fetch are
/// per-app or per-payload; what is *stale* follows from the wire kind alone.
fn apply_stale(stale: &StaleSurfaces, widgets: &Rc<WidgetHandles>, fauna_client: &Rc<FaunaClient>) {
    if stale.feed {
        // The feed has NO poll backstop — without this a post that arrived
        // during a socket gap stays invisible until a manual refresh — so
        // re-list feeds + bridge feeds and reload the current selection through
        // the `FeedManager`.
        if let Some(m) = crate::feed::host::manager() {
            let rt = fauna_client.runtime_handle();
            rt.spawn(async move {
                m.refresh_feeds().await;
                m.refresh_bridge_feeds().await;
                m.refresh_available_bridges().await;
                // Preserving Trending, which is not a `selected_feed` id
                // (`trending.md` § The Trending feed) — re-selecting
                // `selected_feed` here would drop a Trending viewer into Local
                // on every reconnect.
                m.refresh_current_feed().await;
            });
        }
    }
    if stale.notifications {
        fauna_client.fetch_notifications();
    }
    if stale.knocks {
        fauna_client.fetch_knocks();
    }
    if stale.contacts {
        fauna_client.fetch_contacts();
        fauna_client.fetch_member_reviews();
    }
    if stale.account {
        // Quota, tier, handle.
        fauna_client.fetch_account();
    }
    if stale.atproto {
        // Nudge the AT Protocol settings page's own machine to re-list its pending
        // consent cards — a no-op if that page was never built this session
        // (`notify_atproto_rehydrate` is a no-op with no handler registered).
        crate::settings::notify_atproto_rehydrate();
    }
    // The Devices & Folders lists, and through them every folder row's reads:
    // the machine's notify rebuilds the folder list, and the rebuild re-fires
    // each open row's device / member / destination reads and each shared
    // row's actor read (`folders::update_folder_list`'s restored expansion).
    // A good answer then retires the "connection to the nest was lost" text
    // those reads put up while the nest was down (`fauna_devices_machine::RowReadErrors`).
    if stale.devices {
        let machine = std::sync::Arc::clone(&widgets.devices_machine);
        fauna_client
            .runtime_handle()
            .spawn(async move { machine.refresh().await });
    }
    if stale.events {
        // Re-list calendars — the Events page's fetch path, which cascades into
        // per-calendar event fetches; the visible-page poll remains the
        // lossy-push backstop.
        fauna_client.fetch_calendars();
    }
    // Page-gated, unlike every surface above — see [`StaleSurfaces::media`]. The
    // gate is GTK's own map state, i.e. literally the fact `connect_map` fires
    // on, so the push path and the become-visible path cannot drift apart.
    if stale.media && views::media::media_page_is_visible(&widgets.media_page) {
        let machine = std::sync::Arc::clone(&widgets.media_machine);
        let backup_key = fauna_core::crypto::BackupKey::derive(&fauna_client.secret_bytes())
            .to_bytes()
            .to_vec();
        fauna_client
            .runtime_handle()
            .spawn(async move { machine.refresh(Some(backup_key)).await });
    }
    // Page-gated like media — see [`StaleSurfaces::address_book`]: a contacts
    // app's first sync is one push per card, so only a showing Address Book
    // re-reads. The re-list keeps the open book open and re-reads its cards
    // (`address_book::update_book_list`); a late reply for a book the user has
    // since left is dropped (`update_card_list`).
    if stale.address_book && widgets.address_book.is_showing() {
        fauna_client.fetch_addressbooks();
    }
    // Page-gated like address_book — see [`StaleSurfaces::mail_spam`]; the
    // handler checks the Spam page is mapped (`settings::mail_spam`).
    if stale.mail_spam {
        crate::settings::notify_mail_spam_rehydrate();
    }
    // Page-gated like mail_spam — see [`StaleSurfaces::mail_export`]; the
    // handler checks the Export page is mapped (`settings::mail_export`).
    if stale.mail_export {
        crate::settings::notify_mail_export_rehydrate();
    }
    // The import twin — see [`StaleSurfaces::mail_import`]; the handler checks
    // the Import page is mapped (`settings::mail_import`).
    if stale.mail_import {
        crate::settings::notify_mail_import_rehydrate();
    }
    if stale.family {
        // The ward's supervision read — the same `fauna.family.status` the
        // post-auth arm fires, so a guardian's edit binds at WS reconnect and
        // not only at the ward's next login (family-client-enforcement.md
        // § Content policy, clause 1: "refresh fires at cold launch and on WS
        // reconnect"). Safe to re-fire because `client.rs::family_status_loaded`
        // sends NO message on a failed read — the sweep can only move
        // enforcement state on a successful reply. Until 2026-09-13 this arm did
        // not exist and linux re-read only at login.
        fauna_client.check_family_status();
    }
    if stale.admin_gate {
        // The nest-admin gate — the same `fauna.account.am_i_admin` read the
        // post-auth arm fires. A login read that found no nest (a first mint
        // before the nest's name resolved) failed closed, and without this
        // re-read the admin had no Admin row for the session. Safe to re-fire:
        // `check_admin_status` sends nothing on a failed read or on a reply
        // that only confirms the admin it already knew.
        fauna_client.check_admin_status();
    }
    if stale.nest_info {
        // The nest's rules changed, or a reconnect may have missed the push
        // (`nest-rules.md` § A change is announced): re-read the
        // self-description past the per-connection memo.
        fauna_client.fetch_nest_rules(true);
    }
    if stale.own_thresholds {
        // The viewer's own spam thresholds — re-read on reconnect so a login read that
        // lost the socket cannot leave the own-threshold collapse off for the session
        // (family-client-enforcement.md § Content policy). A failed read sends
        // `ActionResult::Failed` and never clears the loaded thresholds.
        fauna_client.fetch_spam_preferences();
    }
}

/// Handle a WebSocket event — update connection state, show notifications,
/// and trigger re-fetches as appropriate.
fn handle_ws_event(
    ws_event: &WsEvent,
    state: &Rc<RefCell<AppState>>,
    widgets: &Rc<WidgetHandles>,
    fauna_client: &Rc<FaunaClient>,
) {
    // Always reflect the live state in the global sidebar indicator.
    update_connection_indicator(widgets, ws_event);

    match ws_event {
        WsEvent::Connected => {
            {
                let mut s = state.borrow_mut();
                s.connected = true;
            }
            *crate::tray::tray_state().connected.lock().unwrap() = true;
            widgets
                .status_connection_row
                .set_subtitle(common::CONNECTED_REALTIME);
        }
        WsEvent::Connecting => {
            {
                let mut s = state.borrow_mut();
                s.connected = false;
            }
            *crate::tray::tray_state().connected.lock().unwrap() = false;
            widgets
                .status_connection_row
                .set_subtitle(common::CONNECTING);
        }
        WsEvent::Disconnected => {
            {
                let mut s = state.borrow_mut();
                s.connected = false;
            }
            *crate::tray::tray_state().connected.lock().unwrap() = false;
            widgets
                .status_connection_row
                .set_subtitle(common::DISCONNECTED);
        }
        WsEvent::Unreachable => {
            {
                let mut s = state.borrow_mut();
                s.connected = false;
            }
            *crate::tray::tray_state().connected.lock().unwrap() = false;
            widgets
                .status_connection_row
                .set_subtitle(common::CANNOT_CONNECT);
        }
        WsEvent::Reconnected => {
            // Re-pull the visible snapshot surfaces after a reconnect: the
            // transport.md § Push events contract that observers re-pull through
            // their snapshot-refresh path (push `seq` reset to 0; the gap may
            // have dropped any push — so *everything* a push feeds is stale,
            // plus the feed, which nothing else recovers).
            //
            // Which surfaces those are is the shared seam's answer, not this
            // arm's. Hand-listing them here is exactly how this arm came to be
            // missing `fetch_calendars` once (patched 2026-08-22 after tui's
            // twin was written), and Media and Bluesky until this seam landed.
            apply_stale(&StaleSurfaces::on_reconnect(), widgets, fauna_client);
            // The admin page on screen reads again while its read has not
            // answered (`admin.md` § Errors & edge cases, *Controls wait for
            // their read*) — an answered page keeps what was typed over it.
            crate::admin_reread::on_reconnect();
        }
        WsEvent::Push(push_event) => {
            use fauna_client::PushEvent;
            // What this kind made stale, straight from the shared seam — the
            // same answer tui and every other app gets. The match below is now
            // only for what is genuinely linux's or genuinely this payload's:
            // desktop toasts, the sync engine nudge, the per-folder roster.
            apply_stale(&push_event.invalidates(), widgets, fauna_client);
            match &**push_event {
                // The two toasts ask the shared muted-word question first
                // (`behavior/notifications.md` § Muted words rule 6): a toast
                // paints the same relayed text as the row and cannot be
                // revealed, so a push whose row would collapse raises none.
                PushEvent::Knock(p) => {
                    crate::notifications::raise_knock_toast(
                        &crate::conversations::muted_keywords_cache(),
                        p,
                    );
                }
                PushEvent::AccountUpdated(_) => {
                    // Nothing beyond the account re-read above.
                }
                PushEvent::Notification(p) => {
                    let muted = crate::conversations::muted_keywords_cache();
                    if !fauna_client_notifications::notification_push_muted(&muted, p) {
                        crate::notifications::notify_unified(
                            &p.notif_type,
                            &crate::i18n::notification_push_text(p),
                        );
                    }
                }
                PushEvent::PeerWake(_) => {
                    // P2P wake — no UI re-fetch. The hook lands when the p2p
                    // service grows a WS push consumer.
                }
                PushEvent::CalendarChanged(_) => {
                    // Nothing beyond the calendar re-list above.
                }
                PushEvent::AddressBookChanged(_) => {
                    // The carddav twin of CalendarChanged: a durable card or
                    // book write landed in one of this actor's address books.
                    // Nothing beyond `apply_stale`'s page-gated Address Book
                    // re-read off `StaleSurfaces::address_book` (transport.md
                    // § Push events). The index-side consumer (the contacts
                    // reconcile walk) is owned by the shared receive loop, not
                    // this dispatch.
                }
                PushEvent::ChannelMessage(_) => {
                    // MLS channel data — the conversations snapshot observer
                    // drives in-pane refresh. No standalone fetch from here.
                }
                PushEvent::Welcome(_) => {
                    // MLS Welcome handling lives in the conversations inbound task
                    // (`conversations/conv_backend.rs`), which holds its own
                    // `subscribe_kind("fauna.conversations.welcome.received")` and
                    // calls `ingest_welcome` (join the shared engine + materialize
                    // and bind the conversations thread). Joining here too would
                    // double-spend the init key on the one shared engine, so this
                    // central dispatch is a no-op (mirrors ChannelMessage /
                    // MailReceived, whose subscriptions also live in that task).
                }
                PushEvent::InboxItem(_) => {
                    // Best-effort prompt that the durable fauna-native inbox
                    // delivery queue has a new item. linux no longer drains
                    // that queue (the legacy `fetch_inbox` HTTP path was
                    // removed); the durable-inbox *delivery* feature — applying
                    // queued contact-requests / Welcomes / security-notices —
                    // is dormant fleet-wide and its cross-app wiring is owned
                    // by the WS-RPC-everywhere lead (`api-layers.md` § inbox).
                    // No-op until that lands.
                }
                PushEvent::ResyncRequired(p) => {
                    // The sweep itself is the seam's answer above: every
                    // surface a *dropped* push could have staled, which is
                    // every one but the feed. Only the log is linux's.
                    tracing::warn!(
                        "ws-rpc: nest dropped {} push event(s); resyncing",
                        p.dropped_count
                    );
                }
                PushEvent::SegmentsChanged(_) => {
                    // Segment-store-level event (Plan 5 mail-segment backup).
                    // Consumed by the backup-driver slice when it lands; the
                    // UI client surfaces a "backup health" indicator from
                    // the same data. No-op here until that slice arrives.
                }
                PushEvent::MailReceived(_) => {
                    // Per-record mail arrival — the shared receive loop holds
                    // its own `subscribe_kind("fauna.mail.received")` and
                    // fetches on it (`ConversationsSession::start_receive_loop`).
                    // No standalone fetch from this central dispatch (mirrors
                    // ChannelMessage).
                }
                PushEvent::PushNotification(_) => {
                    // A `ws-device` push row's banner (`apps/common.md` § Push
                    // Notifications → *Transports*). The sync agent posts it
                    // while no app is attached; an open app owns the machine's
                    // banners under its own focus rule and ignores it.
                }
                PushEvent::SyncChunkWanted(_) => {
                    // Relay serving's ask (`file-sync.md` § Relay serving) is
                    // for the connection that announced the folder — the
                    // serving engine's, never this UI's, which announces
                    // nothing and so is never asked.
                }
                PushEvent::NestInfoChanged(_) => {
                    // The nest's rules changed (`nest-rules.md` § A change is
                    // announced): the re-read is the seam's
                    // `StaleSurfaces::nest_info` above, and nothing else is
                    // linux's.
                }
                PushEvent::DevicesChanged(_) => {
                    // A sibling renamed, removed or braked a device
                    // (`devices.md` § Listing Devices): the re-read is the
                    // seam's `StaleSurfaces::devices` above.
                }
                PushEvent::BridgeLinkChanged(_) => {
                    // A link or an unlink committed on one of the actor's
                    // bridges (`bridges.md` § Linking a Bluesky account
                    // (OAuth) step 3). Staleness is the seam's
                    // `StaleSurfaces::bridges`; nothing else is linux's.
                }
                PushEvent::MailFlagsChanged(_) => {
                    // Mail read-state wake (`mail-app-surface.md` § Read state).
                    // The consumer is the shared conversations mail rail, which
                    // will hold its own subscription and answer with
                    // `fauna.email.inbox.flag_changes` — the app half is not
                    // built yet. No-op here, like MailReceived.
                }
                PushEvent::SyncChanged(p) => {
                    // A sync record landed in a shared/synced set we participate
                    // in (file-sync.md § Remote-change nudge). Nudge the sync
                    // agent's resident engine for that set to pull now, off its
                    // rescan cadence — so a collaborator's / second device's save
                    // materializes in seconds instead of a whole rescan interval.
                    // Best-effort: an absent engine or a pending pull is a no-op
                    // agent-side, and the tick is the backstop.
                    crate::sync_agent::pull_set_now(
                        p.folder.clone(),
                        p.folder_hash.as_ref().map(|h| h.to_vec()),
                    );
                    // No account-plane arm here: the store runtime reads the
                    // session's push stream itself (`with_session_wakes` in
                    // `account_runtime.rs`; `account-data-plane.md` § The
                    // client-side lifecycle, the pump bullet's wake source
                    // (1)), so a scope-tagged nudge wakes its pump with no app glue.
                    // Per-set device-activity LIVE UPDATE (file-sync.md §
                    // Implementation status today) — the whole point of the
                    // feature: the expanded row's `folder-device-activity-item`/
                    // -count picks up a collaborator's change with no manual
                    // reload, mirroring web's `if (expandedFs) void
                    // loadDeviceActivity(...)`. Gated on the row currently being
                    // EXPANDED: the roster only paints inside the expander body
                    // (unlike the "Shared" badge above, nothing about it is
                    // visible while collapsed), so fetching for a collapsed row
                    // would just write into a hidden widget nobody's looking at
                    // — see `expanded_folder_row_where` for the fuller version of
                    // this judgment call.
                    // Matched by the push's hash address (`names_set`): a
                    // sealed set's nudge names no plaintext, so the row's own
                    // rendered title is what the fetch addresses.
                    if let Some(name) = views::devices_folders::folders::expanded_folder_row_where(
                        &widgets.folder_list_box,
                        |title| p.names_set(title),
                    ) {
                        fauna_client.fetch_folder_devices(&name);
                    }
                    // (The Media page's live re-read is the seam's answer
                    // above — `ui/media.md` § Implementation status today.)
                }
                PushEvent::BridgeMailboxState(_) => {
                    // IMAP/CalDAV mailbox-state push (mail-bridge I5 Phase F).
                    // Consumed by the mailbox-state slice when it lands on
                    // linux; no-op until then.
                }
                PushEvent::BridgeAccountRevoked(_) => {
                    // Bridge-held session teardown — pushed only to approved
                    // MDA bridge connections, never a user client's. No-op.
                }
                PushEvent::BridgeConfigChanged(_) => {
                    // Bridge config hot-reload nudge — pushed only to approved
                    // mail-bridge service-user connections, never a user
                    // client's. Harmless if ever seen here; no-op.
                }
                PushEvent::BridgeAtprotoSessionsChanged(_) => {
                    // `fauna.bridges.atproto.sessions_changed` — an account's
                    // external-app session/credential/kill-switch state changed.
                    // Routed only to approved atproto.pds bridge connections
                    // (they drop cached sessions and re-fetch), never a user
                    // client's. Harmless if ever seen here; no-op (mirrors
                    // BridgeConfigChanged / BridgeRescoreReady above).
                }
                PushEvent::BridgeAtprotoProjectionReady(_) => {
                    // `fauna.bridges.atproto.projection_ready` — nudge to the
                    // approved atproto.pds bridge to pull fetch_public_posts /
                    // fetch_profile from its stored cursor (the outbound_ready
                    // nudge+poll pattern; atproto-pds-bridge.md § Where logic
                    // lives). Routed only to that bridge connection, never a
                    // user client's. Harmless if ever seen here; no-op (mirrors
                    // BridgeOutboundReady / BridgeRescoreReady above).
                }
                PushEvent::BridgeAtprotoIssuerKeyRotated(_) => {
                    // `fauna.bridges.atproto.issuer_key_rotated` — nudge to the
                    // approved atproto.pds bridge that the admin rotated the
                    // NEST's OAuth issuer key set (it re-fetches
                    // fetch_issuer_jwks and replaces the set it verifies
                    // nest-minted access tokens against). Routed only to that
                    // bridge connection, never a user client's. Harmless if
                    // ever seen here; no-op.
                }
                PushEvent::BridgeAtprotoPermissionSetRequested(_) => {
                    // `fauna.bridges.atproto.permission_set_requested` — the
                    // nest's /oauth/par asking the approved atproto.pds bridge
                    // to resolve an `include:` set (it answers with
                    // deliver_permission_set). Routed only to that bridge
                    // connection, never a user client's. Harmless if ever
                    // seen here; no-op.
                }
                PushEvent::BridgeAtprotoServiceAuthRequested(_) => {
                    // `fauna.bridges.atproto.service_auth_requested` — the
                    // oracle's door asking the approved atproto.pds bridge to
                    // mint a service JWT (it answers with
                    // deliver_service_auth). Routed only to that bridge
                    // connection, never a user client's. Harmless if ever
                    // seen here; no-op.
                }
                PushEvent::AtprotoConsentRequested(_) => {
                    // `fauna.atproto.consent_requested` — an external ATProto
                    // app is asking to act as this account (F4 rung 2). This
                    // one IS addressed to the user's own clients: it carries
                    // the approval card's contents, including the binding code
                    // the user matches against their browser.
                    //
                    // linux built the card 2026-08-02 (batched trickle-down
                    // off tui's F4 slice 6c lead). The re-list is the seam's
                    // answer above.
                }
                PushEvent::BridgeOutboundReady(_) => {
                    // Outbound-queue drain nudge — pushed only to the approved
                    // MTA bridge's connection, never a user client's. Harmless
                    // if ever seen here; no-op.
                }
                PushEvent::BridgeRescoreReady(_) => {
                    // Re-score-drain nudge — pushed only to an approved
                    // MDA / content-processor bridge's connection, never a user
                    // client's. Harmless if ever seen here; no-op.
                }
                PushEvent::BridgeSpamBaselinePublish(_) => {
                    // Spam-baseline publish nudge — pushed only to an approved
                    // MDA / content-processor bridge's connection (it pulls the
                    // grant-gated worklist), never a user client's. Harmless if
                    // ever seen here; no-op (mirrors BridgeRescoreReady).
                }
                PushEvent::BridgeSpamModelUpdated(_) | PushEvent::BridgeSpamModelReset(_) => {
                    // `fauna.bridges.push.spam_model_{updated,reset}` — this
                    // actor's per-user spam model changed (a training event /
                    // undo) or was reset on another client. Consumed above via
                    // `invalidates()` → `StaleSurfaces::mail_spam` → `apply_stale`,
                    // which re-reads the open Spam page; nothing more here.
                    // mail-spam.md §§ Reset, Undo.
                }
                PushEvent::LeaseChanged(_) => {
                    // `fauna.delegation.lease_changed` — a task-delegation lease
                    // changed hands; a "re-observe this kind's lease promptly"
                    // nudge (participants.md § Coordination primitive). No-op
                    // until the delegation lease loop is wired into linux
                    // (slice 3+ — the wire + client crate landed ahead of the
                    // consume leg); the observe poll is the backstop meanwhile.
                }
                PushEvent::BridgeConversationChanged(_) => {
                    // `fauna.bridges.push.conversation_changed` — a bridged
                    // room changed. No-op until linux registers the shared
                    // `BridgedBackend`, whose poll owns the nudge (the
                    // render slices; rust-first ordering).
                }
                PushEvent::BridgeExportProgress(_)
                | PushEvent::BridgeExportError(_)
                | PushEvent::BridgeExportComplete(_)
                | PushEvent::BridgeExportSessionChanged(_) => {
                    // `fauna.bridges.push.export_{progress,error,complete,
                    // session_changed}` — an
                    // export of this actor's moved, here or on another device.
                    // Consumed above via `invalidates()` →
                    // `StaleSurfaces::mail_export` → `apply_stale`, which
                    // re-reads the open Export page; the payload is a nudge,
                    // never read. mail-export.md § A failed export is a record
                    // the wizard shows until the user moves on.
                }
                PushEvent::BridgeImportProgress(_)
                | PushEvent::BridgeImportError(_)
                | PushEvent::BridgeImportComplete(_)
                | PushEvent::BridgeImportSessionChanged(_) => {
                    // `fauna.bridges.push.import_{progress,error,complete}` —
                    // an import of this actor's moved, here or on another
                    // device. Consumed above via `invalidates()` →
                    // `StaleSurfaces::mail_import` → `apply_stale`, which
                    // re-reads the open Import page; the payload is a nudge,
                    // never read. mailbox-migration.md § A failed import is a
                    // record the wizard shows until the user moves on.
                }
                PushEvent::Unknown(u) => {
                    // Forward-compat: nest emitted a kind this client doesn't
                    // know. Per spec § 2.3 rule 4 — log and ignore.
                    tracing::warn!("ws-rpc: unknown push kind: {}", u.kind);
                }
            }
        }
    }
}

/// Check whether any of the supplied events are starting within the next
/// 15 minutes and show a reminder notification for each one.
///
/// Called every time `EventsLoaded` is received so that reminders fire
/// when the app first loads events and again if events are re-fetched.
fn check_event_reminders(events: &[crate::rows::EventRow]) {
    let now = fauna_core::data::Timestamp::now_secs_or_zero() as u64;

    for event in events {
        if let Ok(start) = event.start_time.parse::<u64>() {
            let diff = start.saturating_sub(now);
            if diff > 0 && diff <= 900 {
                // Within the next 15 minutes.
                crate::notifications::notify_event_reminder(&event.summary, diff / 60);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Quick Switcher dialog (Ctrl+K)
// ---------------------------------------------------------------------------

/// A single item shown in the Quick Switcher results list.
#[derive(Debug, Clone)]
struct QuickSwitcherItem {
    /// Display name shown in the list.
    display: String,
    /// The `gtk::Stack` child name to navigate to.
    section: &'static str,
}

/// Build and return the Quick Switcher modal dialog.
fn build_quick_switcher(parent: &adw::ApplicationWindow) -> adw::Window {
    let dialog = adw::Window::builder()
        .title(navigation::QUICK_SWITCHER)
        .default_width(400)
        .default_height(500)
        .modal(true)
        .transient_for(parent)
        .build();
    crate::modal_escape::close_on_escape(&dialog);

    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

    // Header bar.
    let header = adw::HeaderBar::new();
    outer.append(&header);

    // Search entry.
    let search_entry = gtk::SearchEntry::new();
    search_entry.set_placeholder_text(Some(navigation::QUICK_SWITCHER_PLACEHOLDER));
    search_entry.set_margin_top(8);
    search_entry.set_margin_bottom(8);
    search_entry.set_margin_start(12);
    search_entry.set_margin_end(12);
    outer.append(&search_entry);

    // Results list.
    let list_box = gtk::ListBox::new();
    list_box.set_selection_mode(gtk::SelectionMode::Browse);
    list_box.add_css_class("boxed-list");

    let placeholder = adw::StatusPage::builder()
        .title(navigation::NO_MATCHES)
        .icon_name("edit-find-symbolic")
        .vexpand(true)
        .build();
    list_box.set_placeholder(Some(&placeholder));

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&list_box)
        .build();
    outer.append(&scrolled);

    dialog.set_content(Some(&outer));

    // Collect all items. Conversations come from the shared
    // `ConversationsManager` snapshot — the unified source. (The legacy
    // inbox-drain `state.conversations` was removed with the fauna-native
    // inbox HTTP rip-out; `ThreadSummary.label` is the per-thread display
    // name the conversations list already shows.)
    let all_items: Vec<QuickSwitcherItem> = {
        let mut items = Vec::new();

        for t in &crate::conversations::manager().snapshot().threads {
            items.push(QuickSwitcherItem {
                display: t.label.clone(),
                section: "conversations",
            });
        }

        items
    };

    // Populate helper — rebuilds the list based on the current query.
    let list_ref = list_box.clone();
    let items_ref = Rc::new(all_items);

    let populate = {
        let list_ref = list_ref.clone();
        let items_ref = Rc::clone(&items_ref);
        move |query: &str| {
            // Remove existing rows.
            crate::views::layout::clear_list_box_rows(&list_ref);

            let q = query.to_lowercase();
            for item in items_ref.iter() {
                if q.is_empty() || item.display.to_lowercase().contains(&q) {
                    let label = gtk::Label::new(Some(&item.display));
                    label.set_halign(gtk::Align::Start);
                    label.set_margin_top(8);
                    label.set_margin_bottom(8);
                    label.set_margin_start(12);
                    label.set_margin_end(12);
                    let row = gtk::ListBoxRow::new();
                    row.set_child(Some(&label));
                    // Store section in widget name for activation lookup.
                    row.set_widget_name(item.section);
                    list_ref.append(&row);
                }
            }
            // Select the first match automatically.
            if let Some(first) = list_ref.row_at_index(0) {
                list_ref.select_row(Some(&first));
            }
        }
    };

    // Initial populate (show all items).
    populate("");

    // Wire search entry changes.
    let populate_rc = Rc::new(populate);
    {
        let pop = Rc::clone(&populate_rc);
        search_entry.connect_search_changed(move |entry| {
            let text = entry.text().to_string();
            pop(&text);
        });
    }

    // Arrow key navigation in the search entry moves selection in list_box.
    {
        let list_nav = list_box.clone();
        let key_ctrl = gtk::EventControllerKey::new();
        let dialog_esc = dialog.clone();
        key_ctrl.connect_key_pressed(move |_, keyval, _, _| match keyval {
            gtk::gdk::Key::Down => {
                if let Some(row) = list_nav.selected_row() {
                    let next = row.index() + 1;
                    if let Some(next_row) = list_nav.row_at_index(next) {
                        list_nav.select_row(Some(&next_row));
                    }
                }
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Up => {
                if let Some(row) = list_nav.selected_row() {
                    let prev = row.index() - 1;
                    if prev >= 0
                        && let Some(prev_row) = list_nav.row_at_index(prev)
                    {
                        list_nav.select_row(Some(&prev_row));
                    }
                }
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Escape => {
                dialog_esc.close();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        search_entry.add_controller(key_ctrl);
    }

    // Enter in search entry activates the selected row.
    {
        let list_activate = list_box.clone();
        let dialog_close = dialog.clone();
        let parent_ref = parent.clone();
        search_entry.connect_activate(move |_| {
            if let Some(row) = list_activate.selected_row() {
                let section = row.widget_name().to_string();
                activate_quick_switcher_item(&section, &parent_ref);
                dialog_close.close();
            }
        });
    }

    // Row activated by click or Enter on the list_box itself.
    {
        let dialog_close2 = dialog.clone();
        let parent_ref2 = parent.clone();
        list_box.connect_row_activated(move |_, row| {
            let section = row.widget_name().to_string();
            activate_quick_switcher_item(&section, &parent_ref2);
            dialog_close2.close();
        });
    }

    dialog
}

/// Navigate the main window's content stack to `section`, resolving the
/// toplevel window from any widget already in the tree.
///
/// The affordance a *settings sub-page* needs to deep-link OUT of the settings
/// shell — `settings/mail_import.rs`'s Done-step "View imported" button (it
/// lands on Conversations, where mail lives), the linux peer of tui's
/// `Gesture::Nav(Page::Conversations)`. Deliberately reuses
/// [`activate_quick_switcher_item`]'s content-stack walk rather than a second
/// one, so the sidebar rail follows through the stack's own
/// `visible-child-name` notify exactly as it does for a quick-switcher jump —
/// leaving the settings shell by this door is the same event as leaving it by
/// any other.
pub fn navigate_to_section(widget: &impl IsA<gtk::Widget>, section: &str) {
    if let Some(window) = widget
        .root()
        .and_then(|r| r.downcast::<adw::ApplicationWindow>().ok())
    {
        activate_quick_switcher_item(section, &window);
    }
}

/// Navigate the main window to the settings shell's `sub_id` sub-page,
/// resolving the toplevel window from any widget already in the tree — the
/// two halves ([`navigate_to_section`]'s content-stack walk, then
/// [`navigate_shell_subpage`]) as one door, for a gesture outside the settings
/// shell that deep-links INTO one of its sub-pages (the feed's train-target
/// sheet's "New trained topic" → Personalization, `topic-factors.md` §
/// Authoring surface & picker).
pub fn navigate_to_settings_subpage(widget: &impl IsA<gtk::Widget>, sub_id: &str) {
    let Some(window) = widget
        .root()
        .and_then(|r| r.downcast::<adw::ApplicationWindow>().ok())
    else {
        return;
    };
    if let Some(stack) = split_view_of_window(&window)
        .and_then(|split| split.content())
        .and_then(|content| first_descendant::<gtk::Stack>(&content))
    {
        stack.set_visible_child_name("settings");
        navigate_shell_subpage(&stack, "settings", sub_id);
    }
}

/// Walk a sidebar-swap shell's inner sub-stack to `sub_id` — the second half of
/// reaching a settings (or admin) SUB-page, after the content stack is already
/// showing the shell itself.
///
/// The shell's content child is a `gtk::Box` holding the lone inner
/// `gtk::Stack`, so this scans that Box's direct children for it rather than
/// threading a handle through every caller. Silent when the shell or its inner
/// stack cannot be found: both callers are navigation gestures over a window
/// they just built, and neither has a surface to fail onto.
///
/// ⚠ **One door, two callers, deliberately.** The e2e agent's nav arm
/// (`main.rs`) and the post-succession closing act
/// (`settings::recovery_kit::claim_succession_kit`'s discharge in the
/// `AuthSuccess` handler) both need "land on Settings § Account", and a second
/// hand-written copy of this walk is exactly how a production path and its test
/// path drift into proving different things (`e2e-conventions.md` convention 8 —
/// the agent drives the door a user drives).
pub fn navigate_shell_subpage(content_stack: &gtk::Stack, shell: &str, sub_id: &str) {
    let Some(shell_child) = content_stack.child_by_name(shell) else {
        return;
    };
    let mut child = shell_child.first_child();
    while let Some(w) = child {
        if let Ok(inner) = w.clone().downcast::<gtk::Stack>() {
            crate::views::nav_rail::set_visible_child_forced(&inner, sub_id);
            return;
        }
        child = w.next_sibling();
    }
}

/// Navigate the main window to the given stack section when a quick-switcher
/// item is activated.
fn activate_quick_switcher_item(section: &str, parent: &adw::ApplicationWindow) {
    // Search under the split view's CONTENT, never the window. The sidebar is
    // itself a `gtk::Stack` (`sidebar_stack`, the rail that swaps for the admin
    // and settings shells), so "the first Stack" is an ambiguous target and the
    // wrong answer navigates the rail — a failure quieter than the one this
    // function just came back from, since the rail visibly moves.
    //
    // ⚠ Measured 2026-08-16, because the first version of this comment asserted
    // the opposite: `OverlaySplitView` yields its *content* before its sidebar,
    // so an unscoped search happens to find the right stack today. Scoping is
    // still right — it names the target by construction rather than leaning on
    // an undocumented child order libadwaita may reorder — but do not repeat the
    // claim that the rail comes first; it does not.
    if let Some(stack) = split_view_of_window(parent)
        .and_then(|split| split.content())
        .and_then(|content| first_descendant::<gtk::Stack>(&content))
    {
        stack.set_visible_child_name(section);
    }
}

/// The first descendant of `root` (inclusive) of type `T`, in document order.
///
/// Type-based rather than a hand-written chain of `.child()`/`.content()`
/// downcasts, and that is the whole point — see [`split_view_of_window`].
fn first_descendant<T: glib::object::IsA<gtk::Widget>>(root: &gtk::Widget) -> Option<T> {
    if let Ok(hit) = root.clone().downcast::<T>() {
        return Some(hit);
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(hit) = first_descendant::<T>(&c) {
            return Some(hit);
        }
        child = c.next_sibling();
    }
    None
}

/// The authenticated window's `OverlaySplitView` — the one place the chrome
/// nesting is resolved.
///
/// ⚠ **This was a hand-written downcast chain until 2026-08-16, and the chain
/// was WRONG — in two places.** Its comment claimed the window content is
/// `ToastOverlay → ToolbarView → OverlaySplitView → Stack`; the tree actually
/// built by `build_authenticated_window` is `ToastOverlay → ToolbarView →
/// content_box (a `gtk::Box` holding the error/warning/info labels *and* the
/// split view) → OverlaySplitView → content_with_alerts (another `gtk::Box`) →
/// `gtk::Overlay` → Stack`. Both omitted `Box` hops made the chain resolve to
/// `None`, so `activate_quick_switcher_item` — its only caller — had been a
/// **silent no-op**: activating a quick-switcher row navigated nowhere, with no
/// error and no log, and no test anywhere covered it.
///
/// The lesson is the shape, not the two missing hops: a hand-written widget path
/// keeps compiling when someone inserts a wrapper, and fails by returning
/// `None`, which every caller reads as "this app has no such widget". Searching
/// by TYPE cannot drift that way. It was found by convention 17's layer-(c) walk
/// on its first real run against linux, as a loud `switch_pane` refusal — which
/// is precisely the class of unseen state that layer existing is meant to catch.
pub fn split_view_of_window(window: &adw::ApplicationWindow) -> Option<adw::OverlaySplitView> {
    let content = window.content()?;
    first_descendant::<adw::OverlaySplitView>(&content)
}

// populate_conversation_list deleted: the unified conversations page
// renders its own list off the shared ConversationsManager snapshot via
// `views::conversations::list::ConversationList::render`. The legacy
// DB-backed inbox-drain → populate flow (`fetch_inbox` / `InboxLoaded`) was
// removed entirely in the WS-RPC-everywhere rip-out.

#[cfg(test)]
mod chrome_accessor_tests {
    //! Regression for a widget path that drifted and failed SILENTLY.
    //!
    //! [`split_view_of_window`] and `activate_quick_switcher_item` both used to
    //! walk a hand-written chain of `.child()`/`.content()` downcasts asserting
    //! `ToastOverlay → ToolbarView → OverlaySplitView → Stack`. The tree
    //! `build_authenticated_window` actually builds has a `gtk::Box` at BOTH of
    //! those hops — `content_box` (the error/warning/info labels beside the
    //! split view) and `content_with_alerts` — so the chain resolved to `None`
    //! and the quick switcher navigated nowhere, with no error and no log.
    //!
    //! ⚠ **The bug class, which is what this test is really for:** a hand-written
    //! widget path keeps compiling when someone inserts a wrapper, and fails by
    //! returning `None` — which every caller reads as "this app has no such
    //! widget" rather than as a broken accessor. So the assertions below are
    //! deliberately about *wrapper tolerance* and *which* stack, not about
    //! today's exact nesting: pinning the exact chain here would just recreate
    //! the brittleness in a test. Found by convention 17's layer-(c) walk on its
    //! first real run against linux, surfacing as a loud `switch_pane` refusal.
    use super::{first_descendant, split_view_of_window};
    use adw::prelude::*;

    /// Build the real chrome shape — including BOTH `Box` wrappers — and require
    /// the accessor to resolve through them.
    #[test]
    fn the_split_view_accessor_sees_through_the_box_wrappers() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();

            let split = adw::OverlaySplitView::new();
            split.set_sidebar(Some(&gtk::Label::new(Some("rail"))));
            let stack = gtk::Stack::new();
            stack.add_named(&gtk::Label::new(Some("feed page")), Some("feed"));
            // `content_with_alerts` — wrapper #2, the one that hid the Stack.
            let content_with_alerts = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content_with_alerts.append(&stack);
            split.set_content(Some(&content_with_alerts));

            // `content_box` — wrapper #1, the one that hid the split view.
            let content_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content_box.append(&gtk::Label::new(Some("error-message")));
            content_box.append(&split);

            let toolbar = adw::ToolbarView::new();
            toolbar.set_content(Some(&content_box));
            let toast_overlay = adw::ToastOverlay::new();
            toast_overlay.set_child(Some(&toolbar));

            let window = adw::ApplicationWindow::builder()
                .content(&toast_overlay)
                .build();

            let found = split_view_of_window(&window);
            assert!(
                found.is_some(),
                "the split-view accessor must see through the Box wrappers — a \
                 `None` here is the silent failure this test exists to forbid, \
                 and it is what shipped until 2026-08-16"
            );

            // And the quick switcher's half: the Stack must be found under the
            // split's CONTENT, never window-wide.
            let content = found.unwrap().content().expect("the split has content");
            let stack_found = first_descendant::<gtk::Stack>(&content)
                .expect("the content stack is reachable under the split's content");
            stack_found.set_visible_child_name("feed");
            assert_eq!(
                stack_found.visible_child_name().map(|s| s.to_string()),
                Some("feed".to_owned()),
                "the accessor must return the CONTENT stack, the one the quick \
                 switcher navigates"
            );
        });
    }

    /// The quick switcher actually NAVIGATES — the property that was broken.
    ///
    /// This is deliberately a pin on `activate_quick_switcher_item` itself
    /// rather than on GTK's child order. The first draft of this test asserted
    /// that a split-wide `gtk::Stack` search reaches the SIDEBAR rail first, as
    /// the reason for scoping the search to `split.content()`. **That was
    /// measured and refuted** (2026-08-16): `OverlaySplitView` yields its
    /// *content* before its sidebar, so the naive search happens to land on the
    /// right stack today. Scoping to `split.content()` is still correct — it is
    /// precise by construction instead of leaning on an undocumented child
    /// order that a libadwaita release could reorder without telling anyone —
    /// but the honest justification is *"do not depend on incidental order"*,
    /// not *"the rail comes first"*.
    ///
    /// So the assertion below is about the app's own behaviour, which is stable:
    /// activating a row moves the CONTENT stack and leaves the rail alone.
    #[test]
    fn activating_a_quick_switcher_row_moves_the_content_stack_not_the_rail() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();

            let split = adw::OverlaySplitView::new();
            let rail = gtk::Stack::new();
            rail.add_named(&gtk::Label::new(Some("rail-main")), Some("main"));
            rail.add_named(&gtk::Label::new(Some("rail-events")), Some("events"));
            rail.set_visible_child_name("main");
            split.set_sidebar(Some(&rail));

            let content_stack = gtk::Stack::new();
            content_stack.add_named(&gtk::Label::new(Some("feed")), Some("feed"));
            content_stack.add_named(&gtk::Label::new(Some("events")), Some("events"));
            content_stack.set_visible_child_name("feed");
            // Both `Box` wrappers the real tree has, so this exercises the same
            // path the shipped window does.
            let content_with_alerts = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content_with_alerts.append(&content_stack);
            split.set_content(Some(&content_with_alerts));

            let content_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content_box.append(&split);
            let toolbar = adw::ToolbarView::new();
            toolbar.set_content(Some(&content_box));
            let toast_overlay = adw::ToastOverlay::new();
            toast_overlay.set_child(Some(&toolbar));
            let window = adw::ApplicationWindow::builder()
                .content(&toast_overlay)
                .build();

            super::activate_quick_switcher_item("events", &window);

            assert_eq!(
                content_stack.visible_child_name().map(|s| s.to_string()),
                Some("events".to_owned()),
                "activating a quick-switcher row must navigate the content stack. \
                 Until 2026-08-16 this was a SILENT no-op: the hand-written widget \
                 chain missed two `Box` wrappers, resolved to `None`, and the \
                 function returned having done nothing at all"
            );
            assert_eq!(
                rail.visible_child_name().map(|s| s.to_string()),
                Some("main".to_owned()),
                "and it must not drive the sidebar rail, which is also a \
                 `gtk::Stack` and also has an `events` child"
            );
        });
    }
}
