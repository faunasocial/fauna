//! Shared state machine for the `mail-settings` page (per-actor mail
//! credential lifecycle).
//!
//! Authority for behavior: `docs/goal/behavior/mail-credentials.md`.
//! Authority for UX: `docs/goal/ui/mail-settings.md`.
//!
//! The state machine owns the typed view the per-app UI renders
//! (`MailSettingsSnapshot`) and the action surface the UI dispatches
//! (`MailSettingsAction`). It drives the three `fauna.bridges.provision_*`
//! WS-RPC seams (via `NestClient`), reads/writes the account's mail custody
//! (`fauna.state.mail`, via `MailStore`), and uses the typed
//! `fauna_mls::wrapped_blob::seal_*` API directly — the
//! `libs/fauna-ffi` seal exports are for per-app UI, not for shared
//! Rust callers.
//!
//! Pattern: same shape as `libs/fauna-onboarding-machine/` and
//! `libs/fauna-launch-machine/`.

// This crate's various `*Nest`/`*PolicyNest`/`MailStore` seam traits are
// bounded by `MaybeSendSync` (`Send + Sync` natively, empty on wasm32), so an
// `Arc<dyn ...>`-holding seam struct is correctly `!Send`/`!Sync` on wasm32
// but trips `arc_with_non_send_sync` there. wasm32-scoped so native, where
// the bound resolves to `Send + Sync`, keeps the lint's protection.
#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!("fauna_client_mail_settings");

pub mod admin_policy;
pub mod aliases;
pub mod autorespond;
mod bool_toggle_policy;
pub mod bridge_approval;
pub mod caldav_policy;
pub mod carddav_policy;
pub mod credential;
pub mod dmarc_reports;
pub mod domain_forms;
pub mod error;
pub mod export;
pub mod forwarders;
pub mod forwarding;
pub mod import;
#[cfg(all(
    feature = "rpc-glue",
    any(not(target_arch = "wasm32"), feature = "web-mail-tunnel")
))]
mod import_source;
pub mod inbox_scorer;
pub mod lists;
pub mod local_domains;
pub mod machine;
pub mod password_gen;
pub mod primary_domain_rename;
pub mod quota;
mod read_order;
pub mod rotation;
#[cfg(feature = "rpc-glue")]
pub mod rpc_glue;
pub mod serving_enablement;
pub mod snapshot_sync;
pub mod spam;
pub mod state;
pub mod succession;
pub mod timing;
pub mod token_refresh;
pub mod webdav_policy;
pub mod wrap;

#[cfg(any(test, feature = "test-helpers"))]
pub mod testing;

pub use admin_policy::{
    AliasPolicyView, AuthPolicyView, DmarcForensicMode, DmarcPolicyView, FcrdnsMode,
    ImapDeleteNonempty, ImapPolicyView, MailPolicyAction, MailPolicyMachine, MailPolicyNest,
    MailPolicySnapshot, MailPolicyStatus, OutboundPolicyView, SenderDashboardLink, SpamPolicyView,
    SubmissionPolicyView, dmarc_forensic_mode_options, dmarc_forensic_retention_warns,
    fcrdns_mode_options, imap_delete_nonempty_options, mail_enable_toggle_possibility,
    sender_dashboard_links,
};
pub use aliases::{
    ALIAS_AUDIT_LIMIT, ALIAS_EXTEND_MS, AliasAuditView, AliasHitView, AliasKind, AliasView,
    AliasesStatus, ImportAliasOutcomeView, ImportAliasStatusView, ImportResultView,
    MailAliasesAction, MailAliasesMachine, MailAliasesNest, MailAliasesSnapshot,
    alias_expiry_label, alias_hits_label, alias_is_extendable, alias_kind_badge,
    extended_expiry_ms, mail_alias_row_controls_possibility, mail_aliases_create_possibility,
    mail_aliases_submit_possibility,
};
pub use autorespond::{
    AutorespondMessageDraftOutcome, autorespond_message_draft_outcome,
    parse_autorespond_message_draft,
};
pub use bridge_approval::{
    ApprovedBridgeView, BridgeApprovalAction, BridgeApprovalMachine, BridgeApprovalNest,
    BridgeApprovalSnapshot, BridgeApprovalStatus, BridgeConfirm, PendingBridgeView,
    bridge_display_name,
};
pub use caldav_policy::{
    CaldavPolicyAction, CaldavPolicyMachine, CaldavPolicyNest, CaldavPolicySnapshot,
    CaldavPolicyStatus,
};
pub use carddav_policy::{
    CarddavPolicyAction, CarddavPolicyMachine, CarddavPolicyNest, CarddavPolicySnapshot,
    CarddavPolicyStatus,
};
pub use credential::{Credential, derive_credential_id};
pub use dmarc_reports::{
    DMARC_REPORT_DEFAULT_WINDOW_DAYS, DMARC_REPORT_WINDOW_DAYS, DmarcCountRow, DmarcOpenedReport,
    DmarcReportRowView, DmarcReportsAction, DmarcReportsMachine, DmarcReportsNest,
    DmarcReportsSnapshot, DmarcReportsStatus, DmarcWindowTotals, dmarc_report_window_options,
};
pub use error::{DispatchError, NestError, SetMailEnabledError, SignerError, StoreError};
pub use export::{
    ExportConfirmEstimate, ExportFormat, ExportScope, ExportSessionState, ExportSessionView,
    ExportStatus, ExportStep, MailExportAction, MailExportMachine, MailExportNest,
    MailExportSnapshot, MailboxOption, MailboxProgressView, export_confirm_estimate,
    export_format_label, mail_export_next_possibility, mail_export_run_control_possibility,
    mail_export_start_possibility,
};
pub use forwarders::{
    ForwarderAction, ForwarderMachine, ForwarderNest, ForwarderStatus, ForwarderView,
    ForwardersSnapshot,
};
pub use forwarding::{
    ForwardAllToDraftOutcome, ForwardPerHourDraftOutcome, forward_all_to_draft_outcome,
    forward_per_hour_draft_outcome, forward_per_hour_hint, parse_forward_all_to_draft,
    parse_forward_per_hour_draft,
};
pub use import::{
    DEFAULT_MAX_SIZE_MB, ImportMailboxProgress, ImportPauseReason, ImportSessionState,
    ImportSessionView, ImportSourceKind, ImportSourceNest, ImportStatus, ImportStep, ImportTlsMode,
    ImportTotals, MailImportAction, MailImportMachine, MailImportNest, MailImportSnapshot,
    MicrosoftSignInState, MicrosoftSignInView, SOURCE_KINDS, SourceConnectParams,
    SourceMailboxOption, SourceMailboxView, TLS_MODES, connect_actions, import_action_starts_run,
    import_mailbox_progress_text, import_selected_totals, import_source_kind_label,
    import_tls_mode_label, mail_import_dismiss_possibility, mail_import_forget_source_possibility,
    mail_import_next_possibility, mail_import_outlook_source_possibility,
    mail_import_restart_possibility, mail_import_run_control_possibility,
    mail_import_skip_rest_possibility, mail_import_start_possibility, microsoft_sign_in_actions,
    resume_actions, scope_next_actions,
};
pub use inbox_scorer::{
    INBOX_SPAM_RESCORE_PER_PASS_CAP, InboxCopyVerdict, InboxSpamScorer, SpamScorerState,
    judge_held_inbox_copy, judge_inbox_copy, report_spam_pm,
};
pub use lists::{
    ImportResult, ListDraft, ListMembers, ListView, ListsStatus, MailListMembersAction,
    MailListMembersMachine, MailListMembersNest, MailListMembersSnapshot, MailListsAction,
    MailListsMachine, MailListsNest, MailListsSnapshot, MemberStatus, MemberView,
    archive_url_needs_confirm, list_submit_possibility, mail_lists_create_possibility,
    member_add_possibility, member_import_possibility, member_resubscribe_possibility,
    member_status_label, member_unsubscribe_possibility,
};
pub use local_domains::{
    DEFAULT_CERT_MODE, DomainDmarcPolicy, LocalDomainAction, LocalDomainMachine, LocalDomainNest,
    LocalDomainStatus, LocalDomainView, LocalDomainsSnapshot,
};
pub use primary_domain_rename::{PrimaryDomainRenameView, rename_available};
pub use quota::{
    MailQuotaDisplay, MailQuotas, mail_over_quota_notice, mail_over_quota_notice_of,
    mail_quota_display, mail_quota_display_of, mail_quota_text, mail_submission_quota_display,
    mail_submission_quota_display_of, mail_submission_quota_text,
};
pub use succession::{
    MAIL_BURN_RETRY_LADDER, MailBurnOutcome, MailBurnProgress, burn_mail_after_succession,
    burn_mail_after_succession_retrying,
};
pub use timing::{
    EXPORT_ESTIMATE_BYTES_PER_SEC, TransferTiming, export_time_estimate_secs, transfer_timing,
};

pub use spam::{
    MailSpamAction, MailSpamMachine, MailSpamNest, MailSpamSnapshot, SpamHistory, SpamStatus,
    SpamTrainingView, TrainingLabel, TrainingSource, training_label_badge, training_source_badge,
};
pub use webdav_policy::{
    WebdavPolicyAction, WebdavPolicyMachine, WebdavPolicyNest, WebdavPolicySnapshot,
    WebdavPolicyStatus,
};
// Re-exported next to `MailSettingsAction`: the secret-bearing action variants
// carry their bytes in `SecretBytes`, so a consumer constructing an action finds
// the type in this crate's surface (it lives in `fauna-core`).
pub use fauna_core::secret::SecretBytes;
pub use machine::{
    DavSealPubkeys, DeploymentStatus, HistoryWrite, IdentitySigner, MailSettingsMachine,
    NestClient, OwnRecipientRegistration, RegisteredRecipientPubkeys, RetirementClock,
    SealedModelWriter, SpamModelClientWrite, SpamModelWriteOutcome, WebdavServedSets,
};
// The client model-write op the moderation-queue / mail-spam surfaces build and
// hand to `MailSettingsMachine::apply_spam_model_write` (re-exported so a consumer
// finds it on this crate's surface, next to `SpamModelWriteOutcome`).
pub use fauna_mail::spam::model_write::ModelWriteOp;
pub use state::{
    CredentialKind, MailCredentialSummary, MailSettingsAction, MailSettingsSnapshot,
    MuaInstructions, PendingRotationStatus, SettingsStatus, add_credential_submit_possibility,
    credential_kind_badge, mail_settings_credential_management_possibility,
    mail_settings_enable_toggle_possibility, mail_settings_mail_usable,
    mail_settings_rotate_keys_possibility, mail_usable_unbuilt, mail_usable_unread,
    resolve_mua_username, settings_status_label,
};
