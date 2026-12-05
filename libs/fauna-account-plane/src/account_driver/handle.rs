//! The command service: the `Send + Clone` handle every consumer holds, the
//! command it sends, and the store-thread side that serves a **local**
//! command at a pass's yield point (`account-data-plane.md` § The client-side
//! lifecycle, the pump bullet → *Commands and passes*).

use std::sync::Arc;

use anyhow::{Context, Result};
use ed25519_dalek::SigningKey;
use fauna_account_store::backend::StoreBackend;
use fauna_account_store::store::AccountStore;
use fauna_account_store::types::{IntentDrainer, IntentStatus, StateEntry};
use fauna_core::fleet_removal::{
    FleetMembersView, FleetRemovalRefusal, NestDeletion, PendingFleetRemoval,
};
use fauna_protocol::merge_policy::LwwStamp;
use fauna_protocol::scope::ContentScope;
use fauna_protocol::{RpcErrorClass, RpcRequester};
use tokio::sync::{mpsc, oneshot, watch};

use crate::account_state_plane::{AccountStatePlane, ItemId};
use crate::device_endpoints_writer::EndpointFacts;
use crate::observation_intake::{Observation, ObservationOutcome, record_observation};
use crate::preference_put::put_preference_local;
use crate::principal_custody::{EnrollmentRefusal, PrincipalBundleStatus, PrincipalCustody};

use super::e2e_holds::Prompt;
#[cfg(any(debug_assertions, feature = "e2e-agent"))]
use super::e2e_readers::{EscrowWrapCoordinate, escrow_wrap_coordinates};
use super::enrollment::EnrollmentRetirement;
use super::now_ms;
use super::pass::PumpReport;

/// One transition of an outbox row over the handle: how an app-only drain
/// settles an intent after its send ([`AccountStoreHandle::drain_mls_outbox`],
/// [`AccountStoreHandle::drain_identity_outbox`]), or the user's retry or discard of a parked one
/// ([`AccountStoreHandle::outbox_retry`], [`AccountStoreHandle::outbox_discard`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IntentSettle {
    /// Accepted: delete it (completion is deletion).
    Ack,
    /// Permanent failure: park it with its stable reason code (its scope's
    /// remainder waits behind it).
    Park(String),
    /// Retryable failure: count an attempt, keep it.
    Attempt,
    /// The user's retry: a parked intent back to pending.
    Retry,
    /// The user's discard: delete a parked intent, and only a parked one.
    Discard,
}

pub(crate) enum Cmd {
    DataVersion {
        reply: oneshot::Sender<Result<Option<u64>>>,
    },
    GetPreference {
        kind: String,
        reply: oneshot::Sender<Result<Option<StateEntry>>>,
    },
    StatesOfKind {
        kind: String,
        reply: oneshot::Sender<Result<Vec<StateEntry>>>,
    },
    PutPreference {
        kind: String,
        value: Vec<u8>,
        reply: oneshot::Sender<Result<LwwStamp>>,
    },
    /// The moderation rows' write door ([`AccountStoreHandle::write_moderation`]).
    WriteModeration {
        changes: Vec<fauna_core::moderation_rows::ModerationChange>,
        reply: oneshot::Sender<Result<bool>>,
    },
    RegisterContentScope {
        scope: ContentScope,
        reply: oneshot::Sender<()>,
    },
    EnqueueIntent {
        kind: String,
        scope: String,
        payload: Vec<u8>,
        drainer: IntentDrainer,
        reply: oneshot::Sender<Result<[u8; 16]>>,
    },
    /// One retired identity's intent carried into this outbox verbatim
    /// ([`AccountStoreHandle::carry_intent`]).
    CarryIntent {
        intent: fauna_account_store::types::NewOutboxIntent,
        parked: Option<String>,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// Every undrained outbox row, `(scope, channel_seq)` ascending — the
    /// unsent-changes read model's source ([`AccountStoreHandle::outbox_rows`])
    /// and, filtered to [`IntentDrainer::Mls`], the MLS drain's read.
    OutboxRows {
        reply: oneshot::Sender<Result<Vec<fauna_account_store::types::OutboxIntent>>>,
    },
    /// One outbox row transition: the MLS drain's settle after a send, or the
    /// user's retry or discard of a parked intent.
    SettleIntent {
        intent_id: [u8; 16],
        settle: IntentSettle,
        reply: oneshot::Sender<Result<bool>>,
    },
    SetEndpointFacts {
        facts: EndpointFacts,
        reply: oneshot::Sender<()>,
    },
    PrincipalBundleStatus {
        reply: oneshot::Sender<PrincipalBundleStatus>,
    },
    GroupCeremonyAuthority {
        reply: oneshot::Sender<Option<GroupCeremonyAuthority>>,
    },
    CachedNestFacts {
        reply: oneshot::Sender<Option<crate::host_legs::PeerLegNestFacts>>,
    },
    /// One caller-owned meta-table row, read
    /// ([`AccountStoreHandle::meta_get`]).
    MetaGet {
        key: String,
        reply: oneshot::Sender<Result<Option<Vec<u8>>>>,
    },
    /// …and written ([`AccountStoreHandle::meta_put`]).
    MetaPut {
        key: String,
        bytes: Vec<u8>,
        reply: oneshot::Sender<Result<()>>,
    },
    /// The store's listed fact for one scope
    /// ([`AccountStoreHandle::scope_listed`]).
    Listed {
        scope: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// Which sources of a held generation's key stand for this device
    /// ([`AccountStoreHandle::unkeyed_hold`]).
    UnkeyedHold {
        reply: oneshot::Sender<Result<crate::unkeyed_hold::HoldSources>>,
    },
    RecordObservation {
        observation: Observation,
        reply: oneshot::Sender<Result<ObservationOutcome>>,
    },
    RaiseReadMarker {
        channel_id_hex: String,
        through: u64,
        reply: oneshot::Sender<Result<bool>>,
    },
    PutCustodianEndpoints {
        value: fauna_core::custodian_endpoints::CustodianEndpoints,
        reply: oneshot::Sender<Result<u64>>,
    },
    WriteContactOverlay {
        actor_id_hex: String,
        write: crate::contact_overlay_rows::OverlayWrite,
        reply: oneshot::Sender<Result<crate::contact_overlay_rows::OverlayWriteOutcome>>,
    },
    FoldContactOverlay {
        predecessor_hex: String,
        successor_hex: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The offline-share ceremony record's write door
    /// ([`AccountStoreHandle::merge_group_shares`]), boxed because an
    /// initiated record can carry a scope's machinery root.
    MergeGroupShares {
        replica: Box<fauna_core::group_ceremony::GroupShareConfig>,
        reply: oneshot::Sender<Result<fauna_core::group_ceremony::GroupShareConfig>>,
    },
    /// The backup-destination list's write door
    /// ([`AccountStoreHandle::write_backup_destinations`]).
    WriteBackupDestinations {
        source_nest: [u8; 32],
        backup: fauna_core::data::BackupConfig,
        reply: oneshot::Sender<Result<fauna_core::backup_state::BackupState>>,
    },
    /// The destination marks' write door
    /// ([`AccountStoreHandle::merge_destination_marks`]).
    MergeDestinationMarks {
        marks: Vec<fauna_core::data::DestinationUnattestedMark>,
        reply: oneshot::Sender<Result<Vec<fauna_core::data::DestinationUnattestedMark>>>,
    },
    /// The ATProto identity custody's write door
    /// ([`AccountStoreHandle::merge_atproto_identity`]), boxed like the
    /// ceremony record: it carries the senior rotation keys.
    MergeAtprotoIdentity {
        replica: Box<fauna_core::data::AtprotoIdentityConfig>,
        reply: oneshot::Sender<Result<fauna_core::data::AtprotoIdentityConfig>>,
    },
    /// The custody ceremony state's write door
    /// ([`AccountStoreHandle::merge_custody`]), boxed like the group-share
    /// ceremony record: it carries verbatim signed envelopes.
    MergeCustody {
        replica: Box<fauna_core::custody_ceremony::CustodyConfig>,
        /// The machinery's write (the ceremony sink, the drive pass) rather
        /// than a surface's gesture — [`Self::is_background_write`].
        background: bool,
        reply: oneshot::Sender<Result<fauna_core::custody_ceremony::CustodyConfig>>,
    },
    /// The npub confirmation's write door
    /// ([`AccountStoreHandle::confirm_nostr_npub`]).
    ConfirmNostrNpub {
        now: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The DNS record's write door ([`AccountStoreHandle::write_dns`]),
    /// boxed like the ceremony record: it carries provider credentials.
    WriteDns {
        next: Box<fauna_core::data::DnsConfig>,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The mail import's remembered source
    /// ([`AccountStoreHandle::write_mail_import_source`]) — `None` forgets it.
    WriteMailImportSource {
        next: Option<Box<fauna_core::mail_import_source::RememberedImportSource>>,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The consent-time mint's manifest row
    /// ([`AccountStoreHandle::write_kind_manifest`]).
    WriteKindManifest {
        client_id: String,
        manifest: Box<fauna_protocol::kind_manifest::VerifiedManifest>,
        admitted_at_ms: i64,
        reply: oneshot::Sender<Result<u64>>,
    },
    /// An app credential's mint door ([`AccountStoreHandle::put_app_credential`]),
    /// boxed like the DNS record: it carries the secret.
    PutAppCredential {
        credential: Box<fauna_core::data::AtprotoAppCredential>,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// An app credential's revoke door
    /// ([`AccountStoreHandle::revoke_app_credential`]).
    RevokeAppCredential {
        credential_id: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// A followed folder's follow door ([`AccountStoreHandle::put_follow`]).
    PutFollow {
        follow: Box<fauna_core::data::FollowedFolder>,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// A followed folder's unfollow door ([`AccountStoreHandle::unfollow`]).
    Unfollow {
        home_nest_url: String,
        folder_id: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The mail-state row's write door
    /// ([`AccountStoreHandle::write_mail_state`]), boxed: it carries the
    /// MSEK and its grace window.
    WriteMailState {
        state: Box<fauna_core::mail_rows::MailStateRow>,
        now: fauna_core::data::Timestamp,
        /// The machinery's write (the connect-time key mint) rather than a
        /// surface's gesture — [`Self::is_background_write`].
        background: bool,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The rotation sentinel's clear door
    /// ([`AccountStoreHandle::clear_mail_rotation`]), boxed: it carries the
    /// MSEK′ the clear names.
    ClearMailRotation {
        new_msek: Box<fauna_core::secret::SecretArray32>,
        now: fauna_core::data::Timestamp,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// A mail credential's put door
    /// ([`AccountStoreHandle::put_mail_credential`]), boxed: it carries the
    /// secret.
    PutMailCredential {
        credential: Box<fauna_core::data::MailCredential>,
        now: fauna_core::data::Timestamp,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// A mail credential's generation-marker door
    /// ([`AccountStoreHandle::mark_mail_credential_wrapped`]).
    MarkMailCredentialWrapped {
        credential_id: String,
        fingerprint: fauna_core::data::MsekFingerprint,
        now: fauna_core::data::Timestamp,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// A mail credential's token-mint-stamp door
    /// ([`AccountStoreHandle::mark_mail_credential_token_minted`]).
    MarkMailCredentialTokenMinted {
        credential_id: String,
        minted_at: u64,
        now: fauna_core::data::Timestamp,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// A mail credential's soft-revoke door
    /// ([`AccountStoreHandle::revoke_mail_credential`]).
    RevokeMailCredential {
        credential_id: String,
        now: fauna_core::data::Timestamp,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// A retired MSEK generation's door
    /// ([`AccountStoreHandle::retire_mail_generation`]), boxed: it carries the
    /// retired MSEK.
    RetireMailGeneration {
        generation: Box<fauna_core::data::PriorMsekRetirement>,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The succession ledger's write door
    /// ([`AccountStoreHandle::merge_succession_ledger`]), boxed because a
    /// ledger carries the whole grant log.
    MergeSuccessionLedger {
        self_actor: fauna_core::identity::ActorId,
        replica: Box<fauna_core::succession_ledger::SuccessionLedger>,
        attested: Vec<fauna_core::identity::ActorId>,
        reply: oneshot::Sender<Result<fauna_core::succession_ledger::SuccessionLedger>>,
    },
    /// Shared-folder content-key custody's write door
    /// ([`AccountStoreHandle::merge_folder_keys`]), boxed because a replica
    /// carries every set's generation history.
    MergeFolderKeys {
        replica: Box<fauna_core::data::FoldersConfig>,
        reply: oneshot::Sender<Result<fauna_core::data::FoldersConfig>>,
    },
    /// A folder-key staging's settle door
    /// ([`AccountStoreHandle::settle_folder_removal`]).
    SettleFolderRemoval {
        removal: Box<fauna_core::data::FolderPendingRemoval>,
        reply: oneshot::Sender<Result<fauna_core::data::FoldersConfig>>,
    },
    RepointSuccessionLedger {
        retired: fauna_core::identity::ActorId,
        successor: fauna_core::identity::ActorId,
        reply: oneshot::Sender<Result<bool>>,
    },
    RaiseGrantMarks {
        self_actor: fauna_core::identity::ActorId,
        predecessor: fauna_core::identity::ActorId,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The period-key custody's write door
    /// ([`AccountStoreHandle::merge_subscriptions`]), boxed like the DNS
    /// record: it carries the period keys.
    MergeSubscriptions {
        replica: Box<fauna_core::data::SubscriptionsConfig>,
        reply: oneshot::Sender<Result<fauna_core::data::SubscriptionsConfig>>,
    },
    /// A staged removal's settle door
    /// ([`AccountStoreHandle::settle_pending_removal`]).
    SettlePendingRemoval {
        removal: Box<fauna_core::data::PendingRemoval>,
        reply: oneshot::Sender<Result<fauna_core::data::SubscriptionsConfig>>,
    },
    /// The peer-anchor cache's write door
    /// ([`AccountStoreHandle::merge_peer_anchors`]).
    MergePeerAnchors {
        replica: Box<fauna_core::data::PeerAnchors>,
        reply: oneshot::Sender<Result<fauna_core::data::PeerAnchors>>,
    },
    /// The deployment-seed custody's write door
    /// ([`AccountStoreHandle::merge_deployment_seeds`]): it carries the seeds.
    MergeDeploymentSeeds {
        replica: Vec<fauna_core::data::DeploymentSeedEntry>,
        reply: oneshot::Sender<Result<Vec<fauna_core::data::DeploymentSeedEntry>>>,
    },
    /// The deployment-seed custody's publication check
    /// ([`AccountStoreHandle::deployment_seed_published`]) — a read.
    DeploymentSeedPublished {
        nest_actor_id: [u8; 32],
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The refused-change list's write door
    /// ([`AccountStoreHandle::write_refused_scheduling_changes`]). Its
    /// `Record` and `Merge` are the runtime's own machinery's — a background
    /// write, the one local command that is a source of the store-change
    /// notice ([`Cmd::is_background_write`]); `Dismiss` is the owner's
    /// gesture.
    WriteRefusedChanges {
        write: crate::refused_change_rows::RefusedChangeWrite,
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The pairing mark's write door
    /// ([`AccountStoreHandle::put_pairing_mark`]) — a gesture's own write.
    PutPairingMark {
        nest_id: [u8; 32],
        digest: [u8; 32],
        reply: oneshot::Sender<Result<bool>>,
    },
    /// The blessed-nests write door
    /// ([`AccountStoreHandle::set_nest_blessed`]).
    SetNestBlessed {
        nest_id: [u8; 32],
        blessed: bool,
        now: u64,
        reply: oneshot::Sender<Result<bool>>,
    },
    PutCustodiesHeld {
        value: fauna_core::custodies_held::CustodyHeld,
        reply: oneshot::Sender<Result<u64>>,
    },
    PutShareEndpoints {
        value: fauna_core::share_endpoints::ShareEndpoints,
        reply: oneshot::Sender<Result<u64>>,
    },
    TombstoneShareEndpoints {
        channel_id: [u8; 32],
        member: [u8; 32],
        reply: oneshot::Sender<Result<bool>>,
    },
    TombstoneShareEndpointsOfSet {
        channel_id: [u8; 32],
        reply: oneshot::Sender<Result<usize>>,
    },
    /// The offline-share ceremony's two fleet-scope custody write-throughs and
    /// its group-plane adoption, boxed because a `GroupHeldRootRecord` carries
    /// the scope's machinery root and a snapshot is a whole ceremony's rows.
    PutGroupHeldRoot {
        record: Box<fauna_core::group_generation::GroupHeldRootRecord>,
        reply: oneshot::Sender<Result<u64>>,
    },
    PutGroupReceptionKey {
        record: Box<fauna_core::group_generation::GroupReceptionKeyRecord>,
        reply: oneshot::Sender<Result<u64>>,
    },
    AdoptGroupRows {
        root: Box<fauna_core::group_generation::GroupHeldRootRecord>,
        rows: Vec<fauna_core::group_ceremony::GroupPlaneRow>,
        reply: oneshot::Sender<Result<crate::group_state_plane::AdoptReport>>,
    },
    GroupScopeStates {
        scope_id: [u8; 32],
        reply: oneshot::Sender<Result<Vec<fauna_account_store::types::StateEntry>>>,
    },
    GroupRosterSnapshot {
        reply: oneshot::Sender<Result<crate::group_scope_view::GroupRosterSnapshot>>,
    },
    /// The group pump leg's three doors ([`AccountStoreHandle::group_pump_scopes`],
    /// [`AccountStoreHandle::put_group_endpoints`],
    /// [`AccountStoreHandle::walk_group_scope`]); the entry is boxed like
    /// the other door values.
    GroupPumpScopes {
        own_actor: fauna_core::identity::ActorId,
        reply: oneshot::Sender<Result<Vec<crate::group_pump::GroupPumpScope>>>,
    },
    PutGroupEndpoints {
        entry: Box<fauna_core::device_endpoints::DeviceEndpointsEntry>,
        at_ms: i64,
        reply: oneshot::Sender<Result<usize>>,
    },
    WalkGroupScope {
        scope_id: [u8; 32],
        channel: std::sync::Arc<dyn crate::group_pump::GroupFeedChannel>,
        reply: oneshot::Sender<Result<crate::account_state_plane::WalkReport>>,
    },
    /// The lift's write ([`AccountStoreHandle::put_group_file`]).
    PutGroupFile {
        scope_id: [u8; 32],
        draft: Box<crate::group_set::GroupFileDraft>,
        reply: oneshot::Sender<Result<u64>>,
    },
    /// Which device principals hold the generation key at this store's
    /// resolved tip (`generation_tip::keyed_principals_at_tip`) — the
    /// keyless-posture badge's read door. `None` = no tip resolves for this
    /// observer (render nothing; fail-safe).
    KeyedPrincipals {
        reply: oneshot::Sender<Result<Option<std::collections::BTreeSet<[u8; 32]>>>>,
    },
    /// This device's own p2p participation row
    /// (`crate::p2p_participation`) — the share driver's and the devices
    /// page's read door. A local read.
    P2pParticipation {
        reply: oneshot::Sender<crate::p2p_participation::P2pParticipation>,
    },
    /// The user's own switch on this device (`device-p2p-participation-toggle`
    /// on this device's own row): rests the row. The listeners react through
    /// the two bind doors, never here.
    SetP2pParticipation {
        on: bool,
        reply: oneshot::Sender<Result<()>>,
    },
    /// The app host left or re-entered the foreground
    /// ([`AccountStoreHandle::set_foreground`]). The seat is already set when
    /// this arrives; leaving stands the legs down here, between passes.
    SetForeground {
        foreground: bool,
        reply: oneshot::Sender<()>,
    },
    /// Which `sync_devices` row this machine's grant is actually registered on
    /// ([`PrincipalSlot::grant_registration_row`]) — the This-device badge's
    /// read door. `None` = nothing enrolled for this actor yet.
    EnrolledDeviceRow {
        reply: oneshot::Sender<Option<String>>,
    },
    /// The nest's standing refusal of this machine's enrollment, if any
    /// ([`PrincipalSlot::enrollment_refusal`]) — the Devices page's
    /// `error-message` read door. `None` = nothing refused, or healed since.
    EnrollmentRefusal {
        reply: oneshot::Sender<Option<EnrollmentRefusal>>,
    },
    ReconcileNow {
        reply: oneshot::Sender<PumpReport>,
        /// [`Prompt::Awaited`] for [`AccountStoreHandle::walk_fleet`]'s pass
        /// alone — the one an e2e walk hold never keeps back.
        fleet_walk: Prompt,
    },
    /// An awaited publish ([`AccountStoreHandle::publish_ledger`], the
    /// grant-mint door's; [`AccountStoreHandle::publish_mail`], the mail
    /// rotation's): the publish step run now, answered `Ok` only when no row
    /// of `kind` this device wrote stays unsent. `what` names those rows in
    /// the refusal. Pass-bound, like the local-write wake's publish it runs
    /// early — and the one pass-bound command whose park is BOUNDED: still
    /// parked at `FIRST_PASS_WAIT` it is refused not ready
    /// (`NotReadyReason::PublishPending`, through [`Cmd::refuse`]), nothing
    /// sent, the rows owed to the runtime's next publish
    /// (`account-client-lifecycle.md` § The client-side lifecycle, the pump
    /// bullet → *Commands and passes*, the awaited publish's bound).
    PublishOwn {
        kind: &'static str,
        what: &'static str,
        reply: oneshot::Sender<Result<(), OwnRowsOwed>>,
    },
    /// The explicit pass barrier ([`AccountStoreHandle::settled`]): a
    /// pass-bound no-op, answered only between passes.
    Settled {
        reply: oneshot::Sender<()>,
    },
    /// The sign-out leg: retire this machine's enrollment nest-side while the
    /// runtime still holds the writer key and the app session
    /// ([`AccountStoreHandle::shutdown_for_sign_out`]).
    RetireEnrollment {
        reply: oneshot::Sender<EnrollmentRetirement>,
    },
    /// The let-go's read ([`AccountStoreHandle::dead_generations`]).
    DeadGenerations {
        reply: oneshot::Sender<Result<Vec<crate::generation_let_go::DeadGeneration>>>,
    },
    /// The let-go itself ([`AccountStoreHandle::let_go`]).
    LetGo {
        generations: std::collections::BTreeSet<[u8; 32]>,
        reply: oneshot::Sender<Result<crate::generation_let_go::LetGoReport>>,
    },
    /// The restore gesture from a custodian nest
    /// ([`AccountStoreHandle::restore_from_custodian`]).
    RestoreFromCustodian {
        url: String,
        reply: oneshot::Sender<Result<crate::host_legs::CustodianRestoreOutcome>>,
    },
    /// The same action's durable intent, staged BEFORE the nest deletion
    /// ([`AccountStoreHandle::stage_fleet_removal`]).
    StageFleetRemoval {
        removal: PendingFleetRemoval,
        reply: oneshot::Sender<Result<()>>,
    },
    /// …and settled on what the nest deletion came to
    /// ([`AccountStoreHandle::settle_fleet_removal`]).
    SettleFleetRemoval {
        removal: PendingFleetRemoval,
        outcome: NestDeletion,
        reply: oneshot::Sender<Result<()>>,
    },
    /// The same action's resolution half, asked BEFORE the nest deletion:
    /// which fleet members removing nest row `row` excludes
    /// ([`AccountStoreHandle::resolve_fleet_removal`]).
    ResolveFleetRemoval {
        row: String,
        claimed: Option<[u8; 32]>,
        reply: oneshot::Sender<Result<Vec<[u8; 32]>, FleetRemovalRefusal>>,
    },
    /// The devices page's read of the member-addressed door: this device's
    /// fleet id and every verified member no roster row accounts for
    /// ([`AccountStoreHandle::unaccounted_fleet_members`]).
    UnaccountedFleetMembers {
        roster: Vec<(String, Option<[u8; 32]>)>,
        reply: oneshot::Sender<Result<FleetMembersView>>,
    },
    /// Where this replica's `fauna.state.escrow-wrap` rows sit on the fleet
    /// feed ([`AccountStoreHandle::escrow_wrap_coordinates`]) — e2e-only.
    #[cfg(any(debug_assertions, feature = "e2e-agent"))]
    EscrowWrapCoordinates {
        reply: oneshot::Sender<Result<Vec<EscrowWrapCoordinate>>>,
    },
    /// The fleet ids this replica's verified fleet view excludes
    /// ([`AccountStoreHandle::removed_device_ids`]).
    RemovedDeviceIds {
        reply: oneshot::Sender<Result<std::collections::HashSet<[u8; 32]>>>,
    },
    /// Every fleet id this replica's verified fleet view names, members and
    /// removed alike ([`AccountStoreHandle::fleet_device_ids`]).
    FleetDeviceIds {
        reply: oneshot::Sender<Result<Vec<[u8; 32]>>>,
    },
    /// The member-addressed door's one leg: resolve `member` by its fleet id
    /// and write its `Removed` row ([`AccountStoreHandle::remove_fleet_member`]).
    RemoveFleetMember {
        member: [u8; 32],
        reply: oneshot::Sender<Result<(), FleetRemovalRefusal>>,
    },
    /// The host stopped a runtime of this store that this one displaced
    /// ([`AccountStoreHandle::engine_role_vacated`]): a non-holder re-tries
    /// the engine election now rather than at its backstop tick.
    EngineRoleVacated,
    Shutdown {
        reply: oneshot::Sender<()>,
    },
}

impl Cmd {
    /// Whether the store loop serves this command **inside** a pass, at the
    /// pass's next yield point, rather than parking it until the pass ends
    /// (`account-data-plane.md` § The client-side lifecycle, the pump bullet
    /// → *Commands and passes*). The test is the ruling's: a local command
    /// touches the store only through transactions of its own, holds nothing
    /// the pass loads at its start and persists at its end, borrows nothing
    /// the pass borrows exclusively, and does no network — which makes its
    /// interleaving with a pass at an await point exactly the sanctioned
    /// multi-process posture (a non-holder writing the store the holder
    /// pumps). Every variant's verdict, and the argument for it:
    ///
    /// - **The reads** (preferences, kinds, a group scope's rows, the slot's
    ///   status and grant, the cached nest facts, a caller-owned meta row) —
    ///   local: one store read or a slot read.
    /// - **`PutPreference`, `WriteModeration`, `EnqueueIntent`,
    ///   `OutboxRows`, `SettleIntent`, `RegisterContentScope`** —
    ///   local: a store write of their own (the publish is the publish
    ///   step's), or app-fed state every pass re-derives from at its start.
    /// - **`MetaGet`, `MetaPut`** — local: one meta-table read or write on a
    ///   key the CALLER owns (the share pump's transfer ledger, whose
    ///   load-at-start, persist-at-end cycle is that pump's own). A key an
    ///   account pass loads at its start and persists at its end is the
    ///   pass's, never a caller's to write — the door's contract
    ///   ([`AccountStoreHandle::meta_put`]), not something the loop checks.
    /// - **`SetEndpointFacts`** — local: every pass reads a snapshot of the
    ///   facts taken at its start, so a set during a pass borrows nothing it
    ///   holds and lands for the next one — exactly when a parked set landed.
    /// - **`RecordObservation`, `RaiseReadMarker`** — local: a read-modify-
    ///   write of one delegable (`Gen0`) entry whose read and write run with
    ///   no yield between them, so no walk page merges between the two; the
    ///   coordinate an observation resolves is whatever the walk has merged
    ///   so far — a record not yet carried answers `Unresolved`, as it does
    ///   between passes; the publish is the publish step's.
    /// - **The fleet-removal quartet** — local: resolve is a store read,
    ///   stage and settle update the slot's staged intents, persisted on
    ///   every update and never held by a pass across its run, and the
    ///   `Removed` row is a `Gen0` local write. The caller owns the order
    ///   (resolve → stage → nest deletion → settle); the pass's reconcile of
    ///   the staged intents has no yield point between its read of the slot
    ///   and its last write to it, so it reads the slot wholly before or
    ///   after a command, and its in-flight bound already covers a deletion
    ///   racing a pass (`fleet_removal` module docs).
    /// - **The member door's pair** (`UnaccountedFleetMembers`,
    ///   `RemoveFleetMember`) — local, for the quartet's reasons: the list is
    ///   the same store read as resolve, and the removal is that read followed
    ///   by the same `Gen0` local write with no yield between them.
    /// - **`RemovedDeviceIds`**, **`FleetDeviceIds`** — local: the same
    ///   device-set store read, and nothing written.
    /// - **`AdoptGroupRows`** — local: store transactions of its own on a
    ///   group scope, with no feed. A pass's group leg (the authority-
    ///   revocation severance) does read and write group scopes across its
    ///   awaits, but adoption is an `apply_class2` merge — monotone — so one
    ///   landing between those awaits is seen a pass later, never overwritten.
    /// - **The group pump leg's doors** — local, for `AdoptGroupRows`'
    ///   reason: the scope read is a store read, the endpoints write a
    ///   machinery-root plane write with no feed, and the walk's merges are
    ///   the same monotone `apply_class2`. The walk alone waits on a network
    ///   while it is served, so the pass is not polled for its length; the
    ///   channel the caller hands in bounds every request
    ///   (`fauna_sync_engine::share_glue`'s group leg), and a scope's walk is
    ///   a few pages.
    /// - **The custody, group and share door puts** ([`Cmd::tip_sealed_kind`])
    ///   — local **while an admissible generation tip resolves**: the local
    ///   write is then store work only, and the publish is the publish
    ///   step's. With none, the door runs the first-need mint — an escrow
    ///   deposit and a publish, under the plane's mint lock, which a pass's
    ///   own tip-sealed put may be holding — so inside a pass the put is
    ///   parked instead ([`serve_local_cmd`] asks
    ///   [`AccountStatePlane::origination_mints`] first), re-asked at every
    ///   breath of the pass and served at the first where a tip resolves,
    ///   minted after the pass when it ends first, refused not-ready at the
    ///   bound (`super::drive::drive_pass`, the tip wait).
    /// - **Pass-bound:** `ReconcileNow` (a pass of its own); `PublishOwn`
    ///   (the publish step, which a pass runs too — one publisher of each
    ///   plane's ordered log per process, and a network leg, so it is
    ///   neither served at a breath nor run beside the pass; its park alone
    ///   is bounded, `FIRST_PASS_WAIT`, refused not-ready past it); `Settled` (the
    ///   barrier — answered between passes by definition);
    ///   `RestoreFromCustodian` (it walks both account-state planes, as a
    ///   pass does, so it never interleaves with one); `SetForeground` (its
    ///   background half stands the legs down, which the pass in flight is
    ///   using — the yield's stand-down is between passes for the same
    ///   reason); `RetireEnrollment`
    ///   and `Shutdown` (they end the principal's sessions, which no pass may
    ///   be mid-flight for); `DeadGenerations` and `LetGo` (they ask the
    ///   holder and retire at the nest, and the dead read must not race a
    ///   pass's own retires and re-seals).
    pub(crate) fn is_local(&self) -> bool {
        match self {
            #[cfg(any(debug_assertions, feature = "e2e-agent"))]
            Cmd::EscrowWrapCoordinates { .. } => true,
            Cmd::DataVersion { .. }
            | Cmd::GetPreference { .. }
            | Cmd::StatesOfKind { .. }
            | Cmd::DeploymentSeedPublished { .. }
            | Cmd::PutPreference { .. }
            | Cmd::WriteModeration { .. }
            | Cmd::RegisterContentScope { .. }
            | Cmd::EnqueueIntent { .. }
            | Cmd::CarryIntent { .. }
            | Cmd::OutboxRows { .. }
            | Cmd::SettleIntent { .. }
            | Cmd::PrincipalBundleStatus { .. }
            | Cmd::GroupCeremonyAuthority { .. }
            | Cmd::CachedNestFacts { .. }
            | Cmd::GroupScopeStates { .. }
            | Cmd::GroupRosterSnapshot { .. }
            | Cmd::GroupPumpScopes { .. }
            | Cmd::PutGroupEndpoints { .. }
            | Cmd::WalkGroupScope { .. }
            | Cmd::PutGroupFile { .. }
            | Cmd::KeyedPrincipals { .. }
            | Cmd::P2pParticipation { .. }
            | Cmd::SetP2pParticipation { .. }
            | Cmd::EnrolledDeviceRow { .. }
            | Cmd::EnrollmentRefusal { .. }
            | Cmd::SetEndpointFacts { .. }
            | Cmd::RecordObservation { .. }
            | Cmd::RaiseReadMarker { .. }
            | Cmd::PutCustodianEndpoints { .. }
            | Cmd::WriteContactOverlay { .. }
            | Cmd::FoldContactOverlay { .. }
            | Cmd::MergeGroupShares { .. }
            | Cmd::MergeAtprotoIdentity { .. }
            | Cmd::MergeCustody { .. }
            | Cmd::ConfirmNostrNpub { .. }
            | Cmd::WriteBackupDestinations { .. }
            | Cmd::MergeDestinationMarks { .. }
            | Cmd::WriteDns { .. }
            | Cmd::WriteMailImportSource { .. }
            | Cmd::WriteKindManifest { .. }
            | Cmd::PutAppCredential { .. }
            | Cmd::RevokeAppCredential { .. }
            | Cmd::WriteMailState { .. }
            | Cmd::ClearMailRotation { .. }
            | Cmd::PutMailCredential { .. }
            | Cmd::MarkMailCredentialWrapped { .. }
            | Cmd::MarkMailCredentialTokenMinted { .. }
            | Cmd::RevokeMailCredential { .. }
            | Cmd::RetireMailGeneration { .. }
            | Cmd::PutFollow { .. }
            | Cmd::Unfollow { .. }
            | Cmd::MergeSuccessionLedger { .. }
            | Cmd::RepointSuccessionLedger { .. }
            | Cmd::RaiseGrantMarks { .. }
            | Cmd::MergeSubscriptions { .. }
            | Cmd::SettlePendingRemoval { .. }
            | Cmd::MergeFolderKeys { .. }
            | Cmd::SettleFolderRemoval { .. }
            | Cmd::MergeDeploymentSeeds { .. }
            | Cmd::MergePeerAnchors { .. }
            | Cmd::WriteRefusedChanges { .. }
            | Cmd::SetNestBlessed { .. }
            | Cmd::PutPairingMark { .. }
            | Cmd::PutCustodiesHeld { .. }
            | Cmd::PutShareEndpoints { .. }
            | Cmd::TombstoneShareEndpoints { .. }
            | Cmd::TombstoneShareEndpointsOfSet { .. }
            | Cmd::PutGroupHeldRoot { .. }
            | Cmd::PutGroupReceptionKey { .. }
            | Cmd::AdoptGroupRows { .. }
            | Cmd::StageFleetRemoval { .. }
            | Cmd::SettleFleetRemoval { .. }
            | Cmd::ResolveFleetRemoval { .. }
            | Cmd::UnaccountedFleetMembers { .. }
            | Cmd::RemovedDeviceIds { .. }
            | Cmd::FleetDeviceIds { .. }
            | Cmd::RemoveFleetMember { .. }
            | Cmd::MetaGet { .. }
            | Cmd::MetaPut { .. }
            | Cmd::Listed { .. }
            | Cmd::UnkeyedHold { .. } => true,
            Cmd::ReconcileNow { .. }
            | Cmd::PublishOwn { .. }
            | Cmd::Settled { .. }
            | Cmd::RetireEnrollment { .. }
            | Cmd::DeadGenerations { .. }
            | Cmd::LetGo { .. }
            | Cmd::RestoreFromCustodian { .. }
            | Cmd::SetForeground { .. }
            | Cmd::EngineRoleVacated
            | Cmd::Shutdown { .. } => false,
        }
    }

    /// Whether this local command is a **background write** — one the
    /// runtime's own machinery sends with no surface waiting on its answer,
    /// which is therefore a source of the store-change notice like a pump
    /// run, moving the change generation at once when it changed an entry
    /// (`account-runtime.md` § Multi-instance concurrency → *A runtime's own
    /// pump is a source of the notice too*, part 2). Every other local
    /// command is a gesture: a surface sent it and repaints from its answer,
    /// so its write is never a source. The origin is named here, per
    /// command, by who calls the door — never inferred from what it writes.
    pub(crate) fn is_background_write(&self) -> bool {
        use crate::refused_change_rows::RefusedChangeWrite;
        match self {
            // The inbound sinks' record of a refusal and the inbox's adoption
            // of what it held; the dismiss is the Events page's own gesture.
            Cmd::WriteRefusedChanges { write, .. } => matches!(
                write,
                RefusedChangeWrite::Record(_) | RefusedChangeWrite::Merge(_)
            ),
            // The custody ceremony sink's capture of a received payload and
            // the drive pass's marks; a mint, accept or revoke from a page is
            // that page's gesture.
            Cmd::MergeCustody { background, .. } => *background,
            // The connect-time key mint (`MailSettingsMachine::
            // ensure_account_key`), which a calendar or card read left
            // unresolved for want of the key waits on; an enable, a rotation
            // or a settings write from a page is that page's gesture.
            Cmd::WriteMailState { background, .. } => *background,
            _ => false,
        }
    }

    /// The `GenerationTip`-sealed kind a door put writes — the local
    /// commands whose local write can need the first-need mint
    /// (`Cmd::is_local`, the door-put verdict).
    pub(crate) fn tip_sealed_kind(&self) -> Option<&'static str> {
        use fauna_protocol::merge_policy as mp;
        match self {
            Cmd::PutCustodianEndpoints { .. } => Some(mp::KIND_CUSTODIAN_ENDPOINTS),
            Cmd::PutCustodiesHeld { .. } => Some(mp::KIND_CUSTODIES_HELD),
            Cmd::PutShareEndpoints { .. }
            | Cmd::TombstoneShareEndpoints { .. }
            | Cmd::TombstoneShareEndpointsOfSet { .. } => Some(mp::KIND_SHARE_ENDPOINTS),
            Cmd::PutGroupHeldRoot { .. } => Some(mp::KIND_GROUP_MACHINERY_ROOT),
            Cmd::PutGroupReceptionKey { .. } => Some(mp::KIND_GROUP_RECEPTION_KEY),
            Cmd::WriteContactOverlay { .. } | Cmd::FoldContactOverlay { .. } => {
                Some(mp::KIND_CONTACT_OVERLAY)
            }
            Cmd::MergeGroupShares { .. } => Some(mp::KIND_GROUP_SHARE_CEREMONY),
            Cmd::MergeAtprotoIdentity { .. } => Some(mp::KIND_ATPROTO_IDENTITY),
            Cmd::MergeCustody { .. } => Some(mp::KIND_CUSTODY_CEREMONY),
            Cmd::ConfirmNostrNpub { .. } => Some(mp::KIND_NOSTR_CONFIRMATION),
            Cmd::WriteBackupDestinations { .. } | Cmd::MergeDestinationMarks { .. } => {
                Some(mp::KIND_BACKUP)
            }
            Cmd::WriteDns { .. } => Some(mp::KIND_DNS),
            Cmd::WriteMailImportSource { .. } => Some(mp::KIND_MAIL_IMPORT_SOURCE),
            Cmd::WriteKindManifest { .. } => Some(mp::KIND_KIND_MANIFEST),
            Cmd::PutAppCredential { .. } | Cmd::RevokeAppCredential { .. } => {
                Some(mp::KIND_ATPROTO)
            }
            Cmd::PutFollow { .. } | Cmd::Unfollow { .. } => Some(mp::KIND_FOLLOWS),
            Cmd::WriteMailState { .. }
            | Cmd::ClearMailRotation { .. }
            | Cmd::PutMailCredential { .. }
            | Cmd::MarkMailCredentialWrapped { .. }
            | Cmd::MarkMailCredentialTokenMinted { .. }
            | Cmd::RevokeMailCredential { .. }
            | Cmd::RetireMailGeneration { .. } => Some(mp::KIND_MAIL),
            Cmd::MergeSuccessionLedger { .. }
            | Cmd::RepointSuccessionLedger { .. }
            | Cmd::RaiseGrantMarks { .. } => Some(mp::KIND_SUCCESSION_LEDGER),
            Cmd::MergeSubscriptions { .. } | Cmd::SettlePendingRemoval { .. } => {
                Some(mp::KIND_SUBSCRIPTIONS)
            }
            Cmd::MergeDeploymentSeeds { .. } => Some(mp::KIND_DEPLOYMENT_SEEDS),
            Cmd::MergePeerAnchors { .. } => Some(mp::KIND_PEER_ANCHORS),
            Cmd::WriteRefusedChanges { .. } => Some(mp::KIND_REFUSED_SCHEDULING_CHANGES),
            Cmd::SetNestBlessed { .. } => Some(mp::KIND_BLESSED_NESTS),
            Cmd::PutPairingMark { .. } => Some(mp::KIND_PAIRING_MARK),
            Cmd::MergeFolderKeys { .. } | Cmd::SettleFolderRemoval { .. } => {
                Some(mp::KIND_FOLDER_KEYS)
            }
            _ => None,
        }
    }

    /// Answer a tip-sealed door put ([`Self::tip_sealed_kind`]) — or an
    /// awaited publish ([`Cmd::PublishOwn`]) — with `err`, unserved: the
    /// parked put's refusal at the tip wait's bound, the parked publish's at
    /// the same bound (`super::drive::drive_pass`). Every such command's
    /// reply carries a `Result`; any other command is a caller bug, logged
    /// and dropped (its caller sees the channel close).
    pub(crate) fn refuse(self, err: anyhow::Error) {
        match self {
            // The publish's reply is a string: the handle's `publish_own`
            // re-wraps it, and the mail seam's `StoreError::Save` of that
            // text is the not-ready class `is_not_ready` recognises.
            Cmd::PublishOwn { reply, .. } => {
                drop(reply.send(Err(OwnRowsOwed::plain(format!("{err:#}")))));
            }
            Cmd::PutCustodianEndpoints { reply, .. } => drop(reply.send(Err(err))),
            Cmd::PutCustodiesHeld { reply, .. } => drop(reply.send(Err(err))),
            Cmd::PutShareEndpoints { reply, .. } => drop(reply.send(Err(err))),
            Cmd::TombstoneShareEndpoints { reply, .. } => drop(reply.send(Err(err))),
            Cmd::TombstoneShareEndpointsOfSet { reply, .. } => drop(reply.send(Err(err))),
            Cmd::PutGroupHeldRoot { reply, .. } => drop(reply.send(Err(err))),
            Cmd::PutGroupReceptionKey { reply, .. } => drop(reply.send(Err(err))),
            Cmd::WriteContactOverlay { reply, .. } => drop(reply.send(Err(err))),
            Cmd::FoldContactOverlay { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergeGroupShares { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergeAtprotoIdentity { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergeCustody { reply, .. } => drop(reply.send(Err(err))),
            Cmd::ConfirmNostrNpub { reply, .. } => drop(reply.send(Err(err))),
            Cmd::WriteBackupDestinations { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergeDestinationMarks { reply, .. } => drop(reply.send(Err(err))),
            Cmd::WriteDns { reply, .. } => drop(reply.send(Err(err))),
            Cmd::WriteMailImportSource { reply, .. } => drop(reply.send(Err(err))),
            Cmd::WriteKindManifest { reply, .. } => drop(reply.send(Err(err))),
            Cmd::PutAppCredential { reply, .. } => drop(reply.send(Err(err))),
            Cmd::RevokeAppCredential { reply, .. } => drop(reply.send(Err(err))),
            Cmd::PutFollow { reply, .. } => drop(reply.send(Err(err))),
            Cmd::Unfollow { reply, .. } => drop(reply.send(Err(err))),
            Cmd::WriteMailState { reply, .. } => drop(reply.send(Err(err))),
            Cmd::ClearMailRotation { reply, .. } => drop(reply.send(Err(err))),
            Cmd::PutMailCredential { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MarkMailCredentialWrapped { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MarkMailCredentialTokenMinted { reply, .. } => drop(reply.send(Err(err))),
            Cmd::RevokeMailCredential { reply, .. } => drop(reply.send(Err(err))),
            Cmd::RetireMailGeneration { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergeSuccessionLedger { reply, .. } => drop(reply.send(Err(err))),
            Cmd::RepointSuccessionLedger { reply, .. } => drop(reply.send(Err(err))),
            Cmd::RaiseGrantMarks { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergeSubscriptions { reply, .. } => drop(reply.send(Err(err))),
            Cmd::SettlePendingRemoval { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergeDeploymentSeeds { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergePeerAnchors { reply, .. } => drop(reply.send(Err(err))),
            Cmd::WriteRefusedChanges { reply, .. } => drop(reply.send(Err(err))),
            Cmd::SetNestBlessed { reply, .. } => drop(reply.send(Err(err))),
            Cmd::PutPairingMark { reply, .. } => drop(reply.send(Err(err))),
            Cmd::MergeFolderKeys { reply, .. } => drop(reply.send(Err(err))),
            Cmd::SettleFolderRemoval { reply, .. } => drop(reply.send(Err(err))),
            other => {
                debug_assert!(false, "refuse: not a tip-sealed put");
                tracing::error!(
                    "account runtime: refuse called on a {} command — dropped",
                    if other.is_local() {
                        "local"
                    } else {
                        "pass-bound"
                    }
                );
            }
        }
    }
}

/// Full pump-pass cycle counters — the account plane's twin of the
/// conversations receive-cycle observable (e2e convention 14: a poke plus
/// completion counters, never a cadence wait; the wire contract is
/// `fauna_e2e_agent::ACCOUNT_PUMP_CYCLES_KEY`). `started` bumps as a pass
/// begins and `completed` as it resolves — a panic-contained pass completes
/// too — and EVERY edge counts (prologue, nudge, ticker, reconcile-now), so
/// a baseline read + [`AccountStoreHandle::reconcile_now`] + a later
/// `completed` is a latency-independent "the pump has provably run" barrier.
/// Two counters on purpose: a bare completion count cannot tell "a pass that
/// began after my trigger finished" from "a pass already in flight finished"
/// (the receive-cycle key's pigeonhole note owns the argument).
/// It also carries **the role those counters are counted under**, because
/// without it they are not interpretable. A non-holder runs no pass (§ the
/// module docs' election paragraph), so its counters sit frozen — at `(0, 0)`
/// if it never held the role — which is indistinguishable from *no runtime at
/// all* and from *elected, no pass yet* to anyone reading the numbers alone.
/// A consumer that asserted "a poked pass completes" without the role was
/// therefore asserting an election outcome nothing guarantees; measured
/// 2026-08-18, one end-to-end run, same code: one app instance reached
/// `(4, 3)` while two others sat frozen at `(0, 0)`, purely because a
/// co-located process held the lock (the account charter's § Implementation
/// status today → records the measurement).
#[derive(Debug, Default)]
pub struct PumpCycles {
    started: std::sync::atomic::AtomicU64,
    completed: std::sync::atomic::AtomicU64,
    holder: std::sync::atomic::AtomicBool,
    /// The same role as a watch, moved beside [`Self::holder`] at every
    /// [`Self::set_holder`] that changes it — what
    /// [`AccountStoreHandle::subscribe_engine_role`] hands out, so a host can
    /// react to the role's edges (the yield's nudge to the agent,
    /// `account-runtime.md` § Multi-instance concurrency → *The agent holds
    /// the role when present*, part 4) without polling the atomic. Its last
    /// sender drops once the driver has exited and the runtime's last handle
    /// is gone, which ends every watcher.
    role: watch::Sender<bool>,
    /// How many times this runtime owed the engine holder beside it a pass:
    /// a seed pass recovered a generation key from escrow — keys that open
    /// nothing until that holder's next full reconcile re-presents the rows
    /// — or a removal wrote a `Removed` row, which severs nothing until that
    /// holder's withdrawal snapshot re-derives (`account-sync-plane.md`
    /// § The admission seam → *Validity and severance*). What
    /// [`AccountStoreHandle::subscribe_holder_pass_owed`] hands out, so the
    /// host asks the holder for that pass now rather than at its backstop
    /// tick (`account-runtime.md` § Multi-instance concurrency → *The
    /// seed-leg role*, part 4, *Escrow recovery*).
    holder_pass_owed: watch::Sender<u64>,
    /// Woken at every [`Self::end`] — what
    /// [`AccountStoreHandle::pass_completed_after`] waits on.
    ended: tokio::sync::Notify,
    /// The change generation — NOT a pass counter, though it sits beside
    /// them: moved once at the end of every run of the pump (a full pass, a
    /// nudge's walk, a publish step, a seed pass) that changed an entry a
    /// read can answer — and once at every background write
    /// ([`Cmd::is_background_write`]) that changed one, wherever it is
    /// served — and by nothing else. A gesture's own write served inside
    /// the run is not counted, a run that changed only bookkeeping moves
    /// nothing, and a non-holder (which runs no pass) moves it only by the
    /// publish and seed runs it does run and its background writes — its
    /// notice is otherwise the `data_version` floor (`account-runtime.md`
    /// § Multi-instance concurrency → *A runtime's own pump is a source of
    /// the notice too*, parts 1–3). Measured in `drive::drive_pass` and
    /// `drive::serve_counted`.
    generation: std::sync::atomic::AtomicU64,
    /// Woken at every move of [`Self::generation`] — what
    /// [`AccountStoreHandle::changed_after`] waits on.
    changed: tokio::sync::Notify,
    /// The road's last delivery in this runtime — every keeper's
    /// [`crate::owed_delivery::OwedNestsPass`] from the latest pass that ran
    /// the deliverer, or `None` while none has (a seedless runtime, or one
    /// that does not hold the seed-leg role). What Settings reads for "what
    /// this device's last delivery found" (`succession-linked-nests.md`
    /// § The road → *What the dial does with an entry it cannot land*, *the
    /// user ends what the runtime cannot*); never on the wire.
    owed_nests: std::sync::Mutex<Option<Vec<crate::owed_delivery::OwedNestsPass>>>,
}

impl PumpCycles {
    /// `(started, completed)` — monotone, relaxed (counters, not fences).
    pub fn read(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.started.load(Relaxed), self.completed.load(Relaxed))
    }
    /// Whether this runtime currently holds the engine-singleton role — the
    /// half that makes [`read`](Self::read) interpretable.
    ///
    /// Published at every transition the worker makes (the election at
    /// assembly, and both re-try wins), so a reader sees the role the next
    /// pass would run under. Starts `false`: before the readiness barrier
    /// settles the election, "not the holder" is the honest answer and the
    /// fail-safe one — a caller waiting on a pass would rather wait than be
    /// told a pass is coming that never will.
    pub fn is_holder(&self) -> bool {
        self.holder.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// Publish the role. Called by the worker at each transition: an election
    /// won, and — the one un-holding — a seed-holding holder's yield to the
    /// sync agent (`account-runtime.md` § Multi-instance concurrency → *The
    /// agent holds the role when present*, part 3), published after its legs
    /// came down and its lock was released. Any other release is the process
    /// exiting, which takes this struct with it.
    pub(crate) fn set_holder(&self, held: bool) {
        self.holder
            .store(held, std::sync::atomic::Ordering::Relaxed);
        // Moves only on a change, so a watcher sees edges, never re-statements
        // (the start publishes `false` onto a `false` role when it lost).
        self.role.send_if_modified(|role| {
            let changed = *role != held;
            *role = held;
            changed
        });
    }
    /// A watch of the role [`Self::is_holder`] reads — current value seen.
    pub fn subscribe_role(&self) -> watch::Receiver<bool> {
        self.role.subscribe()
    }
    /// This runtime did something the engine holder beside it acts on only
    /// at its next pass — a seed pass keyed a generation it must re-present,
    /// or a removal wrote a `Removed` row its withdrawal snapshot must
    /// re-derive ([`Self::holder_pass_owed`]).
    pub(crate) fn owe_holder_pass(&self) {
        self.holder_pass_owed.send_modify(|owed| *owed += 1);
    }
    /// A watch of the owed-pass count — current value seen.
    pub fn subscribe_holder_pass_owed(&self) -> watch::Receiver<u64> {
        self.holder_pass_owed.subscribe()
    }
    /// Record a pass's owed-nest deliveries, when it ran the deliverer at
    /// all: a pass that delivered nothing keeps the previous reading, since
    /// only a pass holding the seed-leg role delivers.
    pub(crate) fn record_owed_nests(&self, passes: &[crate::owed_delivery::OwedNestsPass]) {
        if passes.is_empty() {
            return;
        }
        *self
            .owed_nests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(passes.to_vec());
    }
    /// The last recorded deliveries ([`Self::record_owed_nests`]).
    pub fn last_owed_nests(&self) -> Option<Vec<crate::owed_delivery::OwedNestsPass>> {
        self.owed_nests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    pub(crate) fn begin(&self) {
        self.started
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    pub(crate) fn end(&self) {
        self.completed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.ended.notify_waiters();
    }
    /// The change generation — monotone, relaxed.
    pub fn change_generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// A run of the pump — or a background write — changed an entry a read
    /// can answer.
    pub(crate) fn changed(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.changed.notify_waiters();
    }
    /// Wait until the change generation is past `after`; the generation then.
    pub(crate) async fn changed_after(&self, after: u64) -> u64 {
        loop {
            // Registered before the read, as in `completed_after`.
            let changed = self.changed.notified();
            let generation = self.change_generation();
            if generation > after {
                return generation;
            }
            changed.await;
        }
    }
    /// Wait until more than `after` passes have completed; the count then.
    pub(crate) async fn completed_after(&self, after: u64) -> u64 {
        loop {
            // Registered before the read, so an `end` between the two is not
            // lost: `notify_waiters` wakes every `Notified` already created.
            let ended = self.ended.notified();
            let (_, completed) = self.read();
            if completed > after {
                return completed;
            }
            ended.await;
        }
    }
}

/// Why an awaited publish ([`Cmd::PublishOwn`]) left a row of its kind owed:
/// the refusal's text, and whether the fleet publish stopped at a row the
/// nest refused for its coordinate ([`super::PumpReport::fleet_coordinate_refused`]),
/// which the handle settles by the walk's verdict before it answers
/// (refinement 11 → *a refused row's relay residue*).
#[derive(Debug)]
pub(crate) struct OwnRowsOwed {
    pub(crate) text: String,
    pub(crate) coordinate_refused: bool,
}

impl OwnRowsOwed {
    pub(crate) fn plain(text: String) -> Self {
        Self {
            text,
            coordinate_refused: false,
        }
    }
}

/// The engine-role holder walking the fleet scope on a non-holder's behalf —
/// the reach [`AccountStoreHandle::walk_fleet`] hands an awaited walk to when
/// another process on this device holds the role (`account-runtime.md`
/// § Multi-instance concurrency → *A non-holder's awaited fleet walk reaches
/// the holder*). Awaited by contract, unlike the holder nudge: `Ok` only once
/// the holder's walk landed, an `Err` naming why it did not (no holder seated,
/// none answering within its bound, the holder's own walk failed).
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
pub trait HolderWalk: Send + Sync {
    async fn walk_fleet_for_non_holder(&self) -> std::result::Result<(), String>;
}

/// Where a runtime's [`HolderWalk`] rests — seated by the host after start
/// ([`AccountStoreHandle::seat_holder_walk`]), shared by every clone of the
/// handle. The desktop hosts seat the process's one engine-holder slot
/// (`fauna_client_account_runtime`'s `EngineHolderNudgeSlot::seat()`, which
/// reads the agent provisioner published into it later and reads absent once
/// it is gone), so the reach follows the slot without a re-seat; web and the
/// phones seat nothing — the app is the holder there.
#[derive(Clone, Default)]
pub struct HolderWalkSeat(Arc<std::sync::Mutex<Option<Arc<dyn HolderWalk>>>>);

impl std::fmt::Debug for HolderWalkSeat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HolderWalkSeat")
            .field("seated", &self.current().is_some())
            .finish()
    }
}

impl HolderWalkSeat {
    fn current(&self) -> Option<Arc<dyn HolderWalk>> {
        self.0.lock().ok()?.clone()
    }
}

/// What a second connection to this runtime's store needs — the store dir,
/// the replica seal key, the account and the CURRENT writer: the share
/// plane's group feed opens its serve store from these
/// (`docs/goal/behavior/group-set.md` § decision 6, the feed on the share
/// serve set), the store's multi-connection posture. Only the native host
/// knows them; it seats them at every assembly ([`ServeStoreSeat::seat`]),
/// so a writer the succession probe rotated is the one a reader finds next.
#[derive(Clone)]
pub struct ServeStoreFacts {
    /// The per-actor store dir.
    pub store_dir: std::path::PathBuf,
    /// The replica seal key — `None` on an unsealed (test) store.
    pub seal_key: Option<fauna_core::crypto::ReplicaSealKey>,
    /// The account the store belongs to, hex.
    pub actor_id_hex: String,
    /// The writer the store is stamped with at this assembly.
    pub writer: fauna_account_store::types::WriterId,
}

impl std::fmt::Debug for ServeStoreFacts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The seal key never reaches a log.
        f.debug_struct("ServeStoreFacts")
            .field("store_dir", &self.store_dir)
            .field("sealed", &self.seal_key.is_some())
            .field("actor_id_hex", &self.actor_id_hex)
            .finish_non_exhaustive()
    }
}

/// Where a runtime's [`ServeStoreFacts`] rest — seated by the native host at
/// every assembly, shared by the driver and every clone of the handle; empty
/// on a host that seats none (web: no second connection exists there).
///
/// It also holds the [`SecondConnection`]s opened FROM those facts by a
/// consumer outside the runtime (the share plane's group feed): the runtime's
/// own shutdown cannot wait for them — their consumer closes them, and learns
/// of the shutdown only from [`AccountStoreHandle::closed`] — so the shared
/// stop releases and awaits them after the shutdown
/// ([`AccountStoreHandle::release_second_connections`]).
#[derive(Clone, Default)]
pub struct ServeStoreSeat {
    facts: Arc<std::sync::Mutex<Option<ServeStoreFacts>>>,
    opened: Arc<std::sync::Mutex<Vec<SecondConnection>>>,
}

impl std::fmt::Debug for ServeStoreSeat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServeStoreSeat")
            .field("seated", &self.current().is_some())
            .finish()
    }
}

impl ServeStoreSeat {
    /// Seat this assembly's facts, replacing an earlier assembly's.
    pub fn seat(&self, facts: ServeStoreFacts) {
        if let Ok(mut seat) = self.facts.lock() {
            *seat = Some(facts);
        }
    }

    fn current(&self) -> Option<ServeStoreFacts> {
        self.facts.lock().ok()?.clone()
    }
}

/// The future a [`SecondConnection`]'s close is awaited through.
pub type SecondConnectionClose =
    std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'static>>;

/// A second connection to this runtime's store, opened from its
/// [`ServeStoreFacts`] by a consumer OUTSIDE the runtime — the share plane's
/// group feed (`group-set.md` § decision 6) — and registered with
/// [`AccountStoreHandle::register_second_connection`] so a sign-out's erase
/// never meets it open (`account-scoping.md` § Erasure follows scope, *The
/// stop's receipt covers the runtime's SECOND connections too*).
///
/// Three halves, each a closure so this crate names no serving type:
/// `release` lets go of the consumer's handle on the connection (the
/// consumer's other holders may outlive the stop); `is_closed` says whether
/// the connection is closed already (a registration a re-wire replaced is
/// pruned by it); `close` makes a future that resolves once it is closed —
/// a factory, because two stops of one runtime both wait.
pub struct SecondConnection {
    what: &'static str,
    release: Option<Box<dyn FnOnce() + Send>>,
    is_closed: Box<dyn Fn() -> bool + Send>,
    close: Box<dyn Fn() -> SecondConnectionClose + Send>,
}

impl SecondConnection {
    /// A registration named `what` in the stop's elapse warning.
    pub fn new(
        what: &'static str,
        release: impl FnOnce() + Send + 'static,
        is_closed: impl Fn() -> bool + Send + 'static,
        close: impl Fn() -> SecondConnectionClose + Send + 'static,
    ) -> Self {
        Self {
            what,
            release: Some(Box::new(release)),
            is_closed: Box::new(is_closed),
            close: Box::new(close),
        }
    }

    /// What the stop's elapse warning names this connection by.
    pub fn what(&self) -> &'static str {
        self.what
    }

    /// Let go of the consumer's handle on the connection; a second call does
    /// nothing.
    pub fn release(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }

    /// Whether the connection is closed already.
    pub fn is_closed(&self) -> bool {
        (self.is_closed)()
    }

    /// A future that resolves once the connection is closed.
    pub fn close(&self) -> SecondConnectionClose {
        (self.close)()
    }
}

/// The `Send + Clone` face of the runtime. All store access crosses this
/// handle; dropping every clone shuts the store thread down (the plain-quit
/// teardown), and [`Self::shutdown`] does it deterministically (sign-out).
#[derive(Clone, Debug)]
pub struct AccountStoreHandle {
    pub(super) cmd: mpsc::Sender<Cmd>,
    pub(super) nudge: mpsc::Sender<String>,
    pub(super) cycles: Arc<PumpCycles>,
    /// This process's first listings — what the first-listing gate
    /// ([`super::handle_source::first_listing_gate`]) waits on. Shared with
    /// the driver, whose bound planes record into it.
    pub(super) first_listings: Arc<crate::account_state_plane::FirstListings>,
    /// When a sign-out was first requested, as wall-clock milliseconds
    /// (`super::now_ms`) — the claim that cuts the pass in flight
    /// (`SIGN_OUT_PASS_GRACE`). Beside the command channel rather than on it,
    /// because the loop reads commands only between passes.
    pub(super) sign_out: Arc<watch::Sender<Option<u64>>>,
    /// Bumped on every [`Self::set_p2p_participation`] — the wake the share
    /// driver selects on beside its tick, so the seat drops within the pass
    /// the toggle triggers rather than a whole cadence later. A counter, not
    /// the value: the row itself is read back through the store thread.
    pub(super) p2p_participation_changed: Arc<watch::Sender<u64>>,
    /// Whether this machine's store principal has its grant on the nest —
    /// the store principal's connect gate
    /// ([`Self::subscribe_grant_registered`]). Set by the driver, shared with
    /// it, and never set back to `false`.
    pub(super) grant_registered: Arc<watch::Sender<bool>>,
    /// Who the succession-ledger seam reads and writes as — this runtime's
    /// account and its attested predecessors, both settled once in
    /// [`super::DriverConfig`] — carried so no host passes identity per call
    /// (`impl SuccessionLedgerStore for AccountStoreHandle`). `None` when the
    /// host's actor id did not decode; the seam then refuses every call.
    pub(super) ledger_identity: Option<Arc<LedgerIdentity>>,
    /// The holder reach [`Self::walk_fleet`] hands a non-holder's walk to —
    /// empty until the host seats one ([`Self::seat_holder_walk`]).
    pub(super) holder_walk: HolderWalkSeat,
    /// The facts a second store connection opens from — seated by the
    /// native host at every assembly ([`Self::serve_store_facts`]).
    pub(super) serve_store: ServeStoreSeat,
    /// Whether the app host is in the foreground — shared with the driver,
    /// whose host hands it to each assembly's legs
    /// ([`Self::set_foreground`]).
    pub(super) foreground: crate::host_legs::ForegroundSeat,
}

/// The identity half of the succession-ledger seam: the account this runtime
/// serves and the predecessors it holds keys for (`AccountRegistry`'s
/// attested set) — the READ fold's seed and the door's signer set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerIdentity {
    /// This runtime's own account identity.
    pub self_actor: fauna_core::identity::ActorId,
    /// The attested succeeded-from identities.
    pub attested: Vec<fauna_core::identity::ActorId>,
}

/// The v1 authority seam for a group-scope ceremony
/// (`docs/goal/behavior/p2p.md` § Offline share initiation): this machine's
/// device principal signing key together with the `DeviceAuthorization`
/// carriage that proves the account root authorized it.
///
/// The two travel as ONE value because they are only meaningful together —
/// the carriage names the very key it is paired with, and splitting them
/// across two reads is what would let a rotation slip a stale witness under a
/// fresh key. Obtained from
/// [`AccountStoreHandle::group_ceremony_authority`].
pub struct GroupCeremonyAuthority {
    /// The device principal's signing key (the machine's writer key).
    pub device_key: SigningKey,
    /// The canonical encoding of the root-signed `DeviceAuthorization`
    /// carriage, ready to hand to `build_group_deliver`.
    pub device_authorization: Vec<u8>,
}

/// Channel-closed / thread-gone error text, shared by every handle call.
pub const RUNTIME_GONE: &str = "account runtime is shut down";

/// The `account_pump_cycles` e2e state key's body
/// (`fauna_e2e_agent::ACCOUNT_PUMP_CYCLES_KEY`), for an app's runtime or its
/// absence — one shape for every hosting app, native and web, so the
/// cross-app contract cannot grow two spellings:
///
/// * **`runtime: false`** — the app has the leg but no assembled runtime: still
///   assembling, or the assembly failed (it is best-effort by design).
///   Counters are `0`.
/// * **`runtime: true, holder: false`** — assembled, but another co-located
///   process (a sync agent, another tab) holds the engine-singleton role. This
///   runtime **runs no pass**, so its counters are frozen *correctly* and a
///   caller must not wait on them.
/// * **`runtime: true, holder: true`** — assembled and pumping. Only here does
///   "poke, then await a completed pass" mean anything.
///
/// The key being absent is convention 11's refusal — an app with no
/// account-store leg at all — never this with zeros. A plain atomic read on
/// both halves: legal on a state-provider path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct PumpCyclesView {
    pub started: u64,
    pub completed: u64,
    pub runtime: bool,
    pub holder: bool,
}

impl PumpCyclesView {
    /// Read `handle`'s counters and role, or the no-runtime shape.
    pub fn of(handle: Option<&AccountStoreHandle>) -> Self {
        let (started, completed) = handle.map(|h| h.pump_cycles()).unwrap_or((0, 0));
        Self {
            started,
            completed,
            runtime: handle.is_some(),
            holder: handle.is_some_and(|h| h.is_engine_holder()),
        }
    }
}

impl AccountStoreHandle {
    /// This runtime's pump-pass cycle counters, `(started, completed)` — a
    /// plain atomic read, never a channel round trip, so a state provider
    /// may call it on its serialization path (convention 11 corollary).
    pub fn pump_cycles(&self) -> (u64, u64) {
        self.cycles.read()
    }

    /// What this runtime's last delivery of the owed nests found, per keeping
    /// nest — `None` while this runtime has delivered nothing (it holds no
    /// seed, or another runtime on the machine holds the seed-leg role). A
    /// plain lock read, safe on a state path.
    pub fn last_owed_nests(&self) -> Option<Vec<crate::owed_delivery::OwedNestsPass>> {
        self.cycles.last_owed_nests()
    }

    /// Whether this runtime holds the engine-singleton role — i.e.
    /// whether it is the process that pumps this store, or one of the plain
    /// reader/writers beside it.
    ///
    /// **Read this whenever you read [`pump_cycles`](Self::pump_cycles).** A
    /// non-holder runs no pass, so its counters are frozen by design and mean
    /// nothing on their own; [`PumpCycles`] owns the full argument. Same
    /// contract otherwise — a plain atomic read, safe on a state-provider
    /// serialization path (convention 11 corollary).
    pub fn is_engine_holder(&self) -> bool {
        self.cycles.is_holder()
    }

    /// [`Self::is_engine_holder`] as a watch, moved on every role edge the
    /// driver makes — the election at start, a tick or `reconcile_now`
    /// acquire, and a seed-holding holder's yield to its agent. The current
    /// role counts as seen. The watch closes once the driver has exited and
    /// the runtime's last handle is gone. Hold the receiver, not a handle: a watcher that kept a handle
    /// would keep the store open past the host's plain-quit teardown.
    pub fn subscribe_engine_role(&self) -> watch::Receiver<bool> {
        self.cycles.subscribe_role()
    }

    /// Moves each time this runtime owes the engine holder beside it a pass —
    /// its seed pass recovered a generation key from escrow (the rows it
    /// opens wait for that holder's next full reconcile), or a removal wrote
    /// a `Removed` row (it severs at that holder's next snapshot refresh) —
    /// which the host asks for now
    /// (`fauna_client_account_runtime::holder_yield`). The current count
    /// counts as seen; the watch closes as [`Self::subscribe_engine_role`]'s
    /// does, and the same advice holds: keep the receiver, not a handle.
    pub fn subscribe_holder_pass_owed(&self) -> watch::Receiver<u64> {
        self.cycles.subscribe_holder_pass_owed()
    }

    /// Which device principals hold the generation key at this store's
    /// resolved tip — the keyless-posture badge's derivation
    /// (`ui/devices.md` § Custody facet piece 1: posture is bundle key
    /// reach, derived, never stored or asked). `Ok(None)` = no tip resolves
    /// for this observer — the caller renders NOTHING (a "holds no keys"
    /// badge must never rest on an unresolved world). A local read.
    pub async fn keyed_principals(&self) -> Result<Option<std::collections::BTreeSet<[u8; 32]>>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::KeyedPrincipals { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// **Which `sync_devices` row this machine actually enrolled on** — the
    /// This-device badge's read door (`devices.md` § This-device marker).
    ///
    /// The badge marks the row the app **enrolled on**, which is not always
    /// the `device_id` the app holds in its own local store: where a
    /// co-located sync agent provisioned by a *different* app advertises its
    /// own id, decision 2 converges the enrollment onto that agent's row
    /// (`sync-agent.md` § Credential model → the RULED 2026-08-15
    /// block), and the app's own id then names no row at all. This reports the
    /// registration latch's row half — a fact about the past, not a
    /// re-derivation — so the page never has to guess.
    ///
    /// `None` = nothing is enrolled for this actor: before the ceremony's nest
    /// legs have first succeeded, and again after a re-mint whose fresh grant
    /// encoding no longer matches the stored latch. Callers pair it with the
    /// app's own id through `fauna_devices_machine::this_device_row`, which
    /// owns the rule — the fallback is the correct answer for decision 2's
    /// cases 1 and 3, not a degraded guess. A local read; never a network call
    /// and never IPC.
    pub async fn enrolled_device_row(&self) -> Result<Option<String>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::EnrolledDeviceRow { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// The nest's **standing refusal** of this machine's enrollment, if one
    /// is recorded ([`PrincipalSlot::enrollment_refusal`]) — what the Devices
    /// page paints on `error-message` (`ui/devices.md` § Errors & edge
    /// cases), with [`EnrollmentRefusal::notice`] as the sentence. A fresh
    /// read off the shared credential slot on every call, so a refusal met by
    /// the co-located agent's pump (the usual holder on a desktop) reaches an
    /// app that runs no pass of its own. `None` = nothing refused, or a later
    /// register succeeded. A local read; never a network call and never IPC.
    pub async fn enrollment_refusal(&self) -> Result<Option<EnrollmentRefusal>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::EnrollmentRefusal { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// The store medium's cross-connection change counter — the
    /// notification floor (charter § Multi-instance concurrency, T9
    /// *poll-with-poke*). Moves iff **another** process/connection committed
    /// to this store — a runtime's own writes (its pump included: one
    /// backend connection per runtime) never move its own reading, so a
    /// single-instance deployment polls this forever and never fires. An
    /// app's refresh cadence compares readings and re-reads its projections
    /// on change; `None` = this medium has no counter (web — its poke is the
    /// only notice). A local read — never a network call.
    pub async fn data_version(&self) -> Result<Option<u64>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::DataVersion { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The merged local entry for a preference `kind` (its single
    /// [`fauna_protocol::merge_policy::PREFERENCE_KEY`] item), or `None`
    /// when nothing local exists yet. A local read — never a network call.
    pub async fn get_preference(&self, kind: impl Into<String>) -> Result<Option<StateEntry>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::GetPreference {
                kind: kind.into(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Every live local entry of `kind` (one per logical key). Local read.
    pub async fn states_of_kind(&self, kind: impl Into<String>) -> Result<Vec<StateEntry>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::StatesOfKind {
                kind: kind.into(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Who holds this account's generation-key escrow — every distinct
    /// `holder_id` with a recorded `fauna.state.escrow-receipt` row, sorted.
    /// The Nests page's escrow-holder role badge reads this
    /// (`participants.md` § The participant model → Roles): derived from the
    /// receipts the holder stamped, never asserted by the nest itself. One
    /// derivation for every app hosting the account runtime (tui and linux
    /// natively, the UniFFI apps through `fauna-ffi`). A local read.
    pub async fn escrow_holders(&self) -> Result<Vec<[u8; 32]>> {
        let entries = self
            .states_of_kind(fauna_protocol::merge_policy::KIND_ESCROW_RECEIPT)
            .await?;
        Ok(escrow_holders_of(&entries))
    }

    /// The local write for an admitted preference kind
    /// (`preference_put::put_preference_local`): the plane row is durable
    /// and stamped when this answers, and it answers **inside** a pass in
    /// flight rather than behind it (a local command — `Cmd::is_local`).
    /// The network leg — the ordered own publish — is the runtime's publish
    /// step, armed by this write and run as soon as no pass is in flight
    /// (`account-client-lifecycle.md` § The client-side lifecycle, the pump
    /// bullet → wake source (4)); a publish that fails leaves an unpublished
    /// row the next pass replays, and is never this call's answer. An `Err` here is a local refusal (an unadmitted kind, a value
    /// that does not decode, a rotated writer — retry after the reassembly).
    pub async fn put_preference(
        &self,
        kind: impl Into<String>,
        value: Vec<u8>,
    ) -> Result<LwwStamp> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutPreference {
                kind: kind.into(),
                value,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's muted words and hidden report subjects
    /// (`fauna.state.moderation`) — the fold of its live rows, each family
    /// oldest-stamp first. A local read; `moderation_rows` owns the
    /// mechanics. The first-listing gate is the caller's
    /// (`preference_surfaces` waits for it before every read).
    pub async fn moderation(&self) -> Result<fauna_core::data::ModerationConfig> {
        crate::moderation_rows::moderation_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_MODERATION)
                .await?,
        )
    }

    /// Write the moderation rows `changes` names, in order — per-row
    /// latest-wins puts and stamped tombstones on the delegable plane, each
    /// skipped when the store already matches (`moderation_rows` owns the
    /// mechanics; `ModerationConfig::changes_to` computes them). Whether
    /// anything was written. Local, like [`Self::put_preference`]: the
    /// publish step ships the rows.
    pub async fn write_moderation(
        &self,
        changes: Vec<fauna_core::moderation_rows::ModerationChange>,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WriteModeration { changes, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Add a content scope to the pump's walk set (the class-1 feed walk —
    /// `content_scope_plane`). The pilot registers none; the peer
    /// content-coordinate relay tranche is this surface's first consumer.
    pub async fn register_content_scope(&self, scope: ContentScope) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RegisterContentScope { scope, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// Enqueue a durable offline intent (`outbox::enqueue_intent`
    /// through the store thread). Durable before this returns: the intent
    /// survives a restart and no store operation can drop it. It drains on
    /// the next full pump pass; an online composer that wants it out *now*
    /// follows with [`Self::reconcile_now`]. Refuses any kind that is not
    /// `OfflineQueued` (the phase-0 boundary).
    pub async fn enqueue_intent(
        &self,
        kind: impl Into<String>,
        scope: impl Into<String>,
        payload: Vec<u8>,
        drainer: IntentDrainer,
    ) -> Result<[u8; 16]> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::EnqueueIntent {
                kind: kind.into(),
                scope: scope.into(),
                payload,
                drainer,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Append a retired identity's undrained intent to this outbox VERBATIM —
    /// its intent id, kind, scope, payload and drainer kept, the store
    /// assigning its own `channel_seq` — and, when `parked` names the
    /// predecessor row's stored reason, park it with that reason (the outbox
    /// carry, `crate::outbox_carry`; `succession-aftermath.md` § Re-key scope,
    /// the device-local outbox row). `false` = the intent id is already here
    /// (a re-run after a crash between the append and the predecessor's
    /// delete): nothing is written, the row is left as it stands. No
    /// `OfflineQueued` check: the predecessor's enqueue door made it.
    pub async fn carry_intent(
        &self,
        intent: fauna_account_store::types::NewOutboxIntent,
        parked: Option<String>,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::CarryIntent {
                intent,
                parked,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The account this runtime serves, when its actor id decoded — the
    /// identity the outbox carry runs for (`crate::outbox_carry`).
    pub fn account_actor(&self) -> Option<fauna_core::identity::ActorId> {
        self.ledger_identity.as_ref().map(|id| id.self_actor)
    }

    /// Drain this device's MLS plaintext intents through `sender` — the
    /// conversations engine's sealing send — per channel in compose order
    /// (`devices.md` § Offline compose; `outbox` module docs § What this
    /// drain refuses to touch, whose other half this is).
    ///
    /// Called only by a process hosting the account's conversations engine,
    /// on reconnect and at startup; the runtime's own pump never calls it, so
    /// the bearer-only sync agent never drains an MLS intent. The policy is
    /// the generic drain's, applied to the MLS rows: a scope with a parked
    /// intent holds everything behind it; [`MlsIntentOutcome::Park`](fauna_core::offline_intent::MlsIntentOutcome::Park) parks
    /// the intent and its channel's remainder; [`MlsIntentOutcome::Retry`](fauna_core::offline_intent::MlsIntentOutcome::Retry)
    /// counts an attempt and stops the pass (the next drain retries from
    /// there — pass cadence is the backoff).
    pub async fn drain_mls_outbox(
        &self,
        sender: &dyn fauna_core::offline_intent::MlsIntentSender,
    ) -> crate::outbox::DrainReport {
        self.drain_app_leg(IntentDrainer::Mls, MlsLeg(sender)).await
    }

    /// Drain this device's identity-bound intents through `sender` — the
    /// app's composer, which builds and signs each wire request from the
    /// stored inputs as the identity it holds NOW (`account-offline-mutation.md`
    /// § The offline-mutation contract → *Identity-bound intents compose
    /// at drain*), per scope in compose order.
    ///
    /// Called only by a process holding the identity seed — an app, in the
    /// one shared app loop beside the MLS drain
    /// (`AccountOutbox::drain_until_settled`); the runtime's own pump never
    /// calls it, so the bearer-only sync agent never drains one. The policy
    /// is the MLS drain's: a parked scope holds everything behind it,
    /// [`IdentityIntentOutcome::Park`] parks the intent and its scope's
    /// remainder under the nest's code, [`IdentityIntentOutcome::Retry`]
    /// counts an attempt and stops the pass.
    ///
    /// [`IdentityIntentOutcome::Park`]: fauna_core::offline_intent::IdentityIntentOutcome::Park
    /// [`IdentityIntentOutcome::Retry`]: fauna_core::offline_intent::IdentityIntentOutcome::Retry
    pub async fn drain_identity_outbox(
        &self,
        sender: &dyn fauna_core::offline_intent::IdentityIntentSender,
    ) -> crate::outbox::DrainReport {
        self.drain_app_leg(IntentDrainer::Identity, IdentityLeg(sender))
            .await
    }

    /// The app-only drains' one policy, over the rows of `drainer`: per-scope
    /// FIFO, a parked scope held, a park parking the scope's remainder, a
    /// retry stopping the pass.
    async fn drain_app_leg(
        &self,
        drainer: IntentDrainer,
        leg: impl AppLeg,
    ) -> crate::outbox::DrainReport {
        let label = drainer.as_str();
        let mut report = crate::outbox::DrainReport::default();
        let rows: Vec<_> = match self.outbox_rows().await {
            Ok(rows) => rows.into_iter().filter(|i| i.drainer == drainer).collect(),
            Err(e) => {
                report.errors.push(format!("{label} outbox list: {e:#}"));
                return report;
            }
        };
        let mut parked: std::collections::BTreeSet<String> = rows
            .iter()
            .filter(|i| i.status == IntentStatus::Failed)
            .map(|i| i.scope.clone())
            .collect();
        // Rows arrive (scope, channel_seq) ascending — scope-FIFO by iteration.
        for intent in &rows {
            if intent.status == IntentStatus::Failed {
                continue;
            }
            if parked.contains(&intent.scope) {
                report.held_behind_park += 1;
                continue;
            }
            match leg.send(intent).await {
                LegOutcome::Sent => {
                    match self
                        .settle_intent(intent.intent_id, IntentSettle::Ack)
                        .await
                    {
                        Ok(_) => report.drained += 1,
                        Err(e) => report.errors.push(format!("{label} outbox ack: {e:#}")),
                    }
                }
                LegOutcome::Park { code, why } => {
                    if let Err(e) = self
                        .settle_intent(intent.intent_id, IntentSettle::Park(code))
                        .await
                    {
                        report.errors.push(format!("{label} outbox park: {e:#}"));
                    }
                    parked.insert(intent.scope.clone());
                    report.newly_parked += 1;
                    report
                        .errors
                        .push(format!("{label} intent parked ({}): {why}", intent.scope));
                }
                LegOutcome::Retry(why) => {
                    if let Err(e) = self
                        .settle_intent(intent.intent_id, IntentSettle::Attempt)
                        .await
                    {
                        report
                            .errors
                            .push(format!("{label} outbox record attempt: {e:#}"));
                    }
                    report.retried += 1;
                    report.errors.push(format!(
                        "{label} outbox drain stopped ({}): {why}",
                        intent.scope
                    ));
                    break;
                }
            }
        }
        report
    }

    /// Every undrained outbox intent, `(scope, channel_seq)` ascending, with
    /// its status and, on a parked one, its stable `failure_reason` — the
    /// source of the unsent-changes read model (`account-offline-mutation.md`
    /// § The offline-mutation contract → *The unsent-changes surface*,
    /// point 4). A `Pending` row behind a `Failed` one of the same scope is
    /// *held*; one with no such row ahead of it is *waiting*.
    pub async fn outbox_rows(&self) -> Result<Vec<fauna_account_store::types::OutboxIntent>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::OutboxRows { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The user's retry of a parked intent: back to pending at its own place
    /// in its scope, so the next drain pass (either drainer's) sends it first
    /// and releases the scope's remainder behind it. `false` = no such parked
    /// intent (unknown, or already pending).
    pub async fn outbox_retry(&self, intent_id: [u8; 16]) -> Result<bool> {
        self.settle_intent(intent_id, IntentSettle::Retry).await
    }

    /// The user's discard of a parked intent — the one user-initiated
    /// deletion of a pending write, behind the surface's confirm. Deletes a
    /// parked intent only; the next drain pass lets its scope's next intent
    /// try. `false` = no such parked intent (unknown, or pending — which may
    /// be in flight and is never deleted).
    pub async fn outbox_discard(&self, intent_id: [u8; 16]) -> Result<bool> {
        self.settle_intent(intent_id, IntentSettle::Discard).await
    }

    /// The unsent-changes read model over [`Self::outbox_rows`]
    /// (`account-offline-mutation.md` § The offline-mutation contract →
    /// *The unsent-changes surface*, point 4): every undrained intent in
    /// scope order then compose order, its state derived exactly as the drain
    /// derives its hold ([`fauna_core::offline_intent::derive_unsent_states`])
    /// and its kind described in user words
    /// ([`fauna_protocol::offline_describe::describe_intent`]).
    pub async fn unsent_changes(&self) -> Result<Vec<fauna_core::offline_intent::UnsentChange>> {
        Ok(unsent_changes_of(&self.outbox_rows().await?))
    }

    /// Start one full pump pass now, fire-and-forget — the drain of a scope a
    /// retry or discard just released ([`Self::outbox_retry`],
    /// [`Self::outbox_discard`]), so the user's gesture is sent without
    /// waiting for the backstop ticker. A wake that cannot be queued (the
    /// command channel full, the runtime gone) is dropped: the next pass
    /// drains it. Callable from sync code; it never awaits.
    pub fn wake_outbox_drain(&self) {
        wake_chain_carry(&self.cmd);
    }

    async fn settle_intent(&self, intent_id: [u8; 16], settle: IntentSettle) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::SettleIntent {
                intent_id,
                settle,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Feed the transport facts for THIS device's
    /// `fauna.state.device-endpoints` entry — the bound listener's addresses
    /// and the relay URL the nest advertises
    /// (`NestInfoReply.iroh_relay_url`); observed wiring, never a user choice
    /// (`device_endpoints_writer` module docs own what publishes when).
    /// Takes effect on the next full pump pass — pair with
    /// [`Self::reconcile_now`] for an immediate publish.
    pub async fn set_endpoint_facts(&self, facts: EndpointFacts) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::SetEndpointFacts { facts, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// Write the owner-side `fauna.state.custodian-endpoints` registry row
    /// for one custody (ceremony step 3 — every fleet replica learns
    /// whom to serve and how to dial it). Through the fleet plane's REAL
    /// generation writer door on the store thread; a no-tip refusal surfaces as
    /// `Err` and the ceremony driver keeps the write owed
    /// (`custody_rows` owns the row mechanics).
    pub async fn put_custodian_endpoints(
        &self,
        value: fauna_core::custodian_endpoints::CustodianEndpoints,
    ) -> Result<u64> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutCustodianEndpoints { value, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Write the private contact overlay (`fauna.state.contact-overlay`) on
    /// the person `actor_id_hex` — the private section's Save
    /// (`contacts.md` § The private overlay). Only the registers `write`
    /// names are re-stamped; the read-modify-write runs whole on the store
    /// thread. A refusal at the writer door while no generation tip resolves
    /// surfaces as `Err` (the save error); a label-cap refusal as
    /// [`OverlayWriteOutcome::Refused`]
    /// (`contact_overlay_rows` owns the mechanics).
    ///
    /// **It crosses the read gate** ([`super::handle_source::read_gate`]):
    /// every register the write names is re-stamped now, from the store
    /// thread's read of the overlay, so on a replica that has never listed
    /// the fleet scope, or that holds rows under a generation it may still be
    /// keyed for (the unkeyed hold — the kind is tip-sealed), a note typed
    /// over the empty form would outrank the account's real one — the save
    /// is refused ([`super::handle_source::ScopeNotReady`]) and nothing is
    /// put.
    /// The `ContactsCache` projection's load ([`Self::contact_overlays`])
    /// stays ungated: it only renders what the store holds.
    ///
    /// [`OverlayWriteOutcome::Refused`]: crate::contact_overlay_rows::OverlayWriteOutcome::Refused
    pub async fn write_contact_overlay(
        &self,
        actor_id_hex: &str,
        write: crate::contact_overlay_rows::OverlayWrite,
    ) -> Result<crate::contact_overlay_rows::OverlayWriteOutcome> {
        super::handle_source::read_gate(self, fauna_protocol::merge_policy::KIND_CONTACT_OVERLAY)
            .await?;
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WriteContactOverlay {
                actor_id_hex: actor_id_hex.to_string(),
                write,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Fold the contact overlay on `predecessor_hex` forward onto its
    /// **witness-verified** successor `successor_hex` — the statement
    /// consumer's half of `contacts.md` § The private overlay → *When a
    /// person's identity succeeds* (`contact_overlay_rows::fold_contact_overlay`
    /// owns the mechanics). Trusts its caller: never hand it an unverified
    /// claim. Whether anything was written.
    pub async fn fold_contact_overlay(
        &self,
        predecessor_hex: &str,
        successor_hex: &str,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::FoldContactOverlay {
                predecessor_hex: predecessor_hex.to_string(),
                successor_hex: successor_hex.to_string(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Every non-empty contact overlay this store holds, keyed by actor id —
    /// the `ContactsCache` projection's load. A local read.
    pub async fn contact_overlays(
        &self,
    ) -> Result<std::collections::BTreeMap<String, fauna_core::contact_overlay::ContactOverlay>>
    {
        Ok(crate::contact_overlay_rows::overlays_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_CONTACT_OVERLAY)
                .await?,
        ))
    }

    /// This account's DNS management record (`fauna.state.dns`) — the default
    /// (no credentials, nothing managed) one when none is stored. A local
    /// read; `dns_rows` owns the mechanics.
    ///
    /// **It crosses the read gate** ([`super::handle_source::read_gate`]):
    /// the record is one whole-record latest-wins row and every write of it
    /// is a replace computed from this read, so on a replica that has never
    /// listed the fleet scope, or that holds rows under a generation it may
    /// still be keyed for (the unkeyed hold), the read is refused
    /// ([`super::handle_source::ScopeNotReady`]) rather than answering the
    /// default record as the account's.
    pub async fn dns(&self) -> Result<fauna_core::data::DnsConfig> {
        super::handle_source::read_gate(self, fauna_protocol::merge_policy::KIND_DNS).await?;
        crate::dns_rows::dns_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_DNS)
                .await?,
        )
    }

    /// Replace this account's DNS management record (`fauna.state.dns`) with
    /// `next` — whole-record latest-wins, stamped on the store thread.
    /// Whether anything was written (`false` when the stored record already
    /// equals `next`). A refusal at the writer door while no generation tip
    /// resolves surfaces as `Err` (`dns_rows` owns the mechanics).
    pub async fn write_dns(&self, next: fauna_core::data::DnsConfig) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WriteDns {
                next: Box::new(next),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The mail import's remembered source (`fauna.state.mail-import-source`)
    /// — `None` when nothing is remembered. A local read behind the
    /// first-listing gate, as [`Self::dns`]: a replica that has not listed
    /// the fleet scope yet — a fresh device, or this one relaunched over a
    /// fresh store — refuses rather than answering "nothing remembered" for
    /// a record the account holds.
    pub async fn mail_import_source(
        &self,
    ) -> Result<Option<fauna_core::mail_import_source::RememberedImportSource>> {
        super::handle_source::read_gate(
            self,
            fauna_protocol::merge_policy::KIND_MAIL_IMPORT_SOURCE,
        )
        .await?;
        Ok(crate::mail_import_source_rows::mail_import_source_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_MAIL_IMPORT_SOURCE)
                .await?,
        ))
    }

    /// Remember `next` as the mail import's source, or forget it (`None`) —
    /// whole-record latest-wins, stamped on the store thread. Whether anything
    /// was written (`mail_import_source_rows` owns the mechanics).
    pub async fn write_mail_import_source(
        &self,
        next: Option<fauna_core::mail_import_source::RememberedImportSource>,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WriteMailImportSource {
                next: next.map(Box::new),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Publish the consent's verified kind manifest as the account's
    /// `fauna.state.kind-manifest` row for `client_id`, stamped on the store
    /// thread — step (1) of the consent-time mint (`third-party-kinds.md`
    /// § The record doors; `kind_manifest_rows` owns the mechanics). A
    /// refusal at the writer door while no generation tip resolves surfaces
    /// as `Err`.
    pub async fn write_kind_manifest(
        &self,
        client_id: &str,
        manifest: &fauna_protocol::kind_manifest::VerifiedManifest,
        admitted_at_ms: i64,
    ) -> Result<u64> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WriteKindManifest {
                client_id: client_id.to_string(),
                manifest: Box::new(manifest.clone()),
                admitted_at_ms,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The overlay this account's verified `fauna.state.kind-manifest` rows
    /// admit — a local read, each row re-verified against its own
    /// `client_id`'s host (`kind_manifest_rows::admitted_kinds_of`).
    pub async fn admitted_kinds(&self) -> Result<crate::kind_manifest_rows::AdmittedOverlay> {
        Ok(crate::kind_manifest_rows::admitted_kinds_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_KIND_MANIFEST)
                .await?,
        ))
    }

    /// This account's minted ATProto app credentials (`fauna.state.atproto`)
    /// — the read fold over the per-credential rows, oldest first; empty when
    /// none is stored. A local read; `atproto_rows` owns the mechanics.
    pub async fn atproto(&self) -> Result<fauna_core::data::AtprotoConfig> {
        crate::atproto_rows::atproto_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_ATPROTO)
                .await?,
        )
    }

    /// Put one app credential at its own `credential_id`
    /// (`fauna.state.atproto`) — latest-wins per credential, stamped on the
    /// store thread. Whether anything was written (`false` when the stored row
    /// already equals `credential`). A refusal at the writer door while no
    /// generation tip resolves surfaces as `Err` (`atproto_rows` owns the
    /// mechanics).
    pub async fn put_app_credential(
        &self,
        credential: fauna_core::data::AtprotoAppCredential,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutAppCredential {
                credential: Box::new(credential),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Revoke the app credential at `credential_id` (`fauna.state.atproto`) —
    /// a stamped tombstone. Whether anything was written (`false` when no live
    /// row is stored there); the writer door's refusals surface as `Err`.
    pub async fn revoke_app_credential(&self, credential_id: String) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RevokeAppCredential {
                credential_id,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's followed public folders (`fauna.state.follows`) — the
    /// read fold over the per-folder rows, in canonical order; empty when none
    /// is stored. A local read; `follows_rows` owns the mechanics.
    pub async fn follows(&self) -> Result<fauna_core::data::FollowsConfig> {
        crate::follows_rows::follows_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_FOLLOWS)
                .await?,
        )
    }

    /// Follow a public folder, or refresh a follow in place
    /// (`fauna.state.follows`) — latest-wins per folder, stamped on the store
    /// thread. Whether anything was written (`false` when the stored row
    /// already equals `follow`). A refusal at the writer door while no
    /// generation tip resolves surfaces as `Err` (`follows_rows` owns the
    /// mechanics).
    pub async fn put_follow(&self, follow: fauna_core::data::FollowedFolder) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutFollow {
                follow: Box::new(follow),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Unfollow the folder at `(home_nest_url, folder_id)`
    /// (`fauna.state.follows`) — a stamped tombstone. Whether anything was
    /// written (`false` when no live row is stored there, which is success);
    /// the writer door's refusals surface as `Err`.
    pub async fn unfollow(&self, home_nest_url: String, folder_id: i64) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::Unfollow {
                home_nest_url,
                folder_id,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's mail custody (`fauna.state.mail`) — the READ fold over
    /// the state row and the credential rows (revoked rows hidden, burned
    /// rows shown); the default (mail never enabled) when none rests. A local
    /// read; `mail_rows` owns the mechanics.
    pub async fn mail(&self) -> Result<fauna_core::data::MailConfig> {
        crate::mail_rows::mail_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_MAIL)
                .await?,
        )
    }

    /// This account's mail rows, decoded and joined per key — the fold's
    /// working set, revoked credentials INCLUDED: what the spent-id rule
    /// (`MailRows::spent_credential_ids`) and the derived owed set
    /// (`MailRows::owed_rewrap`) read. A local read.
    pub async fn mail_rows(&self) -> Result<fauna_core::mail_rows::MailRows> {
        crate::mail_rows::mail_rows_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_MAIL)
                .await?,
        )
    }

    /// Write this account's mail-state row (`fauna.state.mail`, key `self`):
    /// `state`'s content stamped strictly above the stored row and joined with
    /// it on the store thread. Whether anything was written (`false` when the
    /// stored row already holds this content); the writer door's refusals
    /// surface as `Err` (`mail_rows` owns the mechanics).
    pub async fn write_mail_state(
        &self,
        state: fauna_core::mail_rows::MailStateRow,
    ) -> Result<bool> {
        self.write_mail_state_as(state, false).await
    }

    /// [`Self::write_mail_state`] for the runtime's own machinery — the
    /// connect-time key mint — whose write is a background write and so a
    /// store-change notice source ([`Cmd::is_background_write`]): a page whose
    /// read waited on the key re-runs when it lands.
    pub async fn write_mail_state_background(
        &self,
        state: fauna_core::mail_rows::MailStateRow,
    ) -> Result<bool> {
        self.write_mail_state_as(state, true).await
    }

    async fn write_mail_state_as(
        &self,
        state: fauna_core::mail_rows::MailStateRow,
        background: bool,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WriteMailState {
                state: Box::new(state),
                now: fauna_core::data::Timestamp::now(),
                background,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Clear the mail rotation sentinel — only when the stored one names
    /// `new_msek` (a clear naming a different MSEK′ writes nothing). Whether
    /// anything was written; the writer door's refusals surface as `Err`.
    pub async fn clear_mail_rotation(
        &self,
        new_msek: fauna_core::secret::SecretArray32,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::ClearMailRotation {
                new_msek: Box::new(new_msek),
                now: fauna_core::data::Timestamp::now(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Put one mail credential at `credential/<credential_id>` — a
    /// read-join-put, so a marker the store holds is never undone. Whether
    /// anything was written; the writer door's refusals surface as `Err`.
    pub async fn put_mail_credential(
        &self,
        credential: fauna_core::data::MailCredential,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutMailCredential {
                credential: Box::new(credential),
                now: fauna_core::data::Timestamp::now(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Record the MSEK generation `credential_id`'s nest-side blobs are
    /// wrapped under (*The generation marker*). Whether anything was written
    /// (`false` for an absent, marked or already-current row).
    pub async fn mark_mail_credential_wrapped(
        &self,
        credential_id: String,
        fingerprint: fauna_core::data::MsekFingerprint,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MarkMailCredentialWrapped {
                credential_id,
                fingerprint,
                now: fauna_core::data::Timestamp::now(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Record that a fresh outbound submission token issued at `minted_at`
    /// was provisioned for `credential_id` (the token-mint stamp,
    /// `mail-credentials.md` rule 10). Whether anything was written (`false`
    /// for an absent or marked row, or one already naming a mint at least as
    /// recent).
    pub async fn mark_mail_credential_token_minted(
        &self,
        credential_id: String,
        minted_at: u64,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MarkMailCredentialTokenMinted {
                credential_id,
                minted_at,
                now: fauna_core::data::Timestamp::now(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Soft-revoke the mail credential at `credential_id` — the monotone
    /// marker, the generation cleared and the secret emptied together; the
    /// id stays spent. Whether anything was written (`false` for an absent or
    /// already-revoked row).
    pub async fn revoke_mail_credential(&self, credential_id: String) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RevokeMailCredential {
                credential_id,
                now: fauna_core::data::Timestamp::now(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Record a retired MSEK generation at `generation/<fingerprint>`,
    /// joined into what is stored (a row already there keeps the later
    /// instant). Whether anything was written; the writer door's refusals
    /// surface as `Err`.
    pub async fn retire_mail_generation(
        &self,
        generation: fauna_core::data::PriorMsekRetirement,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RetireMailGeneration {
                generation: Box::new(generation),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's subscription-tier period-key custody
    /// (`fauna.state.subscriptions`) — the read fold over the per-period and
    /// per-removal rows through the shipped rule; empty when none is stored.
    /// A local read; `subscription_rows` owns the mechanics.
    pub async fn subscriptions(&self) -> Result<fauna_core::data::SubscriptionsConfig> {
        crate::subscription_rows::subscriptions_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_SUBSCRIPTIONS)
                .await?,
        )
    }

    /// Join `replica` into this account's period-key custody
    /// (`fauna.state.subscriptions`) and answer the custody as it now stands.
    /// The read-join-put runs whole on the store thread and puts only the rows
    /// the join moved; nothing is ever deleted, so a stale replica drops
    /// nothing. A refusal at the writer door while no generation tip resolves
    /// surfaces as `Err` (`subscription_rows` owns the mechanics).
    pub async fn merge_subscriptions(
        &self,
        replica: fauna_core::data::SubscriptionsConfig,
    ) -> Result<fauna_core::data::SubscriptionsConfig> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergeSubscriptions {
                replica: Box::new(replica),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Settle one staged subscriber removal (`fauna.state.subscriptions`):
    /// its fresh period is written as a period row, then the removal row is
    /// marked settled and leaves the fold on every replica. Answers the
    /// custody as it now stands; the writer door's refusals surface as `Err`.
    pub async fn settle_pending_removal(
        &self,
        removal: fauna_core::data::PendingRemoval,
    ) -> Result<fauna_core::data::SubscriptionsConfig> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::SettlePendingRemoval {
                removal: Box::new(removal),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's deployment-seed custody map
    /// (`fauna.state.deployment-seeds`) — the read fold over the per-box rows
    /// through the shipped rule; empty when none is stored. A local read;
    /// `deployment_seed_rows` owns the mechanics.
    pub async fn deployment_seeds(&self) -> Result<Vec<fauna_core::data::DeploymentSeedEntry>> {
        crate::deployment_seed_rows::deployment_seeds_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_DEPLOYMENT_SEEDS)
                .await?,
        )
    }

    /// Join `replica` into this account's deployment-seed custody
    /// (`fauna.state.deployment-seeds`) and answer the map as it now stands —
    /// a capture is a merge of the new box's entry, a rotation's supersession
    /// mark a merge of the marked one. The read-join-put runs whole on the
    /// store thread and puts only the rows the join moved; nothing is ever
    /// deleted, so a stale replica drops nothing. An entry the plane would
    /// refuse, and the writer door's refusal while no generation tip
    /// resolves, surface as `Err` (`deployment_seed_rows` owns the mechanics).
    pub async fn merge_deployment_seeds(
        &self,
        replica: Vec<fauna_core::data::DeploymentSeedEntry>,
    ) -> Result<Vec<fauna_core::data::DeploymentSeedEntry>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergeDeploymentSeeds { replica, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Whether the deployment-seed custody row for `nest_actor_id` rests and
    /// this device owes the bound nest no write of it — the plane rotation
    /// drive's gate before its dispatch. A local read;
    /// `deployment_seed_rows::deployment_seed_published` owns the mechanics.
    pub async fn deployment_seed_published(&self, nest_actor_id: [u8; 32]) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::DeploymentSeedPublished {
                nest_actor_id,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's peer anchors (`fauna.state.peer-anchors`) — the
    /// succession witness's chain heads and harvested domains for other
    /// identities, the read fold over the per-actor rows through the shipped
    /// rule, ceiling included; empty when none is stored. A local read;
    /// `peer_anchor_rows` owns the mechanics.
    pub async fn peer_anchors(&self) -> Result<fauna_core::data::PeerAnchors> {
        crate::peer_anchor_rows::peer_anchors_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_PEER_ANCHORS)
                .await?,
        )
    }

    /// Join `replica` into this account's peer anchors
    /// (`fauna.state.peer-anchors`) and answer them as they now stand — a
    /// harvest's seed, a walk's advance and an outrun mark are all merges of
    /// the edited anchors. The read-join-put runs whole on the store thread
    /// and puts only the rows the join moved and the ceiling keeps; nothing
    /// is ever deleted, so a behind replica rewinds nothing. An entry the
    /// plane would refuse, and the writer door's refusal while no generation
    /// tip resolves, surface as `Err` (`peer_anchor_rows` owns the mechanics).
    pub async fn merge_peer_anchors(
        &self,
        replica: fauna_core::data::PeerAnchors,
    ) -> Result<fauna_core::data::PeerAnchors> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergePeerAnchors {
                replica: Box::new(replica),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's per-nest blessing verdicts
    /// (`fauna.state.blessed-nests`) — the read fold over the per-nest rows
    /// through the shipped rule, sorted by `nest_id`, un-blessed entries
    /// included; empty when none is stored. A local read;
    /// `blessed_nest_rows` owns the mechanics.
    pub async fn blessed_nests(&self) -> Result<Vec<fauna_core::data::BlessedNest>> {
        crate::blessed_nest_rows::blessed_nests_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_BLESSED_NESTS)
                .await?,
        )
    }

    /// Whether `nest_id` is blessed (`fauna.state.blessed-nests`) — an absent
    /// row is not. A local read of the kind; `blessed_nest_rows` owns the
    /// mechanics.
    pub async fn nest_blessed(&self, nest_id: [u8; 32]) -> Result<bool> {
        let key = fauna_core::blessed_nest_rows::blessed_nest_key(&nest_id);
        let entries: Vec<StateEntry> = self
            .states_of_kind(fauna_protocol::merge_policy::KIND_BLESSED_NESTS)
            .await?
            .into_iter()
            .filter(|e| e.key == key)
            .collect();
        Ok(crate::blessed_nest_rows::blessed_nests_of(&entries)?
            .iter()
            .any(|b| b.blessed))
    }

    /// The pairing mark this store holds for `nest_id`
    /// (`fauna.state.pairing-mark`) — the digest of the last listing a writer
    /// recorded for that nest, or `None`. A local read; `pairing_mark_rows`
    /// owns the mechanics. Nothing reads it for what a page lists.
    pub async fn pairing_mark(&self, nest_id: [u8; 32]) -> Result<Option<[u8; 32]>> {
        let key = fauna_client_core::linked_nests::pairing_mark_key(&nest_id);
        let entry = self
            .states_of_kind(fauna_protocol::merge_policy::KIND_PAIRING_MARK)
            .await?
            .into_iter()
            .find(|e| e.key == key && !e.tombstone);
        match entry {
            None => Ok(None),
            Some(e) => <[u8; 32]>::try_from(e.value.as_slice())
                .map(Some)
                .map_err(|_| anyhow::anyhow!("the pairing mark at {key:?} is not 32 bytes")),
        }
    }

    /// Put `digest` as `nest_id`'s pairing mark (`fauna.state.pairing-mark`)
    /// — the Nests page's link, both-ends link or unlink, after the gesture's
    /// own re-list (`account-runtime.md` § Multi-instance concurrency → *the
    /// pairing mark*, part 2). A gesture's own write: it moves no generation
    /// here; other replicas see it through the pump's walk. Whether anything
    /// was written (`false` when the row already holds `digest`); the writer
    /// door's refusal while no generation tip resolves surfaces as `Err`.
    pub async fn put_pairing_mark(&self, nest_id: [u8; 32], digest: [u8; 32]) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutPairingMark {
                nest_id,
                digest,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Record the user's blessing verdict for `nest_id` at `now`
    /// (`fauna.state.blessed-nests`) — the stamp never at or behind the
    /// stored verdict, so a toggle always supersedes the state it was made
    /// against. The read-stamp-put runs whole on the store thread; whether a
    /// put happened (a re-assert of the current verdict writes nothing). The
    /// writer door's refusal while no generation tip resolves surfaces as
    /// `Err` (`blessed_nest_rows` owns the mechanics).
    pub async fn set_nest_blessed(
        &self,
        nest_id: [u8; 32],
        blessed: bool,
        now: u64,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::SetNestBlessed {
                nest_id,
                blessed,
                now,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's refused inbound scheduling changes
    /// (`fauna.state.refused-scheduling-changes`) — the whole list, dismissed
    /// rows included (a surface reads `RefusedSchedulingChanges::open`);
    /// empty when none is stored. A local read; `refused_change_rows` owns the
    /// mechanics.
    pub async fn refused_scheduling_changes(
        &self,
    ) -> Result<fauna_core::data::RefusedSchedulingChanges> {
        crate::refused_change_rows::refused_scheduling_changes_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_REFUSED_SCHEDULING_CHANGES)
                .await?,
        )
    }

    /// Apply one write to this account's refused inbound scheduling changes
    /// (`fauna.state.refused-scheduling-changes`) — a refusal recorded, a row
    /// dismissed, or a held list joined in — answering whether it changed
    /// anything. The read-modify-put runs whole on the store thread and puts
    /// only when the row's bytes moved; the writer door's refusal while no
    /// generation tip resolves surfaces as `Err` (`refused_change_rows` owns
    /// the mechanics).
    pub async fn write_refused_scheduling_changes(
        &self,
        write: crate::refused_change_rows::RefusedChangeWrite,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WriteRefusedChanges { write, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Join `replica` into this account's offline-share ceremony record
    /// (`fauna.state.group-share-ceremony`) and answer the record as it now
    /// stands — the ceremony seat's flush (`p2p.md` § Offline share
    /// initiation). The read-join-put runs whole on the store thread and puts
    /// only when the join moved the row; a refusal at the writer door while
    /// no generation tip resolves surfaces as `Err` (`group_share_rows` owns
    /// the mechanics).
    pub async fn merge_group_shares(
        &self,
        replica: fauna_core::group_ceremony::GroupShareConfig,
    ) -> Result<fauna_core::group_ceremony::GroupShareConfig> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergeGroupShares {
                replica: Box::new(replica),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's offline-share ceremony record — empty when none rests
    /// yet. A local read: the store is durable and answers with no nest,
    /// which is the co-present ceremony's whole case.
    pub async fn group_shares(&self) -> Result<fauna_core::group_ceremony::GroupShareConfig> {
        crate::group_share_rows::group_shares_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_GROUP_SHARE_CEREMONY)
                .await?,
        )
    }

    /// Replace `source_nest`'s backup-destination list
    /// (`fauna.state.backup`'s `destinations/<source nest>` row — the box
    /// the caller's connection is bound to, `backup-destinations.md`
    /// § *Destination data model*) and answer that box's state as it now
    /// stands. The read-stamp-put runs whole on the store thread; a
    /// list over the row's bounds is refused before anything is sealed, and
    /// a refusal at the writer door while no generation tip resolves surfaces
    /// as `Err` (`backup_rows` owns the mechanics).
    pub async fn write_backup_destinations(
        &self,
        source_nest: [u8; 32],
        backup: fauna_core::data::BackupConfig,
    ) -> Result<fauna_core::backup_state::BackupState> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WriteBackupDestinations {
                source_nest,
                backup,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Join `marks` into this account's destination-mark rows (raising a
    /// mark, or recording a verdict on one) and answer every mark of the
    /// account as it now stands. Puts only the rows the join moved.
    pub async fn merge_destination_marks(
        &self,
        marks: Vec<fauna_core::data::DestinationUnattestedMark>,
    ) -> Result<Vec<fauna_core::data::DestinationUnattestedMark>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergeDestinationMarks { marks, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// `source_nest`'s backup-destination state — that box's destination
    /// list pruned of every removed destination, and every mark of the
    /// account. A local read; the empty state when the box keeps no list.
    pub async fn backup_state(
        &self,
        source_nest: [u8; 32],
    ) -> Result<fauna_core::backup_state::BackupState> {
        crate::backup_rows::backup_state_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_BACKUP)
                .await?,
            &source_nest,
        )
    }

    /// Every box's destination-list row the account holds — the all-boxes
    /// read (the succession aftermath's mark raise marks every destination
    /// any of them lists; the rotated-box re-file finds its predecessor's
    /// among them). A local read.
    pub async fn backup_destination_lists(
        &self,
    ) -> Result<Vec<fauna_core::backup_state::BackupDestinationsRow>> {
        crate::backup_rows::destination_lists_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_BACKUP)
                .await?,
        )
    }

    /// Join `replica` into this account's succession ledger
    /// (`fauna.state.succession-ledger`) and answer the ledger as
    /// `self_actor` now reads it. `attested` is the predecessors whose keys
    /// this runtime holds — with `self_actor`, the signer set the door
    /// admits events from. The read-join-put runs whole on the store thread
    /// and puts only rows the join moved; the door's refusals and the writer
    /// door's no-tip refusal surface as `Err` (`succession_ledger_rows` owns
    /// the mechanics).
    pub async fn merge_succession_ledger(
        &self,
        self_actor: fauna_core::identity::ActorId,
        replica: fauna_core::succession_ledger::SuccessionLedger,
        attested: Vec<fauna_core::identity::ActorId>,
    ) -> Result<fauna_core::succession_ledger::SuccessionLedger> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergeSuccessionLedger {
                self_actor,
                replica: Box::new(replica),
                attested,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The succession write: re-point the ledger's chain from the ATTESTED
    /// `retired` identity to `successor` (this runtime's own). `Ok(false)`
    /// when the chain already says so.
    pub async fn repoint_succession_ledger(
        &self,
        retired: fauna_core::identity::ActorId,
        successor: fauna_core::identity::ActorId,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RepointSuccessionLedger {
                retired,
                successor,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Raise an `Open` grant mark keyed on `predecessor` for every grant live
    /// in the ledger as `self_actor` reads it whose latest event
    /// `predecessor` signed (`succession_ledger_rows::raise_grant_marks` says
    /// why the provenance filter). Idempotent: `Ok(false)` when every mark
    /// already rests.
    pub async fn raise_grant_marks(
        &self,
        self_actor: fauna_core::identity::ActorId,
        predecessor: fauna_core::identity::ActorId,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RaiseGrantMarks {
                self_actor,
                predecessor,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's succession ledger as `self_actor` reads it — its own
    /// identity alone when no row rests yet. A local read.
    pub async fn succession_ledger(
        &self,
        self_actor: fauna_core::identity::ActorId,
    ) -> Result<fauna_core::succession_ledger::SuccessionLedger> {
        crate::succession_ledger_rows::succession_ledger_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_SUCCESSION_LEDGER)
                .await?,
            self_actor,
        )
    }

    /// Join `replica` into this account's shared-folder content-key custody
    /// (`fauna.state.folder-keys`) and answer the custody as it now reads.
    /// The read-join-put runs whole on the store thread and puts only rows the
    /// join moved — a write adds and advances, never drops; the door's refusal
    /// and the writer door's no-tip refusal surface as `Err`
    /// (`folder_key_rows` owns the mechanics).
    pub async fn merge_folder_keys(
        &self,
        replica: fauna_core::data::FoldersConfig,
    ) -> Result<fauna_core::data::FoldersConfig> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergeFolderKeys {
                replica: Box::new(replica),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Settle one staged folder-key removal (`fauna.state.folder-keys`): its
    /// fresh generation written as a generation row of the set it rotates,
    /// the staging marked settled so it leaves the fold on every replica —
    /// the plane twin of the blob's `clear_pending_removal`. Idempotent;
    /// answers the custody as it now reads (`folder_key_rows` owns the
    /// mechanics).
    pub async fn settle_folder_removal(
        &self,
        removal: fauna_core::data::FolderPendingRemoval,
    ) -> Result<fauna_core::data::FoldersConfig> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::SettleFolderRemoval {
                removal: Box::new(removal),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's shared-folder content-key custody — empty when no row
    /// rests yet. A local read.
    pub async fn folder_keys(&self) -> Result<fauna_core::data::FoldersConfig> {
        crate::folder_key_rows::folder_keys_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_FOLDER_KEYS)
                .await?,
        )
    }

    /// [`Self::folder_keys`] for a read a decision is derived from — the
    /// succession cut's "which owned sets are un-cut" (`succession-cut.md`
    /// ruling (11)(a)).
    ///
    /// **It crosses the read gate** ([`super::handle_source::read_gate`]): on
    /// a replica that has never listed the fleet scope — a successor's first
    /// launch above all — or that holds rows under a generation it may still
    /// be keyed for (the unkeyed hold — the kind is tip-sealed), custody holds
    /// none of the account's sets, and an empty answer reads as "this account
    /// owns no set". The read is refused
    /// ([`super::handle_source::ScopeNotReady`]) instead. The plain read stays
    /// ungated: a key lookup and a read-join-put lose nothing to a listing
    /// that lands later.
    pub async fn listed_folder_keys(&self) -> Result<fauna_core::data::FoldersConfig> {
        super::handle_source::read_gate(self, fauna_protocol::merge_policy::KIND_FOLDER_KEYS)
            .await?;
        self.folder_keys().await
    }

    /// Join `replica` into this account's ATProto identity custody
    /// (`fauna.state.atproto-identity`: the senior rotation keys, the
    /// tombstone consents, the contest intents, the nest-named DIDs) and
    /// answer the custody as it now stands. The read-join-put runs whole on
    /// the store thread and puts only the rows the join moved; nothing is
    /// ever removed; a refusal at the writer door while no generation tip
    /// resolves surfaces as `Err` (`atproto_identity_rows` owns the
    /// mechanics).
    pub async fn merge_atproto_identity(
        &self,
        replica: fauna_core::data::AtprotoIdentityConfig,
    ) -> Result<fauna_core::data::AtprotoIdentityConfig> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergeAtprotoIdentity {
                replica: Box::new(replica),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Join `replica` into this account's custody-ceremony state
    /// (`fauna.state.custody-ceremony`: every ceremony it runs, as owner and
    /// as host) and answer the state as it now stands. The read-join-put runs
    /// whole on the store thread and puts only the rows the join moved;
    /// nothing is ever removed; a refusal at the writer door while no
    /// generation tip resolves surfaces as `Err` (`custody_ceremony_rows`
    /// owns the mechanics).
    pub async fn merge_custody(
        &self,
        replica: fauna_core::custody_ceremony::CustodyConfig,
    ) -> Result<fauna_core::custody_ceremony::CustodyConfig> {
        self.merge_custody_as(replica, false).await
    }

    /// [`Self::merge_custody`] for the runtime's own machinery — the ceremony
    /// sink and the drive pass — whose write is a background write and so a
    /// store-change notice source ([`Cmd::is_background_write`]).
    pub async fn merge_custody_background(
        &self,
        replica: fauna_core::custody_ceremony::CustodyConfig,
    ) -> Result<fauna_core::custody_ceremony::CustodyConfig> {
        self.merge_custody_as(replica, true).await
    }

    async fn merge_custody_as(
        &self,
        replica: fauna_core::custody_ceremony::CustodyConfig,
        background: bool,
    ) -> Result<fauna_core::custody_ceremony::CustodyConfig> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MergeCustody {
                replica: Box::new(replica),
                background,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// When the owner last confirmed the linked npub
    /// (`fauna.state.nostr-confirmation`), epoch seconds — `None` when they
    /// never have. A local read: the store is durable and answers with no
    /// nest.
    pub async fn npub_confirmed_at(&self) -> Result<Option<i64>> {
        Ok(crate::nostr_confirmation_rows::nostr_confirmation_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_NOSTR_CONFIRMATION)
                .await?,
        )?
        .confirmed_at)
    }

    /// Record the owner's "yes, that's my npub" confirmation at `now` (epoch
    /// seconds) — joined as the max with the stored stamp, so a later one
    /// another device wrote is never lowered. Whether anything was written.
    /// A refusal at the writer door while no generation tip resolves surfaces
    /// as `Err` (`nostr_confirmation_rows` owns the mechanics).
    pub async fn confirm_nostr_npub(&self, now: i64) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::ConfirmNostrNpub { now, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This account's custody-ceremony state — empty when none rests yet. A
    /// local read: the store is durable and answers with no nest.
    pub async fn custody(&self) -> Result<fauna_core::custody_ceremony::CustodyConfig> {
        crate::custody_ceremony_rows::custody_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_CUSTODY_CEREMONY)
                .await?,
        )
    }

    /// This account's ATProto identity custody — empty when none rests yet.
    /// A local read: the store is durable and answers with no nest.
    pub async fn atproto_identity(&self) -> Result<fauna_core::data::AtprotoIdentityConfig> {
        crate::atproto_identity_rows::atproto_identity_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_ATPROTO_IDENTITY)
                .await?,
        )
    }

    /// Write this account's custodian-side `fauna.state.custodies-held`
    /// registry row for one held custody (the witness + owner candidates +
    /// budget the serving legs read). Same door discipline as
    /// [`Self::put_custodian_endpoints`].
    pub async fn put_custodies_held(
        &self,
        value: fauna_core::custodies_held::CustodyHeld,
    ) -> Result<u64> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutCustodiesHeld { value, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Write one held group machinery root (`fauna.state.group-machinery-root`)
    /// through this account's **fleet-scope** plane — the offline-share
    /// ceremony's custody write-through, on both sides
    /// (`BegunGroupShare::held_root_row` for the initiator,
    /// `AdmittedGroupShare::held_root_row` for the joiner).
    ///
    /// The ceremony's monotone `root_row_written` marker is the CALLER's to
    /// set, and only after this returns `Ok` — that ordering is the whole
    /// record-then-act law here: a marker set before the row exists would tell
    /// a resuming driver the scope is readable when its root is gone.
    pub async fn put_group_held_root(
        &self,
        record: fauna_core::group_generation::GroupHeldRootRecord,
    ) -> Result<u64> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutGroupHeldRoot {
                record: Box::new(record),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Write one group-reception keypair record
    /// (`fauna.state.group-reception-key`) through the fleet-scope plane — the
    /// keypair a recipient mints when consenting, whose secret half opens the
    /// admission bundle.
    ///
    /// **Write this BEFORE building the accept.** The published half rides the
    /// accept envelope and the initiator seals the admission bundle to it; a
    /// crash between posting the accept and persisting the keypair would leave
    /// a delivery nothing on this account can ever open. Old rows are retained
    /// by the kind's own policy — old generations' wraps still target old keys.
    pub async fn put_group_reception_key(
        &self,
        record: fauna_core::group_generation::GroupReceptionKeyRecord,
    ) -> Result<u64> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutGroupReceptionKey {
                record: Box::new(record),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Every group-reception keypair this account holds, **newest first** —
    /// the read half of [`Self::put_group_reception_key`].
    ///
    /// Until this existed the kind was write-only from outside the runtime:
    /// the ceremony driver minted a keypair, wrote it, and kept the record in
    /// hand for the rest of that flow, so nothing ever needed to read one
    /// back. A community room does — its generation wraps are addressed to
    /// these keys and are opened whenever the room is next read, in a later
    /// process than the one that was seated
    /// (`conversation-rooms.md` § The three classes → *Community*).
    ///
    /// `first()` is the account's current wrap target — what a seating hands
    /// the room. The rest are retained because a generation minted before the
    /// account's last rotation addressed its wrap to the key of that moment,
    /// so a reader that kept only the newest could not open the room's own
    /// history. See
    /// [`crate::group_state_plane::reception_keys_from_rows`] for the ordering
    /// rule and for why a corrupt row is skipped rather than fatal.
    pub async fn group_reception_keys(
        &self,
    ) -> Result<Vec<fauna_core::group_generation::GroupReceptionKeyRecord>> {
        let rows = self
            .states_of_kind(fauna_protocol::merge_policy::KIND_GROUP_RECEPTION_KEY)
            .await?;
        Ok(crate::group_state_plane::reception_keys_from_rows(rows))
    }

    /// A group set's content-key ring — [`crate::group_set::group_set_keys`]
    /// across the handle: the same scope rows and reception keys, folded by
    /// the same [`crate::group_set::held_group_generations`], so a host that
    /// reaches the store only through this handle (the sync agent's engine
    /// build, `p2p-shared-set-build.md` § Build design — the group set,
    /// decision 7) reads exactly what the in-store reader reads. A local read
    /// — never a network call.
    pub async fn group_set_keys(
        &self,
        scope_id: [u8; 32],
    ) -> Result<crate::group_set::GroupContentKeys> {
        let rows = self.group_scope_states(scope_id).await?;
        let reception = self.group_reception_keys().await?;
        Ok(crate::group_set::GroupContentKeys::from(
            &crate::group_set::held_group_generations(&scope_id, &rows, &reception),
        ))
    }

    /// Adopt a ceremony's machinery snapshot into this account's own group
    /// plane for the scope `root` names — birth, roster entries and the first
    /// mint, through `apply_class2`'s ordinary first-contact strictness.
    ///
    /// The scope comes from the held-root record rather than a separate
    /// argument on purpose: the root is what the plane's entries seal under,
    /// so a caller cannot pair one scope's rows with another's root.
    ///
    /// A non-zero [`crate::group_state_plane::AdoptReport::refused`] is never
    /// benign — the ceremony verifier already refused a snapshot that does not
    /// admit us, so a refusal here means a forged or corrupted row — but the
    /// pass is skip-not-abort, so the rest of the scope still lands.
    pub async fn adopt_group_rows(
        &self,
        root: fauna_core::group_generation::GroupHeldRootRecord,
        rows: Vec<fauna_core::group_ceremony::GroupPlaneRow>,
    ) -> Result<crate::group_state_plane::AdoptReport> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::AdoptGroupRows {
                root: Box::new(root),
                rows,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This replica's opened machinery rows for one group scope — the app
    /// surfaces' listing read (`account-data-plane.md` § Implementation status
    /// today: "the listing read is `AccountStore::group_scope_states`").
    ///
    /// A scope whose birth row is present here EXISTS on this device; that is
    /// the fact a folders page paints, and it is deliberately a store read
    /// rather than a config read — the ceremony record says what happened, the
    /// plane says what landed, and only the second can list a set.
    pub async fn group_scope_states(
        &self,
        scope_id: [u8; 32],
    ) -> Result<Vec<fauna_account_store::types::StateEntry>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::GroupScopeStates { scope_id, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Every group scope this replica holds, folded into the peer witness
    /// door's evaluator state ([`crate::group_scope_view::GroupRosterSnapshot`])
    /// — the share plane's pump reads it once per pass and swaps it in, so the
    /// admit path never waits on the store. A local read — never a network
    /// call.
    pub async fn group_roster_snapshot(
        &self,
    ) -> Result<crate::group_scope_view::GroupRosterSnapshot> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::GroupRosterSnapshot { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Every group scope this replica holds and is a live member of, read
    /// into what the group pump leg pulls ([`crate::group_pump::pump_scope`]):
    /// the witness to present and the other members' dial targets. A local
    /// read — never a network call.
    pub async fn group_pump_scopes(
        &self,
        own_actor: fauna_core::identity::ActorId,
    ) -> Result<Vec<crate::group_pump::GroupPumpScope>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::GroupPumpScopes { own_actor, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Write this device's own `fauna.group.endpoints` cell into every held
    /// scope where it is missing or says something else (decision 8 of
    /// `p2p-shared-set-build.md` § Build design — the group set), stamped
    /// `at_ms`; answers how many scopes were written. A local write, no feed:
    /// the other members pull it.
    pub async fn put_group_endpoints(
        &self,
        entry: fauna_core::device_endpoints::DeviceEndpointsEntry,
        at_ms: i64,
    ) -> Result<usize> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutGroupEndpoints {
                entry: Box::new(entry),
                at_ms,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Walk one held group scope's feed over an admitted peer channel — the
    /// pull of the group pump leg, the member's own per-writer frontier its
    /// cursor. Refused when this device holds no root for the scope.
    pub async fn walk_group_scope(
        &self,
        scope_id: [u8; 32],
        channel: std::sync::Arc<dyn crate::group_pump::GroupFeedChannel>,
    ) -> Result<crate::account_state_plane::WalkReport> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::WalkGroupScope {
                scope_id,
                channel,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The lift's write (`p2p-shared-set-build.md` § Build design — the
    /// group set, decision 7): one of the group set's pending own rows, put
    /// as this device's signed `fauna.group.file` row
    /// ([`crate::group_set::put_group_file`]) — the device key and its
    /// authorization are this runtime's, so the author's carriage is signed
    /// here, in the app process. Answers the writer seq the entry landed on.
    /// A local write, no feed: the other members pull it. Refused when this
    /// device holds no root for the scope or no device authorization.
    pub async fn put_group_file(
        &self,
        scope_id: [u8; 32],
        draft: crate::group_set::GroupFileDraft,
    ) -> Result<u64> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutGroupFile {
                scope_id,
                draft: Box::new(draft),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// What the T10 principal bundle carries in this store's credential slot
    /// (`principal_bundle` owns the carriage): the verified
    /// enrollment grant when one is present, the retained generation-key
    /// count, and whether the backup key is persisted. A local read — never
    /// a network call.
    pub async fn principal_bundle_status(&self) -> Result<PrincipalBundleStatus> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PrincipalBundleStatus { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// This machine's **group-ceremony authority**: the device principal's
    /// signing key paired with the `DeviceAuthorization` carriage that proves
    /// the account root authorized it — the v1 authority seam
    /// `fauna_client_capabilities::group_ceremony::build_group_deliver` takes
    /// (roster entries and generation mints are authority-device-signed with
    /// the chain carried inline).
    ///
    /// `Ok(None)` = this machine is not enrolled (no ceremony has run here), so
    /// it cannot *initiate* a share. That is a quiet, self-healing absence —
    /// only a signed-in enrollment ceremony changes it — never an error.
    ///
    /// Resolved on the store thread on purpose: the key and the witness that
    /// authorizes it must come from the same assembly, or a rotation could pair
    /// a fresh key with a stale carriage and mint entries nothing verifies.
    /// A local read — never a network call.
    pub async fn group_ceremony_authority(&self) -> Result<Option<GroupCeremonyAuthority>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::GroupCeremonyAuthority { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// One row of the store's **meta table**, read on the store thread —
    /// `None` when the key was never written. A local read — never a
    /// network call.
    ///
    /// The meta table is the store's per-replica scratch (cursors, cached
    /// nest facts, the pending re-author marker …), **one owner per key**:
    /// this door is for a consumer that owns a key of its own and has no
    /// other way onto the store thread — the share pump's transfer ledger
    /// (`share_pump`) is the first — never for a key a pass reads or writes.
    /// Keys are namespaced by their owner (`<module>/<name>`), so two
    /// consumers cannot collide by accident.
    pub async fn meta_get(&self, key: impl Into<String>) -> Result<Option<Vec<u8>>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MetaGet {
                key: key.into(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Whether this replica's store records `scope` **listed** from its bound
    /// nest (`AccountStore::listed`) — the durable half of the first-listing
    /// gate, read on the store thread and answered inside a pass in flight
    /// (a local command). A reader does not call this: it crosses
    /// [`super::handle_source::first_listing_gate`], which also waits.
    pub async fn scope_listed(&self, scope: impl Into<String>) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::Listed {
                scope: scope.into(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Which sources of a held generation's key still stand for this device
    /// — the unkeyed hold's predicate (`crate::unkeyed_hold::unkeyed_hold`),
    /// read on the store thread over merged state, with this runtime's own
    /// identity and seed posture, and answered inside a pass in flight (a
    /// local command). A reader does not call this: it crosses
    /// [`super::handle_source::read_gate`], which also waits.
    pub async fn unkeyed_hold(&self) -> Result<crate::unkeyed_hold::HoldSources> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::UnkeyedHold { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// This process's first listings — the in-process half of the
    /// first-listing gate.
    pub(super) fn first_listings(&self) -> &crate::account_state_plane::FirstListings {
        &self.first_listings
    }

    /// Write one row of the store's meta table — the pair of
    /// [`Self::meta_get`], under the same one-owner-per-key contract: a key
    /// an account pass loads at its start and persists at its end is the
    /// pass's, and a caller writing it would race that pass exactly as a
    /// non-local command would. Durable when this answers; it answers inside
    /// a pass in flight (a local command — `Cmd::is_local`).
    pub async fn meta_put(&self, key: impl Into<String>, bytes: Vec<u8>) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::MetaPut {
                key: key.into(),
                bytes,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Land one BOUND `fauna.state.share-endpoints` row — the share sink's
    /// durable write (`ShareEndpointsSink`'s "a dial row is now durably
    /// cached" contract). The value must already have passed
    /// `fauna_peer_share::bind_share_advertisement`; the door derives the
    /// entry key from the bound ids, so key and value cannot diverge.
    pub async fn put_share_endpoints(
        &self,
        value: fauna_core::share_endpoints::ShareEndpoints,
    ) -> Result<u64> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PutShareEndpoints { value, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Tombstone one `fauna.state.share-endpoints` row — the share pass's
    /// sweep of a departed member's cached endpoint, on a POSITIVE roster
    /// reading only (`p2p.md` § Cross-user shared-set transfer → *A departed
    /// member's cached endpoint*, ruling 2; the reading is the caller's).
    /// `Ok(false)` when no live row was there to delete — a second sweep of
    /// the same row writes nothing.
    pub async fn tombstone_share_endpoints(
        &self,
        channel_id: [u8; 32],
        member: [u8; 32],
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::TombstoneShareEndpoints {
                channel_id,
                member,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Tombstone every live `fauna.state.share-endpoints` row of one set —
    /// the positive local event of a set this replica itself LEFT or was
    /// removed from (`p2p.md` § Cross-user shared-set transfer → *A departed
    /// member's cached endpoint*, ruling 2's last sentence), issued by the
    /// caller that dropped the binding, never by a pass that merely does not
    /// hold the set. Answers how many rows it tombstoned — `0` on a repeat.
    pub async fn tombstone_share_endpoints_of_set(&self, channel_id: [u8; 32]) -> Result<usize> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::TombstoneShareEndpointsOfSet { channel_id, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The peer leg's **cached last-known nest facts** — the offline brake
    /// evidence rule 7 names (`p2p.md` § Wormability walk, rule 7) and the
    /// relay URL beside it: the share plane's bind reads these when the live
    /// `fauna.nest.info` fetch fails, so a cold start with no nest reachable
    /// can still bind under the last-witnessed advertisement, with the
    /// last-witnessed relay. `None` = no evidence at all (never fetched, or
    /// the cache is unreadable) — the bind's refusing arm, by design. One
    /// cache, one owner: the peer leg's pump writes it on every pass; this
    /// read only re-serves it. A local read — never a network call.
    pub async fn cached_nest_facts(&self) -> Result<Option<crate::host_legs::PeerLegNestFacts>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::CachedNestFacts { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// This device's own p2p participation row
    /// ([`crate::p2p_participation`] — `p2p.md` § Per-device participation):
    /// the device's own choice, an absent row reading on. A local read —
    /// never a network call; the nest's brake reaches this row only through
    /// the pump's fold.
    pub async fn p2p_participation(&self) -> Result<crate::p2p_participation::P2pParticipation> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::P2pParticipation { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// The user's own switch on this device — the write behind
    /// `device-p2p-participation-toggle` on this device's own row. Rests the
    /// row, then wakes the share driver ([`Self::p2p_participation_watch`]).
    /// The same-account leg reads the row at its next full pass; a caller
    /// that holds the engine may follow with [`Self::reconcile_now`] to make
    /// that pass now (`fauna_client_account_runtime::p2p_participation` does).
    pub async fn set_p2p_participation(&self, on: bool) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::SetP2pParticipation { on, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))??;
        self.p2p_participation_changed
            .send_modify(|n| *n = n.wrapping_add(1));
        Ok(())
    }

    /// The app host's foreground signal — a phone's shell calls it from its
    /// scene or lifecycle phase (`account-sync-plane.md` § Wormability walk,
    /// rule 5; `p2p-shared-set-build.md` § Phone peers — design, decision 2).
    /// Leaving the foreground (`false`) stands the legs down now — between
    /// passes, after the pass in flight if there is one — so the peer leg's
    /// listener and its dial pass are gone before the process is suspended,
    /// and every later pass binds nothing ([`PeerLegPass::Backgrounded`])
    /// until the host says `true` again. Returning re-binds at the next full
    /// pass; a caller that wants it now follows with [`Self::reconcile_now`]
    /// (the `fauna-ffi` seat does). A desktop host never calls it: the seat
    /// starts foreground.
    ///
    /// [`PeerLegPass::Backgrounded`]: crate::host_legs::PeerLegPass::Backgrounded
    pub async fn set_foreground(&self, foreground: bool) -> Result<()> {
        // The seat first, so a pass that starts before the command is served
        // already reads it and binds nothing.
        self.foreground.set(foreground);
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::SetForeground { foreground, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// Whether the app host last said it is in the foreground
    /// ([`Self::set_foreground`]); `true` until it says otherwise.
    pub fn is_foreground(&self) -> bool {
        self.foreground.is_foreground()
    }

    /// A wake that fires after every [`Self::set_p2p_participation`] on this
    /// handle or any clone of it — what [`crate::share_glue::run`] selects on
    /// beside its tick. Carries a change counter, never the value.
    pub fn p2p_participation_watch(&self) -> watch::Receiver<u64> {
        self.p2p_participation_changed.subscribe()
    }

    /// `true` once this machine's store principal has its grant registered on
    /// the nest — the signal the principal's first connect waits on, so a
    /// first sign-in never mints `fauna.auth.device_handshake` into a
    /// `not_registered` refusal (`transport-connection.md` § The dial budget).
    ///
    /// Open from assembly whenever the slot already records a registration
    /// for the grant it carries (`PrincipalCustody::grant_registration_row` —
    /// every launch after a machine's first). Otherwise the engine holder's
    /// pass opens it once its enrollment verdict puts the grant on the nest,
    /// and a non-holder, which runs no pass, re-reads the shared slot's latch
    /// that the holder writes. Never closes again: a revoked grant is the
    /// supervisor's to meet, not a reason to stop dialling a connection that
    /// was once allowed.
    pub fn subscribe_grant_registered(&self) -> watch::Receiver<bool> {
        self.grant_registered.subscribe()
    }

    /// Report that a record's **body was handed to a visible view** — the T1
    /// browse trigger's app-side half ([`crate::observation_intake`], which
    /// owns the whole rule downstream of this call: classification, coordinate
    /// resolution, dedup, the class-2 put).
    ///
    /// This is the **only** thing an app contributes to the browse seen-set,
    /// and it is the one fact shared Rust cannot know. Two things follow, both
    /// load-bearing:
    ///
    /// - **Report display, never list membership.** A caller that can't tell
    ///   "realized in the buffer" from "on screen" is calling from the wrong
    ///   place — T1 names list-buffer transit, overscan and prefetch as
    ///   non-observations, and no rule downstream can recover the distinction.
    /// - **Reporting the same record twice is free.** The intake dedups against
    ///   the merged entry and returns [`ObservationOutcome::AlreadyIn`] without
    ///   publishing, so a shell may report its whole visible set every frame
    ///   rather than maintaining a "what did I already report" mirror.
    ///
    /// Local-first like every other write here: the entry is durable when this
    /// returns — even inside a pass in flight — and the publish step it arms
    /// ships it as soon as no pass is ([`Self::settled`] waits past it).
    pub async fn record_observation(&self, observation: Observation) -> Result<ObservationOutcome> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RecordObservation { observation, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Raise the read marker (`fauna.state.read-marker`) of the fauna-native
    /// channel `channel_id_hex` to `through` — the **monotone raise door**
    /// (`conversation-read-state.md` § The read-marker record → *Who writes
    /// it*). A read-modify-write: the stored marker is joined with the raise
    /// (`ReadMarker::join`, a max-register), and a raise the stored value
    /// already covers writes nothing. `Ok(true)` = the marker moved and the
    /// row is durable locally (the publish step is armed, as a preference
    /// write arms it); `Ok(false)` = already covered.
    ///
    /// Not `put_preference`: that door is the singleton-key latest-wins
    /// path, and a stamped last-writer-wins value is exactly what could move a
    /// marker backwards. Served inside a pass at its yield points: the
    /// read-modify-write never straddles a walk page that merges the same
    /// entry, because nothing between its read and its write yields
    /// (`Cmd::is_local`, the read-marker verdict).
    pub async fn raise_read_marker(&self, channel_id_hex: &str, through: u64) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RaiseReadMarker {
                channel_id_hex: channel_id_hex.to_string(),
                through,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Every fauna-native channel's read position this store holds —
    /// `(channel_id_hex, through)`, the keyed read of `fauna.state.read-marker`
    /// (`conversation-read-state.md` § How the carriers meet the in-memory
    /// set). A channel with no entry is absent (position `0`); an entry under
    /// another rail's keyspace, or one that does not decode, is skipped — a
    /// later build's rail is not this one's to read. A local read.
    pub async fn read_markers(&self) -> Result<Vec<(String, u64)>> {
        Ok(read_positions_of(
            &self
                .states_of_kind(fauna_protocol::merge_policy::KIND_READ_MARKER)
                .await?,
        ))
    }

    /// Wait for a pump pass to complete after the `after`-th, and answer the
    /// completed count then — the event a consumer re-reads a projection on
    /// when the plane has no per-kind change feed (`conversation-read-state.md`
    /// § The read-marker record → *How the manager reaches the plane*). Pair
    /// it with [`Self::pump_cycles`] for the baseline. Waits forever on a
    /// runtime that runs no pass ([`Self::is_engine_holder`] `false`) — that
    /// runtime's changes arrive through [`Self::data_version`] instead.
    pub async fn pass_completed_after(&self, after: u64) -> u64 {
        self.cycles.completed_after(after).await
    }

    /// This runtime's change generation: how many runs of its own pump have
    /// changed an entry a read can answer (`PumpCycles`' `generation` field
    /// owns what moves it). A plain atomic read, safe on a state-provider
    /// path. Pair it with [`Self::changed_after`] for the baseline; a store
    /// consumer reads it through the one shared watch
    /// (`fauna_account_seams::store_change`), never on its own.
    pub fn change_generation(&self) -> u64 {
        self.cycles.change_generation()
    }

    /// Wait for the change generation to move past `after`, and answer it
    /// then — the own-pump source of the store-change notice
    /// (`account-runtime.md` § Multi-instance concurrency → *A
    /// runtime's own pump is a source of the notice too*). Waits forever on
    /// a runtime whose pump changes nothing; another connection's commits
    /// arrive through [`Self::data_version`] instead.
    pub async fn changed_after(&self, after: u64) -> u64 {
        self.cycles.changed_after(after).await
    }

    /// Wake the pump for one scope. In production the pump's own push arm
    /// feeds this channel ([`AccountRuntimeParams::pushes`], mapped by
    /// [`nudge_scope_for_push`]); this door is for a caller that holds a wake
    /// the session's push stream does not carry (tests, a peer-leg signal).
    /// Fire-and-forget and coalescing: a full channel means a wake is already
    /// pending, which covers this one — the backstop ticker is the
    /// correctness path either way.
    pub fn nudge_scope(&self, scope: impl Into<String>) {
        match self.nudge.try_send(scope.into()) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {} // a wake is pending
            Err(mpsc::error::TrySendError::Closed(_)) => {
                tracing::debug!("account runtime nudge after shutdown — dropped");
            }
        }
    }

    /// Run one full pump pass now (reconcile + publish) and return
    /// what it did. The ticker's work on demand — also the latency-free
    /// barrier the tier_1 tests sequence on (e2e convention 14: a poke, not
    /// a sleep).
    pub async fn reconcile_now(&self) -> Result<PumpReport> {
        self.reconcile_now_walking(Prompt::Unprompted).await
    }

    async fn reconcile_now_walking(&self, fleet_walk: Prompt) -> Result<PumpReport> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::ReconcileNow { reply, fleet_walk })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// Publish this device's unsent rows now and answer whether the bound
    /// nest acknowledged every succession-ledger row it wrote — the
    /// local-write wake's publish step, run on demand and awaited
    /// (`ui/nests.md` § Trust facet — grants → *Record-then-deposit*, the
    /// published form: a grant's `Mint` reaches the nest before its blob).
    /// An `Err` names why a row stays owed: the nest offline or refusing the
    /// push, a rotated writer (the runtime reassembles), the runtime gone.
    pub async fn publish_ledger(&self) -> Result<()> {
        self.publish_own(
            fauna_protocol::merge_policy::KIND_SUCCESSION_LEDGER,
            "the grant log",
        )
        .await
    }

    /// Publish this device's unsent rows now and answer whether the bound
    /// nest acknowledged every mail-custody row it wrote — the rotation's
    /// barrier before a nest write that leans on a custody row
    /// (`mail-credentials.md` § Hard revoke → *Published before the nest
    /// moves*). An `Err` names why a row stays owed, as
    /// [`Self::publish_ledger`]'s does.
    pub async fn publish_mail(&self) -> Result<()> {
        self.publish_own(fauna_protocol::merge_policy::KIND_MAIL, "the mail rows")
            .await
    }

    /// This assembly's [`ServeStoreFacts`] — what a second connection to
    /// the store opens from (the share plane's group feed). `None` until the
    /// native host has seated them, and on a host that seats none.
    pub fn serve_store_facts(&self) -> Option<ServeStoreFacts> {
        self.serve_store.current()
    }

    /// Register a [`SecondConnection`] opened from
    /// [`Self::serve_store_facts`], on every clone of this handle. Closed
    /// registrations are pruned here, so a consumer that re-opens (a re-bind,
    /// a rotated writer) does not grow the list.
    pub fn register_second_connection(&self, connection: SecondConnection) {
        if let Ok(mut opened) = self.serve_store.opened.lock() {
            opened.retain(|c| !c.is_closed());
            opened.push(connection);
        }
    }

    /// Release every registered [`SecondConnection`] and answer the futures
    /// its closes resolve through, each named — what the shared stop awaits,
    /// bounded, AFTER [`Self::shutdown`]: the consumers' own holders let go
    /// only once they see [`Self::closed`], so the runtime's receipt cannot
    /// cover them without a deadlock. Idempotent: a second stop of the same
    /// runtime releases nothing more and waits on the same closes.
    pub fn release_second_connections(&self) -> Vec<(&'static str, SecondConnectionClose)> {
        let Ok(mut opened) = self.serve_store.opened.lock() else {
            return Vec::new();
        };
        opened.retain(|c| !c.is_closed());
        opened
            .iter_mut()
            .map(|c| {
                c.release();
                (c.what(), c.close())
            })
            .collect()
    }

    /// Seat the holder reach [`Self::walk_fleet`] hands a non-holder's walk
    /// to, on every clone of this handle — the host's act after start
    /// ([`HolderWalkSeat`]). A later seat replaces an earlier one.
    pub fn seat_holder_walk(&self, reach: Arc<dyn HolderWalk>) {
        if let Ok(mut seat) = self.holder_walk.0.lock() {
            *seat = Some(reach);
        }
    }

    /// Walk the fleet scope now and answer whether THIS call's walk landed —
    /// the mail refresh's barrier before it re-seals under a custody the
    /// nest's published recipient key says is behind (`mail-credentials.md`
    /// § Hard revoke → *Published before the nest moves*, the stale-sibling
    /// rule). It runs a full pass ([`Self::reconcile_now`]). A runtime that
    /// pumps none — another process on this device holds the engine role —
    /// hands the walk to the holder reach its host seated
    /// ([`Self::seat_holder_walk`]) and answers that walk's outcome, the rows
    /// it walked then read from the store the two share; with no reach seated
    /// it answers the role refusal. A pass cut for a reassembly and a pass
    /// whose fleet walk failed answer an `Err` — nothing was walked.
    pub async fn walk_fleet(&self) -> Result<()> {
        let report = self.reconcile_now_walking(Prompt::Awaited).await?;
        if report.fleet_rewalk.is_some() || report.fleet_walk.is_some() {
            return Ok(());
        }
        if report.skipped_non_holder {
            // The holder walks for us and we read the store the two share
            // afterwards — the single-writer contract untouched
            // (`account-runtime.md` § Multi-instance concurrency → *A
            // non-holder's awaited fleet walk reaches the holder*).
            let Some(reach) = self.holder_walk.current() else {
                anyhow::bail!("another process on this device holds the engine role");
            };
            reach.walk_fleet_for_non_holder().await.map_err(|why| {
                anyhow::anyhow!(
                    "another process on this device holds the engine role, and its walk did not land: {why}"
                )
            })?;
            tracing::info!(
                "walk_fleet: the engine holder walked the fleet scope for this non-holder"
            );
            return Ok(());
        }
        if report.stale_writer {
            anyhow::bail!("the account runtime reassembled before the walk");
        }
        anyhow::bail!(
            "the fleet walk did not land: {}",
            if report.errors.is_empty() {
                "no walk ran".to_string()
            } else {
                report.errors.join("; ")
            }
        )
    }

    /// The awaited publish's one door. A fleet publish refused for its
    /// coordinate (`stale_writer_seq`) is the nest's final word, and only the
    /// walk reads what it means (refinement 11 → *a refused row's relay
    /// residue*): a replay is settled by the own echo, which advances the slot
    /// over the row the nest holds; a burn by the walk's burnt verdict, whose
    /// rotation re-authors the value under the successor. So such a refusal
    /// is not this call's answer. The walk is taken through
    /// [`Self::walk_fleet`] (this runtime's own pass, or the engine holder's
    /// walk for a non-holder, the app beside its sync agent, whose publish of
    /// the same journal is the commonest cause), and the publish is asked
    /// once more. Its answer is the call's.
    async fn publish_own(&self, kind: &'static str, what: &'static str) -> Result<()> {
        match self.publish_own_step(kind, what).await? {
            Ok(()) => Ok(()),
            Err(owed) if owed.coordinate_refused => {
                tracing::info!(
                    "awaited publish of {what}: the nest refused a row's coordinate — taking the \
                     walk's verdict before answering ({})",
                    owed.text
                );
                self.walk_fleet().await.map_err(|walk| {
                    anyhow::anyhow!(
                        "{}; the walk that reads the refusal did not land: {walk:#}",
                        owed.text
                    )
                })?;
                self.publish_own_step(kind, what)
                    .await?
                    .map_err(|owed| anyhow::anyhow!(owed.text))
            }
            Err(owed) => Err(anyhow::anyhow!(owed.text)),
        }
    }

    async fn publish_own_step(
        &self,
        kind: &'static str,
        what: &'static str,
    ) -> Result<std::result::Result<(), OwnRowsOwed>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::PublishOwn { kind, what, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))
    }

    /// The registration chain moved (a kit ceremony created or replaced the
    /// RecoveryKey): carry it to every linked nest now, not at the next full
    /// pass (`identity-succession.md` § Enforcement on the home nest → *Every
    /// nest the identity is linked to*, clause (b)). Fire-and-forget: it
    /// queues a [`Self::reconcile_now`] whose reply nobody reads — a pass
    /// already runs the secondary leg's chain step per linked nest, so the
    /// wake needs no narrower command. A wake that cannot be queued (the
    /// command channel is full or the runtime is gone) is dropped: a nest the
    /// wake did not reach is owed until the next pass, which the backstop
    /// and every reconnect already run. Callable from sync code; it never
    /// awaits.
    pub fn registration_chain_moved(&self) {
        wake_chain_carry(&self.cmd);
    }

    /// The explicit pass barrier: resolves once no pass is in flight — the
    /// prologue included — and every command sent before it has been served.
    /// [`AccountStoreRuntime::start`] returns at assembly and the prologue
    /// runs after it, and a local command's round trip proves nothing about
    /// that pass (it is served inside it), so a caller that must sequence
    /// behind the prologue — a conformance test asserting what a later pass
    /// did — awaits this. Pass-bound by construction: it is parked with the
    /// other pass-bound commands and answered in arrival order between
    /// passes. (`reconcile_now` is a barrier too, and runs a pass of its
    /// own.) Resolves at once for a handle whose runtime is already gone.
    pub async fn settled(&self) {
        let (reply, rx) = oneshot::channel();
        if self.cmd.send(Cmd::Settled { reply }).await.is_ok() {
            let _ = rx.await;
        }
    }

    /// Deterministic teardown (account switch, quit-time drop, a superseded
    /// assembly): the store thread finishes its current step, drops the
    /// store, and exits. Idempotent — a second call reports success on the
    /// closed channel. **The machine stays enrolled**: its writer key and
    /// grant survive in the slot and on the nest, which is right whenever
    /// the slot survives too. A sign-out — the all-accounts erase — is
    /// [`Self::shutdown_for_sign_out`].
    /// Tell this runtime that a runtime of its store it displaced has been
    /// stopped — the host's supersession, in-process (`account-runtime.md`
    /// § Multi-instance concurrency → *A supersession hands the engine role
    /// over*). A non-holder re-tries the engine election at once, through its
    /// backstop tick's path (on a win the tick's catch-up pass runs); a holder
    /// ignores it. Fire-and-forget: a runtime already gone has nothing to take.
    pub async fn engine_role_vacated(&self) {
        let _ = self.cmd.send(Cmd::EngineRoleVacated).await;
    }

    pub async fn shutdown(&self) {
        let (reply, rx) = oneshot::channel();
        if self.cmd.send(Cmd::Shutdown { reply }).await.is_ok() {
            let _ = rx.await;
        }
    }

    /// Stage the durable intent to remove `removal.targets` with nest row
    /// `removal.row` — after [`Self::resolve_fleet_removal`], **before**
    /// `fauna.sync.devices.delete` (`crate::fleet_removal` § The completion
    /// rule owns the lifecycle). An error means nothing persisted: the caller
    /// must not delete, since a removal it cannot promise to finish is the
    /// leak this closes.
    pub async fn stage_fleet_removal(&self, removal: PendingFleetRemoval) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::StageFleetRemoval { removal, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Settle a staged removal on what the nest deletion came to: `Gone`
    /// journals every `Removed` row and then clears the intent, `Kept` clears
    /// it unwritten, `Unknown` leaves it for the pump's reconcile. An error
    /// (this call could not reach the runtime, a write failed) is worth
    /// showing but loses nothing: the intent is still staged, and the next
    /// full pass of whichever process pumps finishes it with no user gesture.
    pub async fn settle_fleet_removal(
        &self,
        removal: PendingFleetRemoval,
        outcome: NestDeletion,
    ) -> Result<()> {
        let wrote_rows = matches!(outcome, NestDeletion::Gone);
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::SettleFleetRemoval {
                removal,
                outcome,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        let settled = rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        // A `Gone` settle journals its rows even when it then fails.
        if wrote_rows {
            self.owe_holder_pass_for_removal();
        }
        settled
    }

    /// A `Removed` row this runtime just wrote severs nothing until the
    /// engine holder's withdrawal snapshot re-derives, at its next pass
    /// (`account-sync-plane.md` § The admission seam → *Validity and
    /// severance*). Beside a co-located agent that holder is the agent, whose
    /// next pass may be a whole backstop tick away, so the write asks for it
    /// now — through the same owed-pass watch the host's
    /// `holder_yield::spawn_holder_pass_owed_nudge` forwards to the agent.
    fn owe_holder_pass_for_removal(&self) {
        self.cycles.owe_holder_pass();
    }

    /// Which fleet members removing nest row `row` must exclude — the devices
    /// page asks this **before** `fauna.sync.devices.delete`, so a refusal
    /// leaves the row in place to retry from. Resolved from client-held truth
    /// alone (`fauna_core::fleet_removal` owns the rule; `crate::fleet_removal`
    /// gathers the facts): the verified fleet view, each member's own sealed
    /// row statement, this device's id and enrolled row. `claimed` — the
    /// principal the nest put on the row — is only a claim to check. A runtime
    /// that is not up answers [`FleetRemovalRefusal::Unavailable`] rather than
    /// "nothing to remove": skipping the fleet leg is the leak.
    pub async fn resolve_fleet_removal(
        &self,
        row: impl Into<String>,
        claimed: Option<[u8; 32]>,
    ) -> Result<Vec<[u8; 32]>, FleetRemovalRefusal> {
        let gone = || FleetRemovalRefusal::Unavailable(RUNTIME_GONE.to_string());
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::ResolveFleetRemoval {
                row: row.into(),
                claimed,
                reply,
            })
            .await
            .map_err(|_| gone())?;
        rx.await.map_err(|_| gone())?
    }

    /// The Devices page's read of the **member-addressed door** (clause (4),
    /// *A disagreement is the user's to settle*): this device's own fleet id
    /// — the fingerprint the page shows on this device's own row — and every
    /// verified member other than it that no roster row accounts for, each
    /// with the enrollment instant its own record asserts. `roster` is every
    /// nest row the page lists, as `(row id, claimed principal)`. Derived from
    /// client-held truth alone by the same rule the row gesture resolves with
    /// (`fauna_core::fleet_removal::unaccounted_members`; `crate::fleet_removal`
    /// gathers the facts): a member is listed exactly when no row gesture
    /// removes it and it alone. A local read.
    pub async fn unaccounted_fleet_members(
        &self,
        roster: Vec<(String, Option<[u8; 32]>)>,
    ) -> Result<FleetMembersView> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::UnaccountedFleetMembers { roster, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// e2e-only: where this replica's `fauna.state.escrow-wrap` rows sit on
    /// the fleet feed — each live row's logical key, the blinded item key the
    /// nest knows it by, and the writers whose relay copies this replica holds
    /// there. The recovery-kit let-go journey reads it before the account's
    /// one device signs out, so the nest can stage the holder that no longer
    /// has the wrap — the plane's copy included (`fleet-scope-reclamation.md`
    /// § *Fleet-scope reclamation*, clause (3)(j), the third road). A local
    /// read; gated (convention 15 rule (a)) like every e2e reader.
    #[cfg(any(debug_assertions, feature = "e2e-agent"))]
    pub async fn escrow_wrap_coordinates(&self) -> Result<Vec<EscrowWrapCoordinate>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::EscrowWrapCoordinates { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The fleet ids this replica's merged device-set state excludes
    /// (`fleet_removal::removed_device_ids` over this runtime's store and
    /// `GenerationTrust`). The custody witness's mint reads it through the
    /// ceremony's registry-writer seam. A local read.
    pub async fn removed_device_ids(&self) -> Result<std::collections::HashSet<[u8; 32]>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RemovedDeviceIds { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Every fleet id `actor`'s verified fleet view names — members and
    /// removed ids alike (`fleet_removal::fleet_device_ids`) — read by the
    /// device that runs a succession ceremony, before it switches, and
    /// recorded in its registry's predecessor row as the departed devices the
    /// successor attests (`crate::departed_fleet::record_departed_fleet`;
    /// `succession-aftermath.md` § Re-key scope → *Predecessor devices are
    /// departed devices*). Refused unless this
    /// runtime serves `actor`: a host's runtime slot holds whichever account
    /// is live, and another account's fleet is never this predecessor's. A
    /// local read.
    pub async fn fleet_device_ids(
        &self,
        actor: fauna_core::identity::ActorId,
    ) -> Result<Vec<[u8; 32]>> {
        if self.ledger_identity.as_ref().map(|i| i.self_actor) != Some(actor) {
            anyhow::bail!("this runtime does not serve the account whose fleet was asked for");
        }
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::FleetDeviceIds { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// The member-addressed door's one leg: the user picked `member` by its
    /// fleet id (`device-member-remove-button`), and that id is the target —
    /// no nest input, so a hostile nest cannot aim it; no row statement read,
    /// so the member cannot veto it. Resolved by
    /// `fauna_core::fleet_removal::resolve_member_removal` (this device's own
    /// id → `OwnDevice`; an id the fleet view does not verify → `NotAMember`;
    /// an id already removed writes nothing and answers `Ok`) and written
    /// through `fleet_removal::write_removed`, the honest writer `settle` and
    /// `complete_pending` share.
    /// Nothing to stage: no nest row is chosen, so there is no nest deletion
    /// to bracket — a failed write answers [`FleetRemovalRefusal::Unavailable`]
    /// and the member stays listed to retry from. A runtime that is not up
    /// answers `Unavailable` too.
    pub async fn remove_fleet_member(&self, member: [u8; 32]) -> Result<(), FleetRemovalRefusal> {
        let gone = || FleetRemovalRefusal::Unavailable(RUNTIME_GONE.to_string());
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RemoveFleetMember { member, reply })
            .await
            .map_err(|_| gone())?;
        let removed = rx.await.map_err(|_| gone())?;
        if removed.is_ok() {
            self.owe_holder_pass_for_removal();
        }
        removed
    }

    /// Retire this machine's enrollment nest-side, then [`Self::shutdown`] —
    /// the teardown a **sign-out** runs, and only a sign-out
    /// (`sync-agent-credentials.md` § Credential model → *The signed-out
    /// reconcile*, the nest-side leg).
    ///
    /// **Why the ordering, and why it is one call.** The retirement needs
    /// two things a sign-out is about to destroy: the writer key, which the
    /// erase that follows sweeps from the slot, and an authenticated session
    /// of the account, which the app drops with the window. Both live in the
    /// running runtime, so the retirement rides its last command before the
    /// store closes. It is a proof-of-possession revoke by the key itself
    /// (`fauna_client_sync::build_grant_revoke_request`), which authorizes
    /// nothing new — the key already mints bearers — and can only destroy
    /// this machine's own credential.
    ///
    /// **Never on an account switch.** A switch keeps the slot, so the key
    /// it holds will be loaded again at the next sign-in as this account;
    /// tombstoning it would make that sign-in a *removed-from-account*
    /// state ([`EnrollmentPass::RemovedFromAccount`]) and cost a successor
    /// mint for an ordinary switch. The reason is the caller's to state
    /// (`fauna_client_account_runtime::StopReason`), never inferred here.
    ///
    /// Bounded ([`ENROLLMENT_RETIRE_BUDGET`]) and best-effort: a nest that
    /// cannot be reached, or lacks the kind, answers
    /// [`EnrollmentRetirement::Deferred`] and the shutdown runs regardless —
    /// the user asked to be signed out.
    ///
    /// **Never behind a pass.** The retirement is a pass-bound command
    /// (`Cmd::is_local`): it ends the principal's sessions, so it is parked
    /// until the pass in flight ends — which, for a sign-out landing just
    /// after a sign-in, is the prologue, the longest pass there is. So the
    /// sign-out raises its claim first, and the pass is cut
    /// [`SIGN_OUT_PASS_GRACE`] later at its next yield point — every unit of
    /// local work in a pass ends in one (`pass_breath`) — and the retirement
    /// then runs within the stop.
    pub async fn shutdown_for_sign_out(&self) -> EnrollmentRetirement {
        self.raise_pass_cut();
        let (reply, rx) = oneshot::channel();
        let retirement = if self.cmd.send(Cmd::RetireEnrollment { reply }).await.is_ok() {
            rx.await
                .unwrap_or_else(|_| EnrollmentRetirement::Deferred(RUNTIME_GONE.into()))
        } else {
            EnrollmentRetirement::Deferred(RUNTIME_GONE.into())
        };
        self.shutdown().await;
        retirement
    }

    /// [`Self::shutdown`] that does not wait out the pass in flight: the pass
    /// is cut [`SIGN_OUT_PASS_GRACE`] after the request, at its next yield
    /// point — the cut [`Self::shutdown_for_sign_out`] makes, without its
    /// enrollment retirement — and the store then closes.
    ///
    /// For a host dismissed while another process waits on the store being
    /// released: the sync agent's mount on an un-provision, after which the
    /// app erases that store (a sign-out) or mounts it afresh (a switch),
    /// holding a bounded receipt for it (`apps/sync-agent.md` § Control plane
    /// split → *The `UnprovisionCapability` reply is a receipt*). A pass whose
    /// nest is unreachable runs for most of a minute — every nest-backed step
    /// pays its own deadline (measured 2026-11-04 on windows: 55 s, each step
    /// about 5 s) — and a plain shutdown parks behind all of it. The cut is a
    /// crash at an await point, which the store survives by construction
    /// ([`SIGN_OUT_PASS_GRACE`]'s doc); what the pass had not sent stays owed
    /// to the next pass of whichever process holds the engine, and a pass
    /// that ends within the grace still drains whole.
    pub async fn shutdown_cutting_the_pass(&self) {
        self.raise_pass_cut();
        self.shutdown().await;
    }

    /// Raise the claim every pass is cut by, [`SIGN_OUT_PASS_GRACE`] after it.
    /// The first request wins: a second stop of the same runtime (the host's
    /// superseded arm racing its teardown) must not move the cut.
    fn raise_pass_cut(&self) {
        self.sign_out.send_if_modified(|requested| {
            let first = requested.is_none();
            if first {
                *requested = Some(now_ms());
            }
            first
        });
    }

    /// The dead generations of this account's fleet scope — each keyed by no
    /// device, listed in no verified member's reach and wrapped by no holder
    /// — with its mint stamp and live-row count: what the Settings
    /// recovery-kit section renders its let-go from, only while this answers
    /// non-empty (`crate::generation_let_go`; `fleet-scope-reclamation.md`
    /// § *Fleet-scope reclamation*, clause
    /// (3)(j)). Pass-bound: it may ask the holder.
    pub async fn dead_generations(&self) -> Result<Vec<crate::generation_let_go::DeadGeneration>> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::DeadGenerations { reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Let go of `generations` — the user's confirmed act, and the only
    /// caller there is: the dead read is re-checked first, and a generation
    /// that no longer reads dead is reported refused and left untouched
    /// (`crate::generation_let_go::let_go`). Idempotent; a repeat finishes
    /// what a deferred retire left. Pass-bound.
    pub async fn let_go(
        &self,
        generations: std::collections::BTreeSet<[u8; 32]>,
    ) -> Result<crate::generation_let_go::LetGoReport> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::LetGo { generations, reply })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Restore from the custodian NEST at `url` — the user's gesture, whatever
    /// the own nest's state, never standing (`account-replica-posture.md`
    /// § Replica posture → *Corollary — the cold device*; the surface is
    /// `ui/nests.md` § Trust facet — restore from a custodian nest). One dial
    /// path with the pump's registry arm: the URL policy, the revocation view
    /// for an address a custody row names, the custodied-fleet handshake, the
    /// pull-only walk of both account-state planes, then the content scopes
    /// derived after them. `Ok` carries every outcome the user is told, a
    /// refusal included; `Err` is a host that cannot dial (no enrollment
    /// witness yet, a host with no custodian leg) or a store failure.
    /// Pass-bound.
    pub async fn restore_from_custodian(
        &self,
        url: impl Into<String>,
    ) -> Result<crate::host_legs::CustodianRestoreOutcome> {
        let (reply, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::RestoreFromCustodian {
                url: url.into(),
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?;
        rx.await.map_err(|_| anyhow::anyhow!(RUNTIME_GONE))?
    }

    /// Resolves once the runtime has shut down — the store thread exited and
    /// dropped its command receiver — so a task serving this account can end
    /// on the *event* rather than discover it at its next tick
    /// (`share_glue::run` selects on it beside its cadence). Resolves at once
    /// for a handle whose runtime is already gone.
    pub async fn closed(&self) {
        self.cmd.closed().await
    }

    /// [`Self::closed`] as a reading: whether this handle's runtime has shut
    /// down already. What a task following the process's CURRENT runtime
    /// across a re-mount checks a slot's handle with, so it never re-runs on
    /// the one that just ended.
    pub fn is_closed(&self) -> bool {
        self.cmd.is_closed()
    }
}

/// The ceremony driver's registry-row seam (
/// `fauna_client_capabilities::custody_ceremony::drive_ceremonies`),
/// implemented directly on the runtime handle so every app wires the door
/// with zero per-app glue (priority #1): a put is the typed store-thread
/// door above, and a refusal (no generation tip resolves yet; runtime gone)
/// answers `false` — the driver keeps the row owed and retries.
impl fauna_client_capabilities::custody_ceremony::CustodyRegistryWriter for AccountStoreHandle {
    async fn put_custodian_endpoints(
        &self,
        value: &fauna_core::custodian_endpoints::CustodianEndpoints,
    ) -> bool {
        match AccountStoreHandle::put_custodian_endpoints(self, value.clone()).await {
            Ok(_) => true,
            Err(e) => {
                tracing::debug!("custodian-endpoints row put owed: {e:#}");
                false
            }
        }
    }

    async fn put_custodies_held(&self, value: &fauna_core::custodies_held::CustodyHeld) -> bool {
        match AccountStoreHandle::put_custodies_held(self, value.clone()).await {
            Ok(_) => true,
            Err(e) => {
                tracing::debug!("custodies-held row put owed: {e:#}");
                false
            }
        }
    }

    /// The witness's exclusion list: this device's own verified fleet view.
    /// A read that fails (no trust derived yet, runtime gone) answers empty —
    /// the mint never waits on it.
    async fn removed_device_ids(&self) -> Vec<[u8; 32]> {
        match AccountStoreHandle::removed_device_ids(self).await {
            Ok(set) => set.into_iter().collect(),
            Err(e) => {
                tracing::debug!(
                    "custody witness: fleet view underived, empty exclusion list: {e:#}"
                );
                Vec::new()
            }
        }
    }
}

impl AccountStoreHandle {
    fn ledger_identity(&self) -> Result<&LedgerIdentity, fauna_client_config::StoreError> {
        self.ledger_identity.as_deref().ok_or_else(|| {
            fauna_client_config::StoreError::Load(
                "succession ledger: this runtime's account id did not decode".into(),
            )
        })
    }
}

/// The succession-ledger seam (`fauna_client_config::SuccessionLedgerStore`),
/// implemented directly on the runtime handle so every app wires it with zero
/// per-app glue (priority #1), exactly as [`CustodyRegistryWriter`] above: a
/// read is the handle's READ fold as this runtime's identity sees it, a write
/// is the door's per-row join with this runtime's attested signer set, and a
/// door refusal (no generation tip resolves yet, an unattested event, a forked
/// chain; the runtime gone) surfaces as `StoreError::Save` — the caller's leg
/// stays owed.
///
/// [`CustodyRegistryWriter`]: fauna_client_capabilities::custody_ceremony::CustodyRegistryWriter
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_config::SuccessionLedgerStore for AccountStoreHandle {
    fn self_actor(&self) -> Result<fauna_core::identity::ActorId, fauna_client_config::StoreError> {
        Ok(self.ledger_identity()?.self_actor)
    }

    async fn load(
        &self,
    ) -> Result<fauna_core::succession_ledger::SuccessionLedger, fauna_client_config::StoreError>
    {
        let identity = self.ledger_identity()?;
        self.succession_ledger(identity.self_actor)
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn merge(
        &self,
        replica: fauna_core::succession_ledger::SuccessionLedger,
    ) -> Result<fauna_core::succession_ledger::SuccessionLedger, fauna_client_config::StoreError>
    {
        let identity = self.ledger_identity()?;
        self.merge_succession_ledger(identity.self_actor, replica, identity.attested.clone())
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn publish_ledger(&self) -> Result<(), fauna_client_config::StoreError> {
        AccountStoreHandle::publish_ledger(self)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn repoint(
        &self,
        retired: fauna_core::identity::ActorId,
    ) -> Result<bool, fauna_client_config::StoreError> {
        let identity = self.ledger_identity()?;
        self.repoint_succession_ledger(retired, identity.self_actor)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    /// Crosses the read gate first (`account-client-lifecycle.md` § The
    /// client-side lifecycle → *The first listing*, clause (3)): the raise
    /// derives its mark writes from the ledger's live grants, and a
    /// successor's never-listed store holds none of the predecessor's, so an
    /// ungated raise marked nothing and the aftermath's re-mint, which reads
    /// after it in the same pass, found nothing owed — leaving the inherited
    /// grant live and unraised once the listing landed. Refused as not ready
    /// instead, the pass's ledger legs stay owed. The plain `load` stays
    /// ungated: the facet renders what it holds and a ledger write is a join.
    async fn raise_grant_marks(
        &self,
        predecessor: fauna_core::identity::ActorId,
    ) -> Result<bool, fauna_client_config::StoreError> {
        let identity = self.ledger_identity()?;
        super::handle_source::read_gate(self, fauna_protocol::merge_policy::KIND_SUCCESSION_LEDGER)
            .await
            .map_err(super::handle_source::ScopeNotReady::into_load)?;
        AccountStoreHandle::raise_grant_marks(self, identity.self_actor, predecessor)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }
}

/// The remembered-import-source seam
/// (`fauna_client_config::MailImportSourceStore`), on the runtime handle like
/// the kind-manifest seam below.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_config::MailImportSourceStore for AccountStoreHandle {
    async fn load(
        &self,
    ) -> Result<
        Option<fauna_core::mail_import_source::RememberedImportSource>,
        fauna_client_config::StoreError,
    > {
        self.mail_import_source()
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn save(
        &self,
        next: Option<fauna_core::mail_import_source::RememberedImportSource>,
    ) -> Result<(), fauna_client_config::StoreError> {
        self.write_mail_import_source(next)
            .await
            .map(|_| ())
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }
}

/// The kind-manifest seam (`fauna_client_config::KindManifestStore`),
/// implemented directly on the runtime handle like the ledger seam above, so
/// the consent-time mint runs over it with zero per-app glue.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_config::KindManifestStore for AccountStoreHandle {
    async fn admitted_kinds(
        &self,
    ) -> Result<fauna_protocol::merge_policy::AdmittedKinds, fauna_client_config::StoreError> {
        AccountStoreHandle::admitted_kinds(self)
            .await
            .map(|overlay| overlay.kinds)
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn publish(
        &self,
        client_id: &str,
        manifest: &fauna_protocol::kind_manifest::VerifiedManifest,
        admitted_at_ms: i64,
    ) -> Result<(), fauna_client_config::StoreError> {
        self.write_kind_manifest(client_id, manifest, admitted_at_ms)
            .await
            .map(|_| ())
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }
}

/// The deployment-seed custody seam
/// (`fauna_client_config::DeploymentSeedStore`), implemented directly on the
/// runtime handle for the same reason as the ledger seam above: the custody
/// leg and the plane rotation drive run over it with zero per-app glue. A
/// read is the handle's fold, a write the door's per-row join, and a door
/// refusal (no generation tip resolves yet; an entry the plane would refuse;
/// the runtime gone) surfaces as `StoreError::Save` — the caller's write
/// stays owed.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_config::DeploymentSeedStore for AccountStoreHandle {
    async fn seeds(
        &self,
    ) -> Result<Vec<fauna_core::data::DeploymentSeedEntry>, fauna_client_config::StoreError> {
        self.deployment_seeds()
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn merge_seeds(
        &self,
        replica: Vec<fauna_core::data::DeploymentSeedEntry>,
    ) -> Result<Vec<fauna_core::data::DeploymentSeedEntry>, fauna_client_config::StoreError> {
        self.merge_deployment_seeds(replica)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn seed_published(
        &self,
        nest_actor_id: [u8; 32],
    ) -> Result<bool, fauna_client_config::StoreError> {
        self.deployment_seed_published(nest_actor_id)
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }
}

/// The period-key store seam (`fauna_client_subscriptions::PeriodKeyStore`),
/// implemented directly on the runtime handle so every app wires the custody
/// with zero per-app glue (priority #1), exactly as the ledger seam above: a
/// read is the handle's READ fold, a write the door's per-row join, a settle
/// the door's settle; a refusal (no generation tip resolves yet, a row that
/// will not decode, the runtime gone) surfaces as a `StoreError` — never as
/// an empty custody.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_subscriptions::PeriodKeyStore for AccountStoreHandle {
    async fn custody(
        &self,
    ) -> Result<fauna_core::data::SubscriptionsConfig, fauna_client_config::StoreError> {
        self.subscriptions()
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn merge_custody(
        &self,
        replica: fauna_core::data::SubscriptionsConfig,
    ) -> Result<fauna_core::data::SubscriptionsConfig, fauna_client_config::StoreError> {
        self.merge_subscriptions(replica)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn settle_removal(
        &self,
        removal: fauna_core::data::PendingRemoval,
    ) -> Result<fauna_core::data::SubscriptionsConfig, fauna_client_config::StoreError> {
        self.settle_pending_removal(removal)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }
}

/// The custody-ceremony seam
/// (`fauna_client_config::CustodyCeremonyStore`), implemented directly on the
/// runtime handle for the same reason as the ledger seam above: the ceremony
/// drive, its conversations sink and the custody acts run over it with zero
/// per-app glue, and web's core chunk serves it across the account port. A
/// read is the handle's fold, a write the door's per-record join; a door
/// refusal (no generation tip resolves yet; the runtime gone) surfaces as
/// `StoreError::Save` — the caller's write stays owed.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_config::CustodyCeremonyStore for AccountStoreHandle {
    async fn custody(
        &self,
    ) -> Result<fauna_core::custody_ceremony::CustodyConfig, fauna_client_config::StoreError> {
        AccountStoreHandle::custody(self)
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn merge_custody(
        &self,
        replica: fauna_core::custody_ceremony::CustodyConfig,
    ) -> Result<fauna_core::custody_ceremony::CustodyConfig, fauna_client_config::StoreError> {
        AccountStoreHandle::merge_custody(self, replica)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn merge_custody_background(
        &self,
        replica: fauna_core::custody_ceremony::CustodyConfig,
    ) -> Result<fauna_core::custody_ceremony::CustodyConfig, fauna_client_config::StoreError> {
        AccountStoreHandle::merge_custody_background(self, replica)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }
}

/// The followed-folders seam (`fauna_client_config::FollowsStore`),
/// implemented directly on the runtime handle for the same reason as the
/// custody-ceremony seam above: the follow recipes and the followed-folders
/// source run over it with zero per-app glue, and web's core chunk serves it
/// across the account port. A read is the handle's fold, a write one row
/// through the door; a door refusal (no generation tip resolves yet; the
/// runtime gone) surfaces as `StoreError::Save`.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_config::FollowsStore for AccountStoreHandle {
    async fn follows(
        &self,
    ) -> Result<fauna_core::data::FollowsConfig, fauna_client_config::StoreError> {
        AccountStoreHandle::follows(self)
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn put_follow(
        &self,
        follow: fauna_core::data::FollowedFolder,
    ) -> Result<bool, fauna_client_config::StoreError> {
        AccountStoreHandle::put_follow(self, follow)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn unfollow(
        &self,
        home_nest_url: String,
        folder_id: i64,
    ) -> Result<bool, fauna_client_config::StoreError> {
        AccountStoreHandle::unfollow(self, home_nest_url, folder_id)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }
}

/// **The mail custody seam, served by the runtime's own doors** — the
/// `fauna.state.mail` READ fold and the four per-row writes
/// (`crate::mail_rows` owns the mechanics). A door refusal, the transient
/// no-tip refusal included, surfaces as `StoreError::Save`.
///
/// **A read crosses the read gate** ([`super::handle_source::read_gate`]),
/// here on the seam so every consumer is covered, whether it holds this
/// handle or the sourced [`super::handle_source::AccountMailStore`] over it:
/// a replica that has never listed the fleet scope, or one that holds rows
/// under a generation it may still be keyed for (the unkeyed hold), would
/// answer an empty custody — a mailbox other devices enabled reading as
/// disabled, which the page then offers to enable and the succession burn
/// reads as "no live credential" — so it is refused as not ready
/// (`StoreError::is_not_ready`) instead. A write needs no gate:
/// it is a read-join-put at the door, so it never loses rows the listing
/// lands later.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_config::MailStore for AccountStoreHandle {
    async fn load(&self) -> Result<fauna_core::data::MailConfig, fauna_client_config::StoreError> {
        super::handle_source::read_gate(self, fauna_protocol::merge_policy::KIND_MAIL)
            .await
            .map_err(super::handle_source::ScopeNotReady::into_load)?;
        self.mail()
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn load_rows(
        &self,
    ) -> Result<fauna_core::mail_rows::MailRows, fauna_client_config::StoreError> {
        super::handle_source::read_gate(self, fauna_protocol::merge_policy::KIND_MAIL)
            .await
            .map_err(super::handle_source::ScopeNotReady::into_load)?;
        self.mail_rows()
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn write_state(
        &self,
        state: fauna_core::mail_rows::MailStateRow,
    ) -> Result<bool, fauna_client_config::StoreError> {
        self.write_mail_state(state)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn write_state_background(
        &self,
        state: fauna_core::mail_rows::MailStateRow,
    ) -> Result<bool, fauna_client_config::StoreError> {
        self.write_mail_state_background(state)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn clear_rotation(
        &self,
        new_msek: fauna_core::secret::SecretArray32,
    ) -> Result<bool, fauna_client_config::StoreError> {
        self.clear_mail_rotation(new_msek)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn put_credential(
        &self,
        credential: fauna_core::data::MailCredential,
    ) -> Result<bool, fauna_client_config::StoreError> {
        self.put_mail_credential(credential)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn mark_wrapped(
        &self,
        credential_id: String,
        fingerprint: fauna_core::data::MsekFingerprint,
    ) -> Result<bool, fauna_client_config::StoreError> {
        self.mark_mail_credential_wrapped(credential_id, fingerprint)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn mark_token_minted(
        &self,
        credential_id: String,
        minted_at: u64,
    ) -> Result<bool, fauna_client_config::StoreError> {
        self.mark_mail_credential_token_minted(credential_id, minted_at)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn revoke(&self, credential_id: String) -> Result<bool, fauna_client_config::StoreError> {
        self.revoke_mail_credential(credential_id)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn retire_generation(
        &self,
        generation: fauna_core::data::PriorMsekRetirement,
    ) -> Result<bool, fauna_client_config::StoreError> {
        self.retire_mail_generation(generation)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn publish(&self) -> Result<(), fauna_client_config::StoreError> {
        self.publish_mail()
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn walk(&self) -> Result<(), fauna_client_config::StoreError> {
        self.walk_fleet()
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }
}

/// The backup-destination state seam (`fauna_client_config::BackupStateStore`)
/// on the runtime handle, for the same reason as the ledger seam above: the
/// Backups page's shared sequences, the trust facet and the succession
/// aftermath's backup legs run over it with zero per-app glue. A read is the
/// handle's fold for one box; a write the door's (the list stamped above the
/// stored row, a mark joined into its row); a door refusal (the row's bounds,
/// no generation tip resolves yet, the runtime gone) surfaces as
/// `StoreError::Save`.
///
/// **A read crosses the read gate** ([`super::handle_source::read_gate`]), as
/// the mail custody's does: the kind is fleet-only and tip-sealed, so a
/// freshly signed-in device — and a successor, whose list its predecessor
/// wrote — holds no row until its first listing lands, and a listed device
/// that has not keyed the account's generation cannot open the row it holds.
/// A read ahead of either would answer an empty list, which the enrollment
/// heal reads as "nothing configured" and the aftermath's `NestBackupKey`
/// re-grant as "nothing owed"; it is refused as not ready
/// (`StoreError::is_not_ready`) instead. A write needs no gate of its own: every list write is
/// `mutate_backup`'s read-edit-write, whose read crossed it.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl fauna_client_config::BackupStateStore for AccountStoreHandle {
    async fn backup_state(
        &self,
        source_nest: [u8; 32],
    ) -> Result<fauna_core::backup_state::BackupState, fauna_client_config::StoreError> {
        super::handle_source::read_gate(self, fauna_protocol::merge_policy::KIND_BACKUP)
            .await
            .map_err(super::handle_source::ScopeNotReady::into_load)?;
        AccountStoreHandle::backup_state(self, source_nest)
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn backup_destination_lists(
        &self,
    ) -> Result<Vec<fauna_core::backup_state::BackupDestinationsRow>, fauna_client_config::StoreError>
    {
        super::handle_source::read_gate(self, fauna_protocol::merge_policy::KIND_BACKUP)
            .await
            .map_err(super::handle_source::ScopeNotReady::into_load)?;
        AccountStoreHandle::backup_destination_lists(self)
            .await
            .map_err(|e| fauna_client_config::StoreError::Load(format!("{e:#}")))
    }

    async fn write_backup_destinations(
        &self,
        source_nest: [u8; 32],
        backup: fauna_core::data::BackupConfig,
    ) -> Result<fauna_core::backup_state::BackupState, fauna_client_config::StoreError> {
        AccountStoreHandle::write_backup_destinations(self, source_nest, backup)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }

    async fn merge_destination_marks(
        &self,
        marks: Vec<fauna_core::data::DestinationUnattestedMark>,
    ) -> Result<Vec<fauna_core::data::DestinationUnattestedMark>, fauna_client_config::StoreError>
    {
        AccountStoreHandle::merge_destination_marks(self, marks)
            .await
            .map_err(|e| fauna_client_config::StoreError::Save(format!("{e:#}")))
    }
}

/// What a local command may touch (`Cmd::is_local`): the store, both
/// planes, the assembly's writer identity and principal slot, the app-fed
/// scope registrations and endpoint facts (every pass reads a snapshot of
/// both, taken at its start) — nothing a pass borrows exclusively, nothing a
/// pass loads at its start and persists at its end.
pub(crate) struct LocalCtx<'a, B: StoreBackend, R: RpcRequester> {
    pub(crate) store: &'a AccountStore<B>,
    pub(crate) plane: &'a AccountStatePlane<'a, B, R>,
    pub(crate) fleet_plane: &'a AccountStatePlane<'a, B, R>,
    pub(crate) trust: &'a crate::generation_tip::GenerationTrust,
    pub(crate) writer_key: &'a SigningKey,
    pub(crate) principal_slot: &'a dyn PrincipalCustody,
    /// Whether this runtime holds the identity seed — what the unkeyed
    /// hold's holder source needs (`crate::unkeyed_hold::HoldContext`).
    pub(crate) seed_holding: bool,
    /// The assembly's bind-leg memory, for the pinned holders' verified
    /// ancestors the holder source counts.
    pub(crate) bind: &'a crate::bind_leg::BindMemo,
    pub(crate) registered: &'a mut Vec<ContentScope>,
    pub(crate) endpoint_facts: &'a mut Option<EndpointFacts>,
    /// Set by a local write: the publish step is owed as soon as no pass is
    /// in flight (the serve loop's top).
    pub(crate) publish_due: &'a mut bool,
    /// Whether a pass (or the publish step) is in flight around this
    /// command — the one case a tip-sealed door put that would mint is
    /// parked rather than served (`Cmd::is_local`, the door-put verdict).
    pub(crate) pass_in_flight: bool,
}

/// How [`serve_local_cmd`] ended: served; the writer was rotated under
/// this process and the caller reassembles (the command was answered with
/// the typed refusal; its caller retries); or — inside a pass only — the
/// command is handed back unserved, to be parked behind the pass.
pub(crate) enum Served {
    Done,
    Reassemble,
    Park(Cmd),
}

/// Serve one local command (`Cmd::is_local`) — inside a pass at one of its
/// yield points, or between passes; the same code either way.
pub(crate) async fn serve_local_cmd<B, R>(cmd: Cmd, local: &mut LocalCtx<'_, B, R>) -> Served
where
    B: StoreBackend,
    R: RpcRequester + Clone,
    R::Error: RpcErrorClass,
{
    /// The typed stale-writer refusal on a local write's answer: reply, then
    /// tell the loop to reassemble (the caller retries).
    fn stale_writer_in<T>(r: &Result<T>) -> bool {
        r.as_ref()
            .err()
            .is_some_and(fauna_account_store::store::is_stale_writer)
    }
    /// A local write's answer: arm the publish step on `publish`, reply,
    /// and reassemble on the typed stale-writer refusal.
    fn wrote<T>(
        r: Result<T>,
        publish: impl FnOnce(&T) -> bool,
        publish_due: &mut bool,
        reply: oneshot::Sender<Result<T>>,
    ) -> Served {
        let stale = stale_writer_in(&r);
        if r.as_ref().is_ok_and(publish) {
            *publish_due = true;
        }
        let _ = reply.send(r);
        if stale {
            tracing::info!(
                "account runtime: writer rotated under this process — \
                 reassembling to adopt the successor (caller retries)"
            );
            return Served::Reassemble;
        }
        Served::Done
    }
    // The door-put verdict: inside a pass, a tip-sealed put is served only
    // when its door will not mint. The answer holds for the write below —
    // both are store work, and no step of the pass runs between them (it is
    // not polled while a command is served). An error here parks too: the
    // put itself answers it, after the pass.
    if local.pass_in_flight
        && let Some(kind) = cmd.tip_sealed_kind()
        && !matches!(local.fleet_plane.origination_mints(kind).await, Ok(false))
    {
        return Served::Park(cmd);
    }
    let me = local.writer_key.verifying_key().to_bytes();
    match cmd {
        Cmd::SetEndpointFacts { facts, reply } => {
            *local.endpoint_facts = Some(facts);
            let _ = reply.send(());
        }
        // A caller-owned meta-table row (the share pump's transfer ledger is
        // the first owner) — one meta-table write on this store.
        Cmd::MetaPut { key, bytes, reply } => {
            let _ = reply.send(local.store.backend().meta_put(&key, &bytes).await);
        }
        Cmd::MetaGet { key, reply } => {
            let _ = reply.send(local.store.backend().meta_get(&key).await);
        }
        // Read off the store, never off this process's own listings: a
        // runtime that pumps no pass answers what its engine holder recorded.
        Cmd::Listed { scope, reply } => {
            let _ = reply.send(local.store.listed(&scope).await);
        }
        Cmd::UnkeyedHold { reply } => {
            let ancestors = local.bind.ancestors().unwrap_or_default();
            let cx = crate::unkeyed_hold::HoldContext {
                trust: local.trust,
                writer_key: local.writer_key,
                custody: local.fleet_plane.generation_custody(),
                seed_holding: local.seed_holding,
                ancestors: &ancestors,
            };
            let _ = reply.send(crate::unkeyed_hold::unkeyed_hold(local.store, &cx).await);
        }
        // Serialized per scope by this one store thread, which runs each
        // intake whole before the next command (`record_observation`'s
        // read-modify-write is not a CAS).
        Cmd::RecordObservation { observation, reply } => {
            let r = record_observation(local.store, local.plane, &observation).await;
            return wrote(
                r,
                |o| *o == ObservationOutcome::Recorded,
                local.publish_due,
                reply,
            );
        }
        Cmd::RaiseReadMarker {
            channel_id_hex,
            through,
            reply,
        } => {
            let r =
                raise_read_marker_local(local.store, local.plane, &channel_id_hex, through).await;
            return wrote(r, |moved| *moved, local.publish_due, reply);
        }
        // The custody registry rows and the share leg's cached
        // discovery row (the sink's durable write — `p2p.md` § Built — the
        // discovery carriage; the row arrives already BOUND to the
        // MLS-authenticated sender): typed door-puts on the fleet plane,
        // `custody_rows` owns the mechanics.
        Cmd::PutCustodianEndpoints { value, reply } => {
            let r =
                crate::custody_rows::put_custodian_endpoints(local.fleet_plane, me, &value).await;
            return wrote(r, |_| true, local.publish_due, reply);
        }
        Cmd::PutShareEndpoints { value, reply } => {
            let r = crate::custody_rows::put_share_endpoints(local.fleet_plane, me, &value).await;
            return wrote(r, |_| true, local.publish_due, reply);
        }
        Cmd::TombstoneShareEndpoints {
            channel_id,
            member,
            reply,
        } => {
            let r = crate::custody_rows::tombstone_share_endpoints(
                local.store,
                local.fleet_plane,
                me,
                &channel_id,
                &member,
            )
            .await;
            return wrote(r, |moved| *moved, local.publish_due, reply);
        }
        Cmd::TombstoneShareEndpointsOfSet { channel_id, reply } => {
            let r = crate::custody_rows::tombstone_share_endpoints_of_set(
                local.store,
                local.fleet_plane,
                me,
                &channel_id,
            )
            .await;
            return wrote(r, |moved| *moved > 0, local.publish_due, reply);
        }
        // The private contact overlay: a read-modify-write on this one store
        // thread (nothing between the read and the put yields), through the
        // fleet plane's writer door — `contact_overlay_rows` owns the mechanics.
        Cmd::WriteContactOverlay {
            actor_id_hex,
            write,
            reply,
        } => {
            let r = crate::contact_overlay_rows::write_contact_overlay(
                local.store,
                local.fleet_plane,
                me,
                &actor_id_hex,
                &write,
                fauna_core::data::Timestamp::now_millis_or_zero() as i64,
            )
            .await;
            return wrote(
                r,
                |o| {
                    matches!(
                        o,
                        crate::contact_overlay_rows::OverlayWriteOutcome::Written(_)
                    )
                },
                local.publish_due,
                reply,
            );
        }
        Cmd::FoldContactOverlay {
            predecessor_hex,
            successor_hex,
            reply,
        } => {
            let r = crate::contact_overlay_rows::fold_contact_overlay(
                local.store,
                local.fleet_plane,
                &predecessor_hex,
                &successor_hex,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The DNS record: a whole-record LWW put through the fleet plane's
        // writer door — `dns_rows` owns the mechanics.
        Cmd::WriteDns { next, reply } => {
            let r = crate::dns_rows::write_dns(local.store, local.fleet_plane, me, &next).await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The remembered import source: a whole-record LWW put (or tombstone)
        // through the fleet plane's writer door — `mail_import_source_rows`
        // owns the mechanics.
        Cmd::WriteMailImportSource { next, reply } => {
            let r = crate::mail_import_source_rows::write_mail_import_source(
                local.store,
                local.fleet_plane,
                me,
                next.as_deref(),
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The kind-manifest row: a whole-row LWW put through the fleet plane's
        // writer door — `kind_manifest_rows` owns the mechanics.
        Cmd::WriteKindManifest {
            client_id,
            manifest,
            admitted_at_ms,
            reply,
        } => {
            let r = crate::kind_manifest_rows::write_kind_manifest(
                local.fleet_plane,
                &client_id,
                &manifest,
                admitted_at_ms,
                me,
            )
            .await;
            return wrote(r, |_| true, local.publish_due, reply);
        }
        // The app credentials: a per-credential LWW put or stamped tombstone
        // through the fleet plane's writer door — `atproto_rows` owns the
        // mechanics.
        Cmd::PutAppCredential { credential, reply } => {
            let r = crate::atproto_rows::put_app_credential(
                local.store,
                local.fleet_plane,
                me,
                &credential,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::RevokeAppCredential {
            credential_id,
            reply,
        } => {
            let r = crate::atproto_rows::revoke_app_credential(
                local.store,
                local.fleet_plane,
                me,
                &credential_id,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The followed folders: a per-folder LWW put or stamped tombstone
        // through the fleet plane's writer door — `follows_rows` owns the
        // mechanics.
        Cmd::PutFollow { follow, reply } => {
            let r =
                crate::follows_rows::put_follow(local.store, local.fleet_plane, me, &follow).await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::Unfollow {
            home_nest_url,
            folder_id,
            reply,
        } => {
            let r = crate::follows_rows::unfollow(
                local.store,
                local.fleet_plane,
                me,
                &home_nest_url,
                folder_id,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The mail custody: per-row read-join-puts on this one store thread —
        // `mail_rows` owns the mechanics.
        Cmd::WriteMailState {
            state, now, reply, ..
        } => {
            let r = crate::mail_rows::write_mail_state(local.store, local.fleet_plane, &state, now)
                .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::ClearMailRotation {
            new_msek,
            now,
            reply,
        } => {
            let r = crate::mail_rows::clear_mail_rotation(
                local.store,
                local.fleet_plane,
                &new_msek,
                now,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::PutMailCredential {
            credential,
            now,
            reply,
        } => {
            let r =
                crate::mail_rows::put_credential(local.store, local.fleet_plane, &credential, now)
                    .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::MarkMailCredentialWrapped {
            credential_id,
            fingerprint,
            now,
            reply,
        } => {
            let r = crate::mail_rows::mark_credential_wrapped(
                local.store,
                local.fleet_plane,
                &credential_id,
                fingerprint,
                now,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::MarkMailCredentialTokenMinted {
            credential_id,
            minted_at,
            now,
            reply,
        } => {
            let r = crate::mail_rows::mark_credential_token_minted(
                local.store,
                local.fleet_plane,
                &credential_id,
                minted_at,
                now,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::RevokeMailCredential {
            credential_id,
            now,
            reply,
        } => {
            let r = crate::mail_rows::revoke_credential(
                local.store,
                local.fleet_plane,
                &credential_id,
                now,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::RetireMailGeneration { generation, reply } => {
            let r =
                crate::mail_rows::put_generation(local.store, local.fleet_plane, &generation).await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The offline-share ceremony record: a read-join-put on this one
        // store thread — `group_share_rows` owns the mechanics.
        Cmd::MergeGroupShares { replica, reply } => {
            let r = crate::group_share_rows::merge_group_shares(
                local.store,
                local.fleet_plane,
                &replica,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        // The backup-destination state: the list's read-stamp-put and the
        // marks' read-join-put, each whole on this one store thread —
        // `backup_rows` owns the mechanics.
        Cmd::WriteBackupDestinations {
            source_nest,
            backup,
            reply,
        } => {
            let r = crate::backup_rows::write_backup_destinations(
                local.store,
                local.fleet_plane,
                &source_nest,
                &backup,
                fauna_core::data::Timestamp::now(),
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(state, _)| state),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        Cmd::MergeDestinationMarks { marks, reply } => {
            let r =
                crate::backup_rows::merge_destination_marks(local.store, local.fleet_plane, &marks)
                    .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(state, _)| state),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        // The succession ledger: read-join-puts on this one store thread —
        // `succession_ledger_rows` owns the mechanics.
        Cmd::MergeSuccessionLedger {
            self_actor,
            replica,
            attested,
            reply,
        } => {
            let r = crate::succession_ledger_rows::merge_succession_ledger(
                local.store,
                local.fleet_plane,
                self_actor,
                &replica,
                &attested,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        Cmd::RepointSuccessionLedger {
            retired,
            successor,
            reply,
        } => {
            let r = crate::succession_ledger_rows::repoint_succession_ledger(
                local.store,
                local.fleet_plane,
                retired,
                successor,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        Cmd::RaiseGrantMarks {
            self_actor,
            predecessor,
            reply,
        } => {
            let r = crate::succession_ledger_rows::raise_grant_marks(
                local.store,
                local.fleet_plane,
                self_actor,
                predecessor,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The period-key custody: a per-row read-join-put on this one store
        // thread — `subscription_rows` owns the mechanics.
        Cmd::MergeSubscriptions { replica, reply } => {
            let r = crate::subscription_rows::merge_subscriptions(
                local.store,
                local.fleet_plane,
                &replica,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        Cmd::SettlePendingRemoval { removal, reply } => {
            let r = crate::subscription_rows::settle_pending_removal(
                local.store,
                local.fleet_plane,
                &removal,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        // Folder-key custody: a read-join-put on this one store thread —
        // `folder_key_rows` owns the mechanics.
        Cmd::MergeFolderKeys { replica, reply } => {
            let r =
                crate::folder_key_rows::merge_folder_keys(local.store, local.fleet_plane, &replica)
                    .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        Cmd::SettleFolderRemoval { removal, reply } => {
            let r = crate::folder_key_rows::settle_pending_removal(
                local.store,
                local.fleet_plane,
                &removal,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        // The refused-change list: a read-modify-put on this one store
        // thread — `refused_change_rows` owns the mechanics.
        Cmd::WriteRefusedChanges { write, reply } => {
            let r = crate::refused_change_rows::write_refused_scheduling_changes(
                local.store,
                local.fleet_plane,
                write,
            )
            .await;
            return wrote(r, |moved| *moved, local.publish_due, reply);
        }
        // The deployment-seed custody: a per-row read-join-put on this one
        // store thread — `deployment_seed_rows` owns the mechanics.
        Cmd::MergeDeploymentSeeds { replica, reply } => {
            let r = crate::deployment_seed_rows::merge_deployment_seeds(
                local.store,
                local.fleet_plane,
                &replica,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        // The peer-anchor cache: a read-join-put on this one store thread —
        // `peer_anchor_rows` owns the mechanics.
        Cmd::MergePeerAnchors { replica, reply } => {
            let r = crate::peer_anchor_rows::merge_peer_anchors(
                local.store,
                local.fleet_plane,
                &replica,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        // The pairing mark: a compare-then-LWW-put on this one store thread —
        // `pairing_mark_rows` owns the mechanics.
        Cmd::PutPairingMark {
            nest_id,
            digest,
            reply,
        } => {
            let r = crate::pairing_mark_rows::put_pairing_mark(
                local.store,
                local.fleet_plane,
                me,
                &nest_id,
                digest,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The blessed nests: a read-stamp-put on this one store thread —
        // `blessed_nest_rows` owns the mechanics.
        Cmd::SetNestBlessed {
            nest_id,
            blessed,
            now,
            reply,
        } => {
            let r = crate::blessed_nest_rows::set_nest_blessed(
                local.store,
                local.fleet_plane,
                &nest_id,
                blessed,
                now,
            )
            .await;
            return wrote(r, |moved| *moved, local.publish_due, reply);
        }
        // The ATProto identity custody: a read-join-put on this one store
        // thread — `atproto_identity_rows` owns the mechanics.
        Cmd::MergeAtprotoIdentity { replica, reply } => {
            let r = crate::atproto_identity_rows::merge_atproto_identity(
                local.store,
                local.fleet_plane,
                &replica,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        // The npub confirmation: a read-join-put on this one store thread —
        // `nostr_confirmation_rows` owns the mechanics.
        Cmd::ConfirmNostrNpub { now, reply } => {
            let r = crate::nostr_confirmation_rows::confirm_nostr_npub(
                local.store,
                local.fleet_plane,
                now,
            )
            .await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // The custody ceremony state: a read-join-put on this one store
        // thread — `custody_ceremony_rows` owns the mechanics.
        Cmd::MergeCustody { replica, reply, .. } => {
            let r = crate::custody_ceremony_rows::merge_custody(
                local.store,
                local.fleet_plane,
                &replica,
            )
            .await;
            let moved = r.as_ref().is_ok_and(|(_, moved)| *moved);
            return wrote(
                r.map(|(joined, _)| joined),
                |_| moved,
                local.publish_due,
                reply,
            );
        }
        Cmd::PutCustodiesHeld { value, reply } => {
            let r = crate::custody_rows::put_custodies_held(local.fleet_plane, me, &value).await;
            return wrote(r, |_| true, local.publish_due, reply);
        }
        // The offline-share ceremony's write-throughs (store,
        // reached by an app). The two custody kinds ride the SAME fleet
        // plane every other tip-sealed row uses, so the A5 partition and the
        // generation gate judge them without a second door; `group_state_plane`
        // owns the row mechanics. A ceremony must not wait on a nest.
        Cmd::PutGroupHeldRoot { record, reply } => {
            let r = crate::group_state_plane::write_held_root_row(local.fleet_plane, &record).await;
            return wrote(r, |_| true, local.publish_due, reply);
        }
        Cmd::PutGroupReceptionKey { record, reply } => {
            let r =
                crate::group_state_plane::write_reception_key_row(local.fleet_plane, &record).await;
            return wrote(r, |_| true, local.publish_due, reply);
        }
        // Built per call, like every plane here: the scope and its sealing
        // schedule both come out of the one root record, so no caller can
        // pair a scope's rows with another scope's root. `NoFeed` because
        // the group plane's pull transport is the share serve set's (still
        // unwired) — this writes locally only.
        Cmd::AdoptGroupRows { root, rows, reply } => {
            let r = match root.machinery_root() {
                Ok(machinery_root) => {
                    match crate::group_state_plane::GroupStatePlane::new(
                        local.store,
                        &crate::group_state_plane::NoFeed,
                        &machinery_root,
                        local.writer_key,
                        &root.scope_id,
                    ) {
                        Ok(plane) => plane.adopt_rows(&rows).await,
                        Err(e) => Err(e),
                    }
                }
                Err(e) => Err(anyhow::anyhow!(
                    "the held root record does not yield its machinery root: {e}"
                )),
            };
            return wrote(r, |_| false, local.publish_due, reply);
        }
        Cmd::ResolveFleetRemoval {
            row,
            claimed,
            reply,
        } => {
            let outcome = match crate::fleet_removal::removal_facts(
                local.store,
                local.trust,
                me,
                local.principal_slot.grant_registration_row(),
            )
            .await
            {
                Ok(facts) => fauna_core::fleet_removal::resolve_removal_targets(
                    &facts,
                    &row,
                    claimed.as_ref(),
                ),
                Err(e) => Err(FleetRemovalRefusal::Unavailable(format!("{e:#}"))),
            };
            if let Err(refusal) = &outcome {
                tracing::warn!(
                    "account runtime: fleet removal refused ({refusal:?}) — nothing is deleted"
                );
            }
            let _ = reply.send(outcome);
        }
        Cmd::UnaccountedFleetMembers { roster, reply } => {
            let _ = reply.send(
                crate::fleet_removal::unaccounted_members(
                    local.store,
                    local.trust,
                    me,
                    local.principal_slot.grant_registration_row(),
                    &roster,
                )
                .await,
            );
        }
        #[cfg(any(debug_assertions, feature = "e2e-agent"))]
        Cmd::EscrowWrapCoordinates { reply } => {
            let _ = reply.send(escrow_wrap_coordinates(local.store, local.fleet_plane).await);
        }
        Cmd::RemovedDeviceIds { reply } => {
            let _ = reply
                .send(crate::fleet_removal::removed_device_ids(local.store, local.trust).await);
        }
        Cmd::FleetDeviceIds { reply } => {
            let _ =
                reply.send(crate::fleet_removal::fleet_device_ids(local.store, local.trust).await);
        }
        Cmd::RemoveFleetMember { member, reply } => {
            let targets = match crate::fleet_removal::removal_facts(
                local.store,
                local.trust,
                me,
                local.principal_slot.grant_registration_row(),
            )
            .await
            {
                Ok(facts) => fauna_core::fleet_removal::resolve_member_removal(&facts, &member),
                Err(e) => Err(FleetRemovalRefusal::Unavailable(format!("{e:#}"))),
            };
            let targets = match targets {
                Ok(targets) => targets,
                Err(refusal) => {
                    tracing::warn!(
                        "account runtime: member removal refused ({refusal:?}) — nothing is written"
                    );
                    let _ = reply.send(Err(refusal));
                    return Served::Done;
                }
            };
            // One target by construction (the member itself); an already
            // removed id resolved to none and writes nothing.
            let mut r = Ok(());
            for target in targets {
                r = crate::fleet_removal::write_removed(
                    local.store,
                    local.fleet_plane,
                    local.trust,
                    local.writer_key,
                    target,
                )
                .await;
                if r.is_err() {
                    break;
                }
            }
            // `wrote`'s three duties, over a typed reply: arm the publish,
            // answer, and reassemble on the stale-writer refusal.
            let stale = stale_writer_in(&r);
            if r.is_ok() {
                *local.publish_due = true;
            }
            let _ = reply.send(r.map_err(|e| FleetRemovalRefusal::Unavailable(format!("{e:#}"))));
            if stale {
                tracing::info!(
                    "account runtime: writer rotated under this process — \
                     reassembling to adopt the successor (caller retries)"
                );
                return Served::Reassemble;
            }
        }
        Cmd::StageFleetRemoval { removal, reply } => {
            let _ = reply.send(crate::fleet_removal::stage(
                local.principal_slot,
                &removal.row,
                &removal.targets,
            ));
        }
        Cmd::SettleFleetRemoval {
            removal,
            outcome,
            reply,
        } => {
            let wrote_rows = matches!(outcome, NestDeletion::Gone);
            let r = crate::fleet_removal::settle(
                local.store,
                local.fleet_plane,
                local.trust,
                local.writer_key,
                local.principal_slot,
                &removal,
                outcome,
            )
            .await;
            // A `Gone` settle journals its rows even when it then fails, so
            // the publish is owed either way.
            if wrote_rows {
                *local.publish_due = true;
            }
            return wrote(r, |_| false, local.publish_due, reply);
        }
        Cmd::DataVersion { reply } => {
            let _ = reply.send(local.store.data_version().await);
        }
        Cmd::KeyedPrincipals { reply } => {
            let _ = reply.send(
                crate::generation_tip::keyed_principals_at_tip(
                    local.store,
                    local.trust,
                    local.writer_key,
                    Some(local.principal_slot),
                )
                .await,
            );
        }
        Cmd::GetPreference { kind, reply } => {
            let r = local
                .store
                .state(&kind, fauna_protocol::merge_policy::PREFERENCE_KEY)
                .await;
            let _ = reply.send(r);
        }
        Cmd::StatesOfKind { kind, reply } => {
            let _ = reply.send(local.store.states_of_kind(&kind).await);
        }
        Cmd::DeploymentSeedPublished {
            nest_actor_id,
            reply,
        } => {
            let _ = reply.send(
                crate::deployment_seed_rows::deployment_seed_published(
                    local.store,
                    local.fleet_plane,
                    &nest_actor_id,
                )
                .await,
            );
        }
        Cmd::PutPreference { kind, value, reply } => {
            let r = put_preference_local(local.store, local.plane, &kind, value).await;
            let stale = stale_writer_in(&r);
            if r.is_ok() {
                *local.publish_due = true;
            }
            let _ = reply.send(r);
            if stale {
                tracing::info!(
                    "account runtime: writer rotated under this process — \
                     reassembling to adopt the successor (caller retries)"
                );
                return Served::Reassemble;
            }
        }
        // The moderation rows: per-row puts and tombstones on the delegable
        // plane — `moderation_rows` owns the mechanics.
        Cmd::WriteModeration { changes, reply } => {
            let r = crate::moderation_rows::write_changes(local.store, local.plane, &changes).await;
            return wrote(r, |written| *written, local.publish_due, reply);
        }
        // Recorded, not merged into the walk set here: every pass
        // re-derives (and unions `registered` back in) before it
        // reads the set, so the registration lands on the next one.
        Cmd::RegisterContentScope { scope, reply } => {
            if !local.registered.contains(&scope) {
                local.registered.push(scope);
            }
            let _ = reply.send(());
        }
        Cmd::EnqueueIntent {
            kind,
            scope,
            payload,
            drainer,
            reply,
        } => {
            let r =
                crate::outbox::enqueue_intent(local.store, &kind, &scope, payload, drainer).await;
            let stale = stale_writer_in(&r);
            let _ = reply.send(r);
            if stale {
                tracing::info!(
                    "account runtime: writer rotated under this process — \
                     reassembling to adopt the successor (caller retries)"
                );
                return Served::Reassemble;
            }
        }
        Cmd::CarryIntent {
            intent,
            parked,
            reply,
        } => {
            let r = crate::outbox::carry_intent(local.store, &intent, parked.as_deref()).await;
            let _ = reply.send(r);
        }
        Cmd::OutboxRows { reply } => {
            let _ = reply.send(local.store.outbox_undrained().await);
        }
        Cmd::SettleIntent {
            intent_id,
            settle,
            reply,
        } => {
            let r = match settle {
                IntentSettle::Ack => local.store.outbox_ack(&intent_id).await,
                IntentSettle::Park(code) => local.store.outbox_mark_failed(&intent_id, &code).await,
                IntentSettle::Attempt => local.store.outbox_record_attempt(&intent_id).await,
                IntentSettle::Retry => local.store.outbox_retry(&intent_id).await,
                IntentSettle::Discard => local.store.outbox_discard(&intent_id).await,
            };
            let _ = reply.send(r);
        }
        Cmd::PrincipalBundleStatus { reply } => {
            let _ = reply.send(local.principal_slot.status());
        }
        // Resolved on the store thread beside the latch it reads, for the
        // same reason `PrincipalBundleStatus` is: the slot the assembly
        // holds is the one whose grant encoding the latch is
        // content-addressed against, so a reader off-thread could pair a
        // fresh grant with a stale row.
        Cmd::EnrolledDeviceRow { reply } => {
            let _ = reply.send(local.principal_slot.grant_registration_row());
        }
        Cmd::EnrollmentRefusal { reply } => {
            let _ = reply.send(local.principal_slot.enrollment_refusal());
        }
        // The v1 authority seam, resolved on the store thread so the key and
        // the witness that authorizes it always come from the SAME assembly
        // — a caller pairing a freshly rotated writer key with a stale
        // carriage would mint roster entries nothing can verify.
        Cmd::GroupCeremonyAuthority { reply } => {
            let _ = reply.send(local.principal_slot.device_authorization_carriage().map(
                |device_authorization| GroupCeremonyAuthority {
                    device_key: local.writer_key.clone(),
                    device_authorization,
                },
            ));
        }
        // The peer leg's cached brake evidence, re-served to the share
        // plane's bind (rule 7: cached last-known for offline starts). One cache, one owner: the peer
        // leg's pump writes it, this read only re-serves it; a corrupt or
        // absent cache is `None` (no evidence — the refusing arm).
        Cmd::CachedNestFacts { reply } => {
            let _ = reply.send(crate::host_legs::cached_nest_facts(local.store).await);
        }
        Cmd::P2pParticipation { reply } => {
            let _ = reply.send(crate::p2p_participation::load(local.store).await);
        }
        // The device's own switch: load-modify-save on the store thread, so a
        // pass's fold (`peer_leg::ensure_bound`) and the toggle never interleave
        // inside one row.
        Cmd::SetP2pParticipation { on, reply } => {
            let mut row = crate::p2p_participation::load(local.store).await;
            let r = if row.set_local(on) {
                crate::p2p_participation::save(local.store, &row).await
            } else {
                Ok(())
            };
            let _ = reply.send(r);
        }
        Cmd::GroupScopeStates { scope_id, reply } => {
            let scope = fauna_protocol::scope::GroupScope::new(scope_id).to_string();
            let _ = reply.send(local.store.group_scope_states(&scope).await);
        }
        Cmd::GroupRosterSnapshot { reply } => {
            let _ = reply
                .send(crate::group_scope_view::GroupRosterSnapshot::load_held(local.store).await);
        }
        Cmd::GroupPumpScopes { own_actor, reply } => {
            let r = async {
                let mut out = Vec::new();
                // The ceremony fold supplies the initiator's first dial of a
                // recipient; a fold that will not read costs that stand-in
                // only, never the pull of every member whose cell has landed.
                let ceremonies = crate::group_share_rows::read_group_shares(local.store)
                    .await
                    .unwrap_or_else(|e| {
                        tracing::warn!("group pump: ceremony records unreadable: {e:#}");
                        Default::default()
                    });
                for (scope_id, _root) in held_group_roots_of(local.store).await? {
                    let scope = fauna_protocol::scope::GroupScope::new(scope_id).to_string();
                    let rows = local.store.group_scope_states(&scope).await?;
                    out.extend(crate::group_pump::pump_scope(
                        scope_id,
                        &rows,
                        &own_actor,
                        &ceremonies,
                    ));
                }
                Ok(out)
            }
            .await;
            let _ = reply.send(r);
        }
        Cmd::PutGroupEndpoints {
            entry,
            at_ms,
            reply,
        } => {
            let r = async {
                let own = local.writer_key.verifying_key().to_bytes();
                let own_hex = fauna_core::hex32::encode(&own);
                // The cell carries this device's cert (the file row's
                // carriage); a device with none writes no cell.
                let Some(authorization) = local.principal_slot.device_authorization_carriage()
                else {
                    anyhow::bail!(
                        "this device holds no device authorization to sign its endpoints cell with"
                    );
                };
                let mut written = 0;
                for (scope_id, root) in held_group_roots_of(local.store).await? {
                    let scope = fauna_protocol::scope::GroupScope::new(scope_id).to_string();
                    let rows = local.store.group_scope_states(&scope).await?;
                    if !crate::group_pump::own_endpoints_due(&rows, &own_hex, &entry) {
                        continue;
                    }
                    let (item, value, stamp) = crate::group_pump::own_endpoints_cell(
                        &scope_id,
                        local.writer_key,
                        authorization.clone(),
                        &entry,
                        at_ms,
                    )?;
                    crate::group_state_plane::GroupStatePlane::new(
                        local.store,
                        &crate::group_state_plane::NoFeed,
                        &root,
                        local.writer_key,
                        &scope_id,
                    )?
                    .put(&item, value, Some(stamp))
                    .await?;
                    written += 1;
                }
                Ok(written)
            }
            .await;
            return wrote(r, |_| false, local.publish_due, reply);
        }
        Cmd::WalkGroupScope {
            scope_id,
            channel,
            reply,
        } => {
            let r = async {
                let Some((_, root)) = held_group_roots_of(local.store)
                    .await?
                    .into_iter()
                    .find(|(id, _)| *id == scope_id)
                else {
                    anyhow::bail!(
                        "this device holds no root for the group scope it was asked to walk"
                    );
                };
                let rpc = crate::group_pump::ChannelRequester(channel);
                crate::group_state_plane::GroupStatePlane::new(
                    local.store,
                    &rpc,
                    &root,
                    local.writer_key,
                    &scope_id,
                )?
                .walk()
                .await
            }
            .await;
            return wrote(r, |_| false, local.publish_due, reply);
        }
        Cmd::PutGroupFile {
            scope_id,
            draft,
            reply,
        } => {
            let r = async {
                let Some((_, root)) = held_group_roots_of(local.store)
                    .await?
                    .into_iter()
                    .find(|(id, _)| *id == scope_id)
                else {
                    anyhow::bail!(
                        "this device holds no root for the group scope it was asked to lift into"
                    );
                };
                let Some(authorization) = local.principal_slot.device_authorization_carriage()
                else {
                    anyhow::bail!(
                        "this device holds no device authorization to sign a lifted row with"
                    );
                };
                crate::group_set::put_group_file(
                    local.store,
                    &root,
                    local.writer_key,
                    &scope_id,
                    authorization,
                    &draft,
                )
                .await
            }
            .await;
            return wrote(r, |_| false, local.publish_due, reply);
        }
        // Every pass-bound variant is the serve loop's.
        _ => unreachable!(
            "a pass-bound command reached the local server — `Cmd::is_local` and this match \
             disagree"
        ),
    }
    Served::Done
}

/// [`AccountStoreHandle::raise_read_marker`]'s body: join the stored marker
/// of `channel_id_hex` with `through` and write it iff that moved it.
async fn raise_read_marker_local<B, R>(
    store: &AccountStore<B>,
    plane: &AccountStatePlane<'_, B, R>,
    channel_id_hex: &str,
    through: u64,
) -> Result<bool>
where
    B: StoreBackend,
    R: RpcRequester,
{
    use fauna_core::read_marker::{ReadMarker, channel_key};
    let key = channel_key(channel_id_hex);
    let kind = fauna_protocol::merge_policy::KIND_READ_MARKER;
    let mut marker = match store.state(kind, &key).await? {
        Some(entry) if !entry.tombstone => {
            fauna_core::encoding::canonical_decode::<ReadMarker>(&entry.value)
                .context("the stored read marker does not decode")?
        }
        _ => ReadMarker::default(),
    };
    if !marker.raise(through) {
        return Ok(false);
    }
    let value = fauna_core::encoding::canonical_encode(&marker).context("encode read marker")?;
    plane
        .put_local(
            &ItemId {
                kind: kind.to_string(),
                key,
            },
            value.to_vec(),
            None,
        )
        .await
        .context("read marker: plane put")?;
    Ok(true)
}

/// The fauna-native read positions among `entries` of
/// `fauna.state.read-marker` ([`AccountStoreHandle::read_markers`]).
fn read_positions_of(entries: &[StateEntry]) -> Vec<(String, u64)> {
    use fauna_core::read_marker::{ReadMarker, channel_of_key};
    entries
        .iter()
        .filter(|e| !e.tombstone)
        .filter_map(|e| {
            let channel = channel_of_key(&e.key)?;
            let marker = fauna_core::encoding::canonical_decode::<ReadMarker>(&e.value).ok()?;
            Some((channel.to_string(), marker.through))
        })
        .collect()
}

/// The distinct escrow holders among `entries` of `fauna.state.escrow-receipt`
/// ([`AccountStoreHandle::escrow_holders`]): each live receipt's `holder_id`,
/// sorted and deduplicated. A tombstoned or undecodable row names nobody.
fn escrow_holders_of(entries: &[StateEntry]) -> Vec<[u8; 32]> {
    let mut holders: Vec<[u8; 32]> = entries
        .iter()
        .filter(|e| !e.tombstone)
        .filter_map(|e| {
            fauna_core::encoding::canonical_decode::<fauna_core::generation::EscrowReceiptRecord>(
                &e.value,
            )
            .ok()
            .map(|r| r.holder_id)
        })
        .collect();
    holders.sort_unstable();
    holders.dedup();
    holders
}

/// [`AccountStoreHandle::registration_chain_moved`]'s body: queue a
/// reconcile-now whose reply receiver is already dropped (the store loop
/// answers with `let _ =`), without awaiting.
/// The unsent-changes rows of `rows` (the store's undrained intents,
/// `(scope, channel_seq)` ascending), in the same order — the pure half of
/// [`AccountStoreHandle::unsent_changes`].
pub fn unsent_changes_of(
    rows: &[fauna_account_store::types::OutboxIntent],
) -> Vec<fauna_core::offline_intent::UnsentChange> {
    use fauna_core::offline_intent::{OutboxRowFacts, UnsentChange, derive_unsent_states};
    let facts: Vec<OutboxRowFacts<'_>> = rows
        .iter()
        .map(|r| OutboxRowFacts {
            scope: &r.scope,
            parked: (r.status == IntentStatus::Failed)
                .then(|| r.failure_reason.as_deref().unwrap_or("")),
        })
        .collect();
    rows.iter()
        .zip(derive_unsent_states(&facts))
        .map(|(r, state)| UnsentChange {
            intent_id: hex::encode(r.intent_id),
            kind: r.kind.clone(),
            scope: r.scope.clone(),
            state,
            created_at: r.created_at,
            attempts: r.retry_count,
            description: fauna_protocol::offline_describe::describe_intent(&r.kind, &r.payload),
            hold: None,
        })
        .collect()
}

fn wake_chain_carry(cmd: &mpsc::Sender<Cmd>) {
    let (reply, _unread) = oneshot::channel();
    match cmd.try_send(Cmd::ReconcileNow {
        reply,
        fleet_walk: Prompt::Unprompted,
    }) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            tracing::debug!(
                "chain-carry wake dropped — command channel full; next pass carries it"
            );
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            tracing::debug!("chain-carry wake after shutdown — dropped");
        }
    }
}

#[cfg(test)]
mod chain_wake_tests {
    use super::*;

    /// The wake queues exactly one pass-bound reconcile-now.
    #[tokio::test]
    async fn the_chain_wake_queues_a_reconcile_now() {
        let (tx, mut rx) = mpsc::channel(4);
        wake_chain_carry(&tx);
        assert!(matches!(rx.recv().await, Some(Cmd::ReconcileNow { .. })));
    }

    /// A full channel or a gone runtime drops the wake without panicking or
    /// blocking — the next pass is the backstop.
    #[tokio::test]
    async fn a_wake_that_cannot_be_queued_is_dropped() {
        let (tx, rx) = mpsc::channel(1);
        wake_chain_carry(&tx);
        wake_chain_carry(&tx); // full
        drop(rx);
        wake_chain_carry(&tx); // closed
    }
}

#[cfg(test)]
mod escrow_holders_tests {
    use super::*;
    use fauna_core::generation::EscrowReceiptRecord;

    fn receipt(generation: u8, holder: u8, tombstone: bool) -> StateEntry {
        let record = EscrowReceiptRecord {
            generation_id: [generation; 32],
            holder_id: [holder; 32],
            wrap_hash: [0; 32],
            target_key: "identity/00".into(),
            stamped_at_ms: 0,
            holder_sig: vec![],
        };
        StateEntry {
            kind: fauna_protocol::merge_policy::KIND_ESCROW_RECEIPT.into(),
            key: format!("{generation}/{holder}"),
            scope: String::new(),
            value: fauna_core::encoding::canonical_encode(&record).expect("encode"),
            merge_meta: None,
            entry_version: 1,
            tombstone,
        }
    }

    /// Two generations escrowed with one holder name it once; a tombstoned
    /// receipt and an undecodable row name nobody.
    #[test]
    fn escrow_holders_are_the_distinct_live_receipt_holders() {
        let mut junk = receipt(9, 0xCC, false);
        junk.value = vec![0xFF];
        let entries = [
            receipt(1, 0xBB, false),
            receipt(2, 0xBB, false),
            receipt(1, 0xAA, false),
            receipt(3, 0xDD, true),
            junk,
        ];
        assert_eq!(escrow_holders_of(&entries), vec![[0xAA; 32], [0xBB; 32]]);
    }
}

/// The held group scopes and their machinery roots, read from this store's
/// held-root rows ([`crate::group_state_plane::held_group_roots`], the one
/// enumeration).
async fn held_group_roots_of<B: StoreBackend>(
    store: &AccountStore<B>,
) -> Result<Vec<([u8; 32], fauna_core::crypto::GroupMachineryRoot)>> {
    let held = store
        .states_of_kind(fauna_protocol::merge_policy::KIND_GROUP_MACHINERY_ROOT)
        .await?;
    Ok(crate::group_state_plane::held_group_roots(&held))
}

/// What one app-only drain leg made of one intent — [`MlsIntentOutcome`] and
/// [`IdentityIntentOutcome`] in the one shape [`AccountStoreHandle::drain_app_leg`]
/// settles.
///
/// [`MlsIntentOutcome`]: fauna_core::offline_intent::MlsIntentOutcome
/// [`IdentityIntentOutcome`]: fauna_core::offline_intent::IdentityIntentOutcome
enum LegOutcome {
    Sent,
    Park { code: String, why: String },
    Retry(String),
}

/// One app-only drain's send: the MLS engine's sealing send, or the app's
/// identity composer.
trait AppLeg {
    async fn send(&self, intent: &fauna_account_store::types::OutboxIntent) -> LegOutcome;
}

struct MlsLeg<'a>(&'a dyn fauna_core::offline_intent::MlsIntentSender);

impl AppLeg for MlsLeg<'_> {
    async fn send(&self, intent: &fauna_account_store::types::OutboxIntent) -> LegOutcome {
        use fauna_core::offline_intent::MlsIntentOutcome;
        match self
            .0
            .send_mls_intent(intent.intent_id, &intent.payload)
            .await
        {
            MlsIntentOutcome::Sent => LegOutcome::Sent,
            MlsIntentOutcome::Park { code, why } => LegOutcome::Park {
                code: code.to_string(),
                why,
            },
            MlsIntentOutcome::Retry(why) => LegOutcome::Retry(why),
        }
    }
}

struct IdentityLeg<'a>(&'a dyn fauna_core::offline_intent::IdentityIntentSender);

impl AppLeg for IdentityLeg<'_> {
    async fn send(&self, intent: &fauna_account_store::types::OutboxIntent) -> LegOutcome {
        use fauna_core::offline_intent::IdentityIntentOutcome;
        match self
            .0
            .send_identity_intent(intent.intent_id, &intent.kind, &intent.payload)
            .await
        {
            IdentityIntentOutcome::Sent => LegOutcome::Sent,
            IdentityIntentOutcome::Park { code, why } => LegOutcome::Park { code, why },
            IdentityIntentOutcome::Retry(why) => LegOutcome::Retry(why),
        }
    }
}
