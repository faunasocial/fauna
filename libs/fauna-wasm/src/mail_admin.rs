//! `#[wasm_bindgen]` exposure of the admin mail/DNS state machines to the
//! Svelte SPA — the WASM twin of the UniFFI exposure in `fauna-ffi/src/mail_admin.rs`
//! (tracked internally, Slice 2). Lets the web `admin-dns` /
//! `admin-bridges-pending` pages drive the shared machines (`libs/fauna-client-dns`,
//! `libs/fauna-client-mail-settings`) instead of re-implementing DNS / domain /
//! bridge-approval logic in TypeScript (priority #2/#3;
//! `docs/goal/behavior/dns-management.md` § Where logic lives: "Per-app —
//! render the snapshot, dispatch actions; no DNS logic in any shell").
//!
//! Each machine is built from the SPA's singleton browser `WsRpcClient` (the
//! `WsRpcClient::*Machine()` factories in `src/rpc.rs`) and holds it through the
//! shared crate's wasm `build_*_machine` seam. The surface mirrors the UniFFI
//! one exactly so the consumer model is identical across all seven apps:
//!   * `snapshot()` — sync, returns the rendered snapshot as a plain JS object
//!     (numbers-as-numbers via `serde_wasm_bindgen::Serializer::json_compatible`).
//!   * `hydrate()` — async (`Promise`), the initial page load.
//!   * `dispatch(action)` — async (`Promise`), `action` a JS object decoded into
//!     the machine's action enum; resolves `undefined` on success (read the new
//!     state with `snapshot()`), rejects with the error string on failure.
//!
//! The machine is `!Send` on wasm (its `Arc<dyn …Nest>` seam wraps the `Rc`-based
//! `WsRpcClient`), so the wrapper holds it in an `Rc` and the dispatch futures run
//! on the wasm-bindgen single-threaded local executor — neither needs `Send`.
//!
//! The whole module is `#[cfg(target_arch = "wasm32")]` (gated at the `mod` site
//! in `lib.rs`), like `src/rpc.rs`: the shared seams' wasm transport
//! (`fauna-rpc-wasm`) only exists on wasm.

use std::rc::Rc;
use std::sync::Arc;

use fauna_client_dns::{
    DnsAction, DnsManagementMachine, build_dns_management_machine,
    build_dns_management_machine_with_credentials,
};
#[cfg(feature = "test-helpers")]
use fauna_client_dns::{enable_dns_provider_fake_for_test, set_dns_clock_override_for_test};
use fauna_client_mail_settings::rpc_glue::{
    build_bridge_approval_machine, build_caldav_policy_machine, build_carddav_policy_machine,
    build_dmarc_reports_machine, build_forwarders_machine, build_local_domains_machine,
    build_mail_aliases_machine, build_mail_export_machine, build_mail_import_machine,
    build_mail_list_members_machine, build_mail_lists_machine, build_mail_policy_machine,
    build_mail_settings_machine, build_mail_spam_machine, build_webdav_policy_machine,
};
use fauna_client_mail_settings::{
    BridgeApprovalAction, BridgeApprovalMachine, BridgeConfirm, CaldavPolicyAction,
    CaldavPolicyMachine, CarddavPolicyAction, CarddavPolicyMachine, CredentialKind,
    DmarcReportsAction, DmarcReportsMachine, ForwarderAction, ForwarderMachine, LocalDomainAction,
    LocalDomainMachine, LocalDomainView, LocalDomainsSnapshot, MailAliasesAction,
    MailAliasesMachine, MailExportAction, MailExportMachine, MailImportAction, MailImportMachine,
    MailListMembersAction, MailListMembersMachine, MailListsAction, MailListsMachine,
    MailPolicyAction, MailPolicyMachine, MailSettingsAction, MailSettingsMachine, MailSpamAction,
    MailSpamMachine, WebdavPolicyAction, WebdavPolicyMachine,
};
use fauna_core::identity::ActorKeypair;
use fauna_rpc_wasm::WsRpcClient as InnerClient;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use crate::mail_export_delivery::{MailExportSavePort, WebExportArchiveDelivery};
use crate::rpc::{err_to_js, from_js, to_js};

// The wrappers are structurally identical (an `Rc<Machine>` + the same
// snapshot/hydrate/dispatch surface); only the machine type, action type, and
// build seam differ. The shared `wasm_admin_machine!` macro
// (`src/wasm_admin_machine.rs`) keeps them in lockstep.
wasm_admin_machine!(
    /// Web `admin-dns` page — the per-domain DNS record matrix + live red/green
    /// public-DNS verdicts (`fauna.dns.{list_records,verify_records}`).
    WasmDnsManagementMachine,
    DnsManagementMachine,
    DnsAction,
    build_dns_management_machine,
);

/// Test-only: enable the wasm fake DNS provider — the wasm twin of native's
/// `FAUNA_DNS_PROVIDER_FAKE` env gate. After this is called, any
/// `WasmDnsManagementMachine::build_with_credentials` recognizes the
/// `fake-dns-ok:<zone>` sentinel token (verify → those zones, publish → ok, no
/// network), letting a tier_2 e2e drive the managed-publish / onboarding-launch
/// success path with no real registrar reachable from the sandbox.
///
/// Gated on this crate's off-by-default `test-helpers` feature, so it does NOT
/// ship in production wasm. The previous version of this doc comment said the
/// opposite — "this symbol ships in production wasm … so it cannot be `cfg`-gated
/// out" — which was true only because `wasm-core` had no test flavor to build;
/// `wasm-core-test` (2026-07-30) is that flavor, so the stated blocker is gone.
/// Invoked only from the Playwright e2e bridge
/// (`window.__fauna_enableDnsFakeProviderForTest`), never by production code.
///
/// ⚠ Residual, deliberately NOT closed here: the underlying
/// `fauna_client_dns::enable_dns_provider_fake_for_test` and its
/// `SentinelDnsProvider` branch are still ungated in that crate (its `test-helpers`
/// feature is an empty `[]` placeholder). Nothing can reach them on web now that
/// this export is gone, but the rule-(a) visibility gate there is shared with the
/// four native apps' FFI artifact — it belongs with the native-FFI
/// leg, not with a web-only change.
#[cfg(feature = "test-helpers")]
#[wasm_bindgen(js_name = enableDnsFakeProviderForTest)]
pub fn enable_dns_fake_provider_for_test() {
    enable_dns_provider_fake_for_test();
}

/// Test-only: compress the `admin-dns` page's two slow clocks (the background
/// re-check and the managed re-publish interval) to `secs` — the wasm twin of
/// native's `FAUNA_DNS_RECHECK_SECS` env var, read by
/// [`fauna_client_dns::record_recheck_secs`]. Gated like
/// `enableDnsFakeProviderForTest` above; invoked only from the Playwright e2e
/// bridge (`window.__fauna_setDnsRecheckSecsForTest`), never by production code.
#[cfg(feature = "test-helpers")]
#[wasm_bindgen(js_name = setDnsRecheckSecsForTest)]
pub fn set_dns_recheck_secs_for_test(secs: u32) {
    set_dns_clock_override_for_test(u64::from(secs));
}

/// `fauna_client_dns::record_recheck_secs` — how often an open `admin-dns` page
/// runs [`WasmDnsManagementMachine::background_recheck`]. The cadence is the
/// shared crate's; the page owns only the timer.
#[wasm_bindgen(js_name = recordRecheckSecs)]
pub fn record_recheck_secs() -> u32 {
    u32::try_from(fauna_client_dns::record_recheck_secs()).unwrap_or(u32::MAX)
}

/// `fauna_client_dns::auto_renew_poll_secs` — the certificate auto-renew tick's
/// shared cadence (`tls-certificates.md` § C.3), which the SPA's loop
/// (`#lib/cert-auto-renew`) reads rather than re-spells.
#[wasm_bindgen(js_name = autoRenewPollSecs)]
pub fn auto_renew_poll_secs() -> f64 {
    fauna_client_dns::auto_renew_poll_secs() as f64
}

/// `fauna_client_mail_settings::local_domains::role_address_options` → the four
/// overridable RFC 2142 role addresses in render order, each entry carrying both
/// its `role_address_overrides` storage key (the `<key>@` caption and the
/// `admin-dns-domain-role-address-<key>-select` id suffix) and the `kind` tag the
/// `SetRoleAddress` action takes.
///
/// The web door for the table linux and tui reach by calling
/// `RoleAddressKind::as_storage_key` directly. Mirrors `contentFloorOptions` /
/// `unknownSenderOptions` — the established shape for handing a shared
/// vocabulary to a client that cannot call the Rust enum (priority #2).
#[wasm_bindgen(js_name = roleAddressOptions)]
pub fn role_address_options() -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::local_domains::role_address_options())
}

/// `fauna_client_mail_settings::local_domains::dmarc_policy_options` → the three
/// `admin-dns-domain-dmarc-policy-select` options in paint order (`reject`,
/// `quarantine`, `none`), each carrying the RFC 7489 tag the picker's `<option
/// value>` takes, its localized label, and the `policy` the tag names (serialized
/// `"Reject"`/`"Quarantine"`/`"Monitor"` — the spelling `UpdateConfig` carries and
/// `LocalDomainView.dmarc_policy` is compared against, so the page hand-writes no
/// tag ↔ policy map).
///
/// Sibling of `roleAddressOptions` above (priority #2).
#[wasm_bindgen(js_name = dmarcPolicyOptions)]
pub fn dmarc_policy_options() -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::local_domains::dmarc_policy_options())
}

/// `fauna_client_mail_settings::admin_policy::fcrdns_mode_options` → the three
/// `admin-mail-fcrdns-mode-select` values in render order, each carrying its wire
/// token and i18n label key.
///
/// The web door for the table tui and linux reach by calling `FcrdnsMode::ORDER`
/// directly. Same shape as `roleAddressOptions` above; the tokens are pinned
/// against the Go MTA's own const family by
/// `libs/fauna-client-mail-settings/tests/go_wire_policy_contract.rs`, because
/// this vocabulary is a *policy value* the bridge switches on as well as a
/// picker's values (priority #2).
#[wasm_bindgen(js_name = fcrdnsModeOptions)]
pub fn fcrdns_mode_options() -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::admin_policy::fcrdns_mode_options())
}

/// `fauna_client_mail_settings::admin_policy::dmarc_forensic_mode_options` →
/// the four DMARC `fo=` values in render order (the RFC 7489 tag each carries
/// is what `DmarcPolicyView.fo_mode` holds). Sibling of `fcrdnsModeOptions`.
#[wasm_bindgen(js_name = dmarcForensicModeOptions)]
pub fn dmarc_forensic_mode_options() -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::admin_policy::dmarc_forensic_mode_options())
}

/// `fauna_client_mail_settings::admin_policy::sender_dashboard_links` → the two
/// `admin-mail-health-sender-dashboard-link` targets (`gmail`, `outlook`) with
/// their URL and label key, in display order.
#[wasm_bindgen(js_name = senderDashboardLinks)]
pub fn sender_dashboard_links() -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::admin_policy::sender_dashboard_links())
}

/// `fauna_client_mail_settings::admin_policy::dmarc_forensic_retention_warns` →
/// whether a forensic-report retention of `days` earns the page's PII warning
/// (past the 30-day default). Sibling of `dmarcForensicModeOptions`.
#[wasm_bindgen(js_name = dmarcForensicRetentionWarns)]
pub fn dmarc_forensic_retention_warns(days: u32) -> bool {
    fauna_client_mail_settings::admin_policy::dmarc_forensic_retention_warns(days)
}

/// `fauna_client_mail_settings::dmarc_report_window_options` → the
/// `admin-mail-reports-window-select` windows in days, in render order.
#[wasm_bindgen(js_name = dmarcReportWindowOptions)]
pub fn dmarc_report_window_options() -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::dmarc_report_window_options())
}

/// `fauna_client_mail_settings::admin_policy::imap_delete_nonempty_options` →
/// the two `admin-mail-imap-delete-nonempty-select` values in render order.
/// Sibling of `fcrdnsModeOptions`; the same page's other raw-value picker.
#[wasm_bindgen(js_name = imapDeleteNonemptyOptions)]
pub fn imap_delete_nonempty_options() -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::admin_policy::imap_delete_nonempty_options())
}

impl WasmDnsManagementMachine {
    /// Build the **managed-mode** variant — adds the client-held DNS-provider
    /// credential store (the account's `fauna.state.dns` row, read and written
    /// through this tab's account runtime) + the publish/verify provider seam on
    /// top of the read/verify surface. The store waits for the runtime when the
    /// tab has not started it yet — the SPA starts it only once the
    /// conversations manager exists, and onboarding's seal-at-capture builds
    /// this machine at `LoggedIn`, before that. Takes the actor's 32-byte
    /// ed25519 `secret` for the issuance seal. Called by the
    /// `WsRpcClient::dnsManagementMachineWithCredentials` factory in `src/rpc.rs`.
    /// The `snapshot`/`hydrate`/`dispatch` surface is the macro's — only the
    /// machine wiring differs, so the `admin-dns` page drives one type whether or
    /// not it holds credentials.
    pub(crate) fn build_with_credentials(
        client: InnerClient,
        secret: Vec<u8>,
    ) -> Result<Self, JsValue> {
        let arr: [u8; 32] = secret
            .try_into()
            .map_err(|_| JsValue::from_str("secret must be 32 bytes"))?;
        let keypair = ActorKeypair::from_secret(arr);
        let machine = build_dns_management_machine_with_credentials(
            client,
            keypair,
            std::sync::Arc::new(crate::account_runtime::handle),
        );
        #[cfg(feature = "test-helpers")]
        let machine = match e2e_acme_directory_seed()
            .and_then(|url| fauna_client_dns::e2e_acme_seam::web_seam_from_directory(&url))
        {
            Some(seam) => machine.with_acme_order_test_seam(seam),
            None => machine,
        };
        Ok(Self {
            inner: Rc::new(machine),
        })
    }
}

/// The e2e ACME directory seed's web reading (`e2e-gated-seeds.md` § The ACME
/// directory seed → *The web order*): the harness's web launch writes the
/// pebble directory into this origin's `localStorage` under the native
/// variable's own name, as it writes the e2e trust seed
/// (`account_runtime::e2e_seeded_identity`). The credentialed constructor
/// above — the one caller of the wasm builder — installs it, so both order
/// arms replace the directory and otherwise take the production path.
#[cfg(feature = "test-helpers")]
fn e2e_acme_directory_seed() -> Option<String> {
    web_sys::window()?
        .local_storage()
        .ok()
        .flatten()?
        .get_item(fauna_client_dns::e2e_acme_seam::E2E_ACME_DIRECTORY_ENV)
        .ok()
        .flatten()
}

#[wasm_bindgen]
impl WasmDnsManagementMachine {
    /// The deployment "Fauna controls DNS" master-switch state over the current
    /// snapshot — active ⟺ ≥1 active domain and every active domain is effectively
    /// managed. `activeDomains` is the `admin-dns` active set (the
    /// `WasmLocalDomainMachine` snapshot's `active` domain names) the page already
    /// holds; empty ⇒ off. Lets the web `admin-dns` page drop its hand-coded
    /// `allManaged` derived in favour of the shared projection
    /// ([`fauna_client_dns::DnsSnapshot::all_domains_managed`]).
    #[wasm_bindgen(js_name = allDomainsManaged)]
    pub fn all_domains_managed(&self, active_domains: Vec<String>) -> bool {
        self.inner.all_domains_managed(active_domains)
    }

    /// One tick of the open page's background re-check
    /// ([`fauna_client_dns::DnsManagementMachine::background_recheck`]): re-read
    /// the matrix and verify it, re-publishing whatever managed record public DNS
    /// no longer serves. Resolves `undefined`; a failure lands on the snapshot's
    /// `error`, as a tapped re-check's would.
    #[wasm_bindgen(js_name = backgroundRecheck)]
    pub fn background_recheck(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.background_recheck().await;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Phase 1 of one certificate auto-renew tick
    /// ([`fauna_client_dns::DnsManagementMachine::auto_renew_scan`],
    /// `tls-certificates.md` § C.3): refresh the matrix and the served-cert
    /// health, then the domains due now — a `string[]`, empty when nothing is
    /// due (and then the caller resolves no nest id and issues nothing). A thin
    /// binding: the decision is the shared crate's.
    #[wasm_bindgen(js_name = autoRenewScan)]
    pub fn auto_renew_scan(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move { crate::rpc::to_js(&m.auto_renew_scan().await) })
    }

    /// Phase 2 of one certificate auto-renew tick
    /// ([`fauna_client_dns::DnsManagementMachine::auto_renew_issue`]): issue each
    /// domain `autoRenewScan` returned to `targetNestId` (the connection-bound
    /// nest, `LinkedNestsMachine::bound_nest_id`), each failure non-fatal, then
    /// re-read cert status. Resolves the pass as `{ issued: string[], failed:
    /// { domain, error }[] }`; the pass writes `AUTO_RENEW_PASS_LOG_LINE`.
    #[wasm_bindgen(js_name = autoRenewIssue)]
    pub fn auto_renew_issue(
        &self,
        domains: Vec<String>,
        target_nest_id: Vec<u8>,
    ) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            crate::rpc::to_js(&m.auto_renew_issue(domains, target_nest_id).await)
        })
    }

    /// Re-read the matrix and verify every domain
    /// ([`fauna_client_dns::DnsManagementMachine::recheck_matrix`]) — what the
    /// page runs after a local-domain action that moved the matrix
    /// ([`local_domain_action_moves_record_matrix`]). Resolves `undefined`; a
    /// failure lands on the snapshot's `error`.
    #[wasm_bindgen(js_name = recheckMatrix)]
    pub fn recheck_matrix(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.recheck_matrix().await;
            Ok(JsValue::UNDEFINED)
        })
    }
}

// ── admin-dns `Possibility` faces (`docs/goal/ui/README.md` § Offer only what
// is possible; the ruling is `docs/goal/behavior/dns-management.md` § Errors &
// edge cases) ───────────────────────────────────────────────────────────────
//
// The wasm twins of the UniFFI faces in `fauna-ffi`'s `mail_admin`: each
// forwards one shared answer (`fauna_client_dns::affordances`,
// `fauna_client_mail_settings::domain_forms`) over the snapshot the page
// already holds — the machine's own `snapshot()` JSON handed back, `null` until
// that read resolved — and returns the `Possibility` JSON
// (`{state: "possible"}` / `{state: "blocked", reason}` / `{state: "absent"}`)
// the SPA paints with `paintPossibility`.

fn from_js_opt<T: serde::de::DeserializeOwned>(v: JsValue) -> Result<Option<T>, JsValue> {
    if v.is_null() || v.is_undefined() {
        return Ok(None);
    }
    serde_wasm_bindgen::from_value(v)
        .map(Some)
        .map_err(|e| JsValue::from_str(&e.to_string()))
}

/// `admin-dns-domain-mode` on `domain`, switching to `managed`.
#[wasm_bindgen(js_name = dnsSetModePossibility)]
pub fn dns_set_mode_possibility(
    dns: JsValue,
    domain: &str,
    managed: bool,
) -> Result<JsValue, JsValue> {
    let dns: Option<fauna_client_dns::DnsSnapshot> = from_js_opt(dns)?;
    to_js(&match dns {
        Some(dns) => dns.set_mode_possibility(domain, managed),
        None => fauna_core::possibility::Possibility::once_read(false),
    })
}

/// `admin-dns-manage-all-toggle`, switching to `managed`, over the DNS read and
/// the active domain names (`null` = that read has not resolved).
#[wasm_bindgen(js_name = dnsManageAllPossibility)]
pub fn dns_manage_all_possibility(
    dns: JsValue,
    active_domains: JsValue,
    managed: bool,
) -> Result<JsValue, JsValue> {
    let dns: Option<fauna_client_dns::DnsSnapshot> = from_js_opt(dns)?;
    let active: Option<Vec<String>> = from_js_opt(active_domains)?;
    to_js(&fauna_client_dns::affordances::manage_all_possibility(
        dns.as_ref(),
        active.as_deref(),
        managed,
    ))
}

/// `admin-dns-add-credential-submit-button`: `values` is what has been typed
/// into each of the picked provider's DNS fields (blank when untouched).
#[wasm_bindgen(js_name = dnsCredentialDraftPossibility)]
pub fn dns_credential_draft_possibility(
    provider_picked: bool,
    values: Vec<String>,
) -> Result<JsValue, JsValue> {
    let fields: Vec<(&str, &str)> = values.iter().map(|v| ("", v.as_str())).collect();
    to_js(&fauna_client_dns::affordances::credential_draft_possibility(provider_picked, &fields))
}

/// `admin-dns-cert-issue-button` on `domain`, over the snapshot's `pending_cert`.
#[wasm_bindgen(js_name = dnsCertIssuePossibility)]
pub fn dns_cert_issue_possibility(pending: JsValue, domain: &str) -> Result<JsValue, JsValue> {
    let pending: Option<fauna_client_dns::PendingCertIssue> = from_js_opt(pending)?;
    to_js(&fauna_client_dns::affordances::cert_issue_possibility(
        pending.as_ref(),
        domain,
    ))
}

/// `admin-dns-cert-delegate-button`: `delegate_possibility` over the zones
/// the held credentials cover — blocked until one does.
#[wasm_bindgen(js_name = dnsDelegatePossibility)]
pub fn dns_delegate_possibility(credential_zones: Vec<String>) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_dns::affordances::delegate_possibility(
        &credential_zones,
    ))
}

/// `admin-dns-cert-delegate-submit-button`: `delegate_submit_possibility` —
/// blocked until the picked zone is one a held credential covers.
#[wasm_bindgen(js_name = dnsDelegateSubmitPossibility)]
pub fn dns_delegate_submit_possibility(
    credential_zones: Vec<String>,
    target_zone: &str,
) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_dns::affordances::delegate_submit_possibility(
        &credential_zones,
        target_zone,
    ))
}

/// `admin-dns-add-domain-submit-button`.
#[wasm_bindgen(js_name = localDomainAddPossibility)]
pub fn local_domain_add_possibility(domains: JsValue, draft: &str) -> Result<JsValue, JsValue> {
    let domains: Option<LocalDomainsSnapshot> = from_js_opt(domains)?;
    to_js(
        &fauna_client_mail_settings::domain_forms::add_domain_possibility(domains.as_ref(), draft),
    )
}

/// `admin-dns-domain-remove-button` on `row` (one `active` entry).
#[wasm_bindgen(js_name = localDomainRemovePossibility)]
pub fn local_domain_remove_possibility(row: JsValue) -> Result<JsValue, JsValue> {
    let row: LocalDomainView = from_js(row)?;
    to_js(&fauna_client_mail_settings::domain_forms::remove_possibility(&row))
}

/// `admin-dns-domain-rename-button` (the primary row).
#[wasm_bindgen(js_name = localDomainRenamePossibility)]
pub fn local_domain_rename_possibility(domains: JsValue) -> Result<JsValue, JsValue> {
    let domains: LocalDomainsSnapshot = from_js(domains)?;
    to_js(&fauna_client_mail_settings::domain_forms::rename_possibility(&domains))
}

/// `admin-dns-domain-promote-button` (a non-primary row).
#[wasm_bindgen(js_name = localDomainPromotePossibility)]
pub fn local_domain_promote_possibility(domains: JsValue) -> Result<JsValue, JsValue> {
    let domains: LocalDomainsSnapshot = from_js(domains)?;
    to_js(&fauna_client_mail_settings::domain_forms::promote_possibility(&domains))
}

/// `admin-dns-rename-submit-button`.
#[wasm_bindgen(js_name = localDomainRenameDraftPossibility)]
pub fn local_domain_rename_draft_possibility(
    domains: JsValue,
    target: &str,
    grace_days: &str,
) -> Result<JsValue, JsValue> {
    let domains: Option<LocalDomainsSnapshot> = from_js_opt(domains)?;
    to_js(
        &fauna_client_mail_settings::domain_forms::rename_draft_possibility(
            domains.as_ref(),
            target,
            grace_days,
        ),
    )
}

/// `admin-dns-rename-extend-button`.
#[wasm_bindgen(js_name = localDomainExtendDraftPossibility)]
pub fn local_domain_extend_draft_possibility(days: &str) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_mail_settings::domain_forms::extend_draft_possibility(days))
}

// The mail, calendar and aliases forms' draft-validity answers (`admin.md`
// § Errors & edge cases → *A form's submit is live only for a draft the nest
// would accept*) — the wasm twins of the UniFFI draft faces. The SPA paints
// each submit from the answer folded after its read gate and asks again at
// the press.

/// A mail group's save:
/// `fauna_client_mail_settings::admin_policy::knobs_draft_possibility` over
/// the group's `u32` drafts, its `u64` drafts and its one-number-per-line
/// lists — never saved with the stored value for a draft that does not parse.
#[wasm_bindgen(js_name = mailKnobsDraftPossibility)]
pub fn mail_knobs_draft_possibility(
    counts: Vec<String>,
    counts_u64: Vec<String>,
    lists: Vec<String>,
) -> Result<JsValue, JsValue> {
    to_js(
        &fauna_client_mail_settings::admin_policy::knobs_draft_possibility(
            &counts,
            &counts_u64,
            &lists,
        ),
    )
}

/// `admin-mail-microsoft-save-button`:
/// `fauna_client_mail_settings::admin_policy::microsoft_draft_possibility`.
#[wasm_bindgen(js_name = mailMicrosoftDraftPossibility)]
pub fn mail_microsoft_draft_possibility(client_id: &str, tenant: &str) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_mail_settings::admin_policy::microsoft_draft_possibility(client_id, tenant))
}

/// `admin-calendar-caldav-port-save-button`:
/// `CaldavPolicyMachine::port_draft_possibility`.
#[wasm_bindgen(js_name = caldavPortDraftPossibility)]
pub fn caldav_port_draft_possibility(draft: &str) -> Result<JsValue, JsValue> {
    to_js(&CaldavPolicyMachine::port_draft_possibility(draft))
}

/// The aliases page's forwarder add: `ForwarderMachine::create_draft_possibility`.
#[wasm_bindgen(js_name = forwarderCreateDraftPossibility)]
pub fn forwarder_create_draft_possibility(
    local_domain: &str,
    pattern: &str,
    forward_target: &str,
) -> Result<JsValue, JsValue> {
    to_js(&ForwarderMachine::create_draft_possibility(
        local_domain,
        pattern,
        forward_target,
    ))
}

/// The day count a grace or extend draft names, `undefined` for a blank draft
/// (the nest's default) — and for an invalid one, which the caller has already
/// refused through the draft's answer, so it is never silently defaulted.
#[wasm_bindgen(js_name = localDomainRenameDays)]
pub fn local_domain_rename_days(draft: &str) -> Option<i32> {
    fauna_client_mail_settings::domain_forms::parse_rename_days(draft)
        .ok()
        .flatten()
        .map(|d| d as i32)
}

wasm_admin_machine!(
    /// Web `admin-dns` page — list / add / remove / restore / update the
    /// mail-hosting domains.
    WasmLocalDomainMachine,
    LocalDomainMachine,
    LocalDomainAction,
    build_local_domains_machine,
);

#[wasm_bindgen]
impl WasmLocalDomainMachine {
    /// Open the remove-confirm dialog for `domain`
    /// ([`LocalDomainMachine::arm_remove_domain`]). Synchronous — it reaches no
    /// nest — so the page repaints from `snapshot().remove_confirm_domain` on
    /// the click's own frame.
    #[wasm_bindgen(js_name = armRemoveDomain)]
    pub fn arm_remove_domain(&self, domain: String) {
        self.inner.arm_remove_domain(domain);
    }

    /// Close the remove-confirm dialog with nothing removed
    /// ([`LocalDomainMachine::cancel_remove_domain`]).
    #[wasm_bindgen(js_name = cancelRemoveDomain)]
    pub fn cancel_remove_domain(&self) {
        self.inner.cancel_remove_domain();
    }
}

/// `fauna_client_mail_settings::local_domains::local_domain_action_moves_record_matrix`
/// → whether a `LocalDomainAction` (the same JSON the machine's `dispatch`
/// takes) moves the record matrix, so the page re-checks it before its next
/// render (`mail-multidomain.md` § Wizard steps, step 8).
#[wasm_bindgen(js_name = localDomainActionMovesRecordMatrix)]
pub fn local_domain_action_moves_record_matrix(action: JsValue) -> Result<bool, JsValue> {
    let action: LocalDomainAction = crate::rpc::from_js(action)?;
    Ok(action.moves_record_matrix())
}

/// `fauna_client_mail_settings::local_domains::remove_confirm_title` → the
/// remove-confirm dialog's title as a `LocalizedText` `{ key, args }` the SPA
/// resolves through `resolveLocalized`.
#[wasm_bindgen(js_name = removeConfirmTitle)]
pub fn remove_confirm_title(domain: String) -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::local_domains::remove_confirm_title(domain))
}

/// `fauna_client_mail_settings::local_domains::remove_confirm_body` → the
/// remove-confirm dialog's body as a `LocalizedText`, beside
/// `removeConfirmTitle`.
#[wasm_bindgen(js_name = removeConfirmBody)]
pub fn remove_confirm_body(domain: String) -> Result<JsValue, JsValue> {
    crate::rpc::to_js(&fauna_client_mail_settings::local_domains::remove_confirm_body(domain))
}

wasm_admin_machine!(
    /// Web `admin-bridges-pending` page — the pending-bridge approval feed +
    /// deployment-wide mail-enable toggle.
    WasmBridgeApprovalMachine,
    BridgeApprovalMachine,
    BridgeApprovalAction,
    build_bridge_approval_machine,
);

#[wasm_bindgen]
impl WasmBridgeApprovalMachine {
    /// Open the confirm dialog for `confirm` (a `BridgeConfirm` JS object:
    /// `{ Reject: { pubkey_hex } }` / `{ Rotate: { pubkey_hex } }`). Sync, so
    /// the page paints the dialog in the click's own frame; read it back as
    /// `snapshot().armed`.
    #[wasm_bindgen(js_name = arm)]
    pub fn arm(&self, confirm: JsValue) -> Result<(), JsValue> {
        let confirm: BridgeConfirm = from_js(confirm)?;
        self.inner.arm(confirm);
        Ok(())
    }

    /// The open dialog's cancel button: close it, no write.
    #[wasm_bindgen(js_name = disarm)]
    pub fn disarm(&self) {
        self.inner.disarm();
    }

    /// Whether the open reject / rotate confirm is live
    /// (`docs/goal/behavior/admin.md` § Errors & edge cases, *Controls wait
    /// for their read*): `BridgeApprovalMachine::confirm_possibility` —
    /// blocked `common.in_flight` while an act is on its way, so a second
    /// press is refused with that reason, never the machine's raw
    /// invalid-state error. Sync.
    #[wasm_bindgen(js_name = confirmPossibility)]
    pub fn confirm_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.confirm_possibility())
    }

    /// The confirm press's synchronous half:
    /// `BridgeApprovalMachine::begin_confirm` marks the armed act in flight
    /// before the `Confirm` dispatch runs, so the confirm paints in flight in
    /// the click's own frame. `false` (nothing changed) when the confirm is
    /// not possible — refuse with [`Self::confirm_possibility`]'s reason.
    #[wasm_bindgen(js_name = beginConfirm)]
    pub fn begin_confirm(&self) -> bool {
        self.inner.begin_confirm()
    }

    /// Where the pending / approved list read stands —
    /// `BridgeApprovalMachine::read_state` as the SPA's read word
    /// (`pending` | `failed` | `resolved`): each section paints loading or
    /// failed until it resolves, and only then its empty text.
    #[wasm_bindgen(js_name = readState)]
    pub fn read_state(&self) -> String {
        crate::read_word(self.inner.read_state()).to_owned()
    }
}

wasm_admin_machine!(
    /// Web flat `admin-mail` policy page — the deployment-wide inbound spam
    /// perimeter + submission AUTH policy form (`admin.md` § Mail /
    /// `mail-policy-config.md` Tier 2/3), backed by the admin read twin
    /// `fauna.bridges.get_mail_config` + the `set_mail_enabled` /
    /// `put_{spam,auth}_policy` writes. The wasm twin of the UniFFI
    /// `build_mail_policy_machine` exposure — an Admin-class machine like
    /// `WasmForwarderMachine`, so the connection-only macro fits. Completes the
    /// two-layer lift so web's gated Bundle B lifts the shared `MailPolicyMachine`
    /// over wasm instead of re-deriving the policy form in TypeScript (priority
    /// #2), parity with the native apps that already drive it over FFI.
    WasmMailPolicyMachine,
    MailPolicyMachine,
    MailPolicyAction,
    build_mail_policy_machine,
);

#[wasm_bindgen]
impl WasmMailPolicyMachine {
    /// Whether the policy page's writes are live — the mail-enable and
    /// new-user auto-enable toggles, every group's save, the rotate and
    /// publish confirms (`docs/goal/behavior/admin.md` § Errors & edge cases,
    /// *Controls wait for their read*): `MailPolicyMachine::write_possibility`
    /// — still loading before the policy read, failed after a failed one, in
    /// flight while a change is on its way. Folded BEFORE a group's draft
    /// answer. Sync.
    #[wasm_bindgen(js_name = writePossibility)]
    pub fn write_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.write_possibility())
    }
}

wasm_admin_machine!(
    /// Web flat `admin-calendar` page — the deployment-wide CalDAV-enable toggle
    /// (`admin.md` § 8 Calendar / `caldav-server.md` § Independent enablement), the
    /// sibling of `WasmMailPolicyMachine`. Hydrates `caldav_enabled` from the admin
    /// read twin `fauna.bridges.get_mail_config` + saves via `set_caldav_enabled`.
    /// The wasm twin of the UniFFI `build_caldav_policy_machine` exposure — an
    /// Admin-class connection-only machine, so the macro fits. Lets web's
    /// `admin/calendar/+page.svelte` lift the shared `CaldavPolicyMachine` over wasm
    /// (priority #2), parity with the native apps driving it over FFI.
    WasmCaldavPolicyMachine,
    CaldavPolicyMachine,
    CaldavPolicyAction,
    build_caldav_policy_machine,
);

#[wasm_bindgen]
impl WasmCaldavPolicyMachine {
    /// Whether `admin-calendar-enabled-toggle` and the port save are live: `CaldavPolicyMachine::toggle_possibility` — the
    /// `get_mail_config` read resolved and no change is on its way
    /// (`docs/goal/behavior/admin.md` § Errors & edge cases, *Controls wait
    /// for their read*). The toggle never paints a guessed `false` before it.
    /// Sync.
    #[wasm_bindgen(js_name = togglePossibility)]
    pub fn toggle_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.toggle_possibility())
    }
}

wasm_admin_machine!(
    /// Web flat `admin-contacts` page — the deployment-wide CardDAV-enable toggle
    /// (`admin.md` § Contacts / `carddav-server.md` § Independent enablement), the
    /// contacts sibling of `WasmCaldavPolicyMachine`. Hydrates `carddav_enabled`
    /// from the admin read twin `fauna.bridges.get_mail_config` + saves via
    /// `set_carddav_enabled`. The wasm twin of the UniFFI
    /// `build_carddav_policy_machine` exposure — an Admin-class connection-only
    /// machine, so the macro fits.
    WasmCarddavPolicyMachine,
    CarddavPolicyMachine,
    CarddavPolicyAction,
    build_carddav_policy_machine,
);

#[wasm_bindgen]
impl WasmCarddavPolicyMachine {
    /// Whether the CardDAV-enable toggle is live: `CarddavPolicyMachine::toggle_possibility` — the
    /// `get_mail_config` read resolved and no change is on its way
    /// (`docs/goal/behavior/admin.md` § Errors & edge cases, *Controls wait
    /// for their read*). The toggle never paints a guessed `false` before it.
    /// Sync.
    #[wasm_bindgen(js_name = togglePossibility)]
    pub fn toggle_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.toggle_possibility())
    }
}

wasm_admin_machine!(
    /// Web flat `admin-files` page — the deployment-wide WebDAV-enable toggle
    /// (`admin.md` § Files / `webdav-server.md` § Independent enablement), the
    /// files sibling of `WasmCarddavPolicyMachine`. Hydrates `webdav_enabled`
    /// from the admin read twin `fauna.bridges.get_mail_config` + saves via
    /// `set_webdav_enabled`. The wasm twin of the UniFFI
    /// `build_webdav_policy_machine` exposure — an Admin-class connection-only
    /// machine, so the macro fits.
    WasmWebdavPolicyMachine,
    WebdavPolicyMachine,
    WebdavPolicyAction,
    build_webdav_policy_machine,
);

#[wasm_bindgen]
impl WasmWebdavPolicyMachine {
    /// Whether the WebDAV-enable toggle is live: `WebdavPolicyMachine::toggle_possibility` — the
    /// `get_mail_config` read resolved and no change is on its way
    /// (`docs/goal/behavior/admin.md` § Errors & edge cases, *Controls wait
    /// for their read*). The toggle never paints a guessed `false` before it.
    /// Sync.
    #[wasm_bindgen(js_name = togglePossibility)]
    pub fn toggle_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.toggle_possibility())
    }
}

wasm_admin_machine!(
    /// Web `admin-aliases` page (forwarder half) — admin **external forwarders**
    /// (`admin.md` § 4 / `mail-aliases.md` § Kind 7, ratified 2026-06-01): map an
    /// address on a hosted local domain to an external destination with no local
    /// mailbox. Drives the Admin-class `ForwarderMachine`
    /// (`fauna.bridges.{create,list,delete}_forwarder` over `MailAdminClient`),
    /// the wasm twin of the UniFFI exposure. Owner is the connection only, so the
    /// macro fits. Unlike the deferred user mail-spam/export/lists surfaces, the
    /// forwarder nest handlers exist, so the page is genuinely green.
    WasmForwarderMachine,
    ForwarderMachine,
    ForwarderAction,
    build_forwarders_machine,
);

#[wasm_bindgen]
impl WasmForwarderMachine {
    /// Whether the add form's domain picker and text fields are live
    /// (`admin.md` § 4, *A forwarder needs a hosted domain*):
    /// `ForwarderMachine::form_possibility` — the read's own answer, then
    /// blocked naming DNS while the nest hosts no local domain. The page
    /// offers `admin-aliases-forwarder-add-domains-step` exactly when this is
    /// blocked with that reason (`admin.aliases_page.no_hosted_domain`), which
    /// a pending read never gives.
    #[wasm_bindgen(js_name = formPossibility)]
    pub fn form_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.form_possibility())
    }

    /// Whether `admin-aliases-forwarder-add-submit-button` can create on
    /// `local_domain` now: `ForwarderMachine::create_possibility`. The create
    /// asks the same answer, so an empty `local_domain` never reaches the nest.
    #[wasm_bindgen(js_name = createPossibility)]
    pub fn create_possibility(&self, local_domain: String) -> Result<JsValue, JsValue> {
        to_js(&self.inner.create_possibility(local_domain))
    }

    /// Whether the forwarder add form and its submit are live
    /// (`docs/goal/behavior/admin.md` § Errors & edge cases, *Controls wait
    /// for their read*): `ForwarderMachine::add_possibility` — the forwarder
    /// and local-domain read resolved and no change is on its way. Folded
    /// before the form and draft answers.
    #[wasm_bindgen(js_name = addPossibility)]
    pub fn add_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.add_possibility())
    }

    /// Where the forwarder and local-domain read stands —
    /// `ForwarderMachine::read_state` as the SPA's read word
    /// (`pending` | `failed` | `resolved`).
    #[wasm_bindgen(js_name = readState)]
    pub fn read_state(&self) -> String {
        crate::read_word(self.inner.read_state()).to_owned()
    }
}

wasm_admin_machine!(
    /// Web `admin-mail-reports` page — the DMARC aggregate reports peer mail
    /// servers send about this nest's domains (`dmarc-reporting.md` § Admin pane
    /// summary surface): the window totals, the top lists, the report rows and
    /// the raw view, all folded in the shared `DmarcReportsMachine`
    /// (`list_dmarc_aggregate_reports` / `get_dmarc_aggregate_report` over
    /// `MailAdminClient`). The wasm twin of the UniFFI exposure — Admin-class,
    /// connection-only, so the macro fits.
    WasmDmarcReportsMachine,
    DmarcReportsMachine,
    DmarcReportsAction,
    build_dmarc_reports_machine,
);

wasm_admin_machine!(
    /// Web user-facing `mail-aliases` page — a person manages **their own**
    /// per-account mail addresses (exact / wildcard / disposable), each with a
    /// label, spam-threshold / rate-limit override, and disable / revoke /
    /// delete controls. Drives the User-class `MailAccountClient`
    /// (`fauna.bridges.{list,create,update,revoke,delete}_account_alias` +
    /// `generate_disposable_alias`). The wasm twin of the UniFFI exposure; same
    /// `snapshot`/`hydrate`/`dispatch` surface as the four admin wrappers (its
    /// builder takes only the connection, so the macro fits).
    /// See `docs/goal/behavior/mail-aliases.md` § Aliases UX.
    WasmMailAliasesMachine,
    MailAliasesMachine,
    MailAliasesAction,
    build_mail_aliases_machine,
);

#[wasm_bindgen]
impl WasmMailAliasesMachine {
    /// `MailAliasesSnapshot::create_possibility` over the machine's LIVE
    /// snapshot — the one answer add, import and the disposable mint paint
    /// from (`docs/goal/ui/mail-settings.md` § Errors & edge cases, *The
    /// in-page predicates*), in `Possibility`'s serde form. Sync.
    #[wasm_bindgen(js_name = createPossibility)]
    pub fn create_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().create_possibility())
    }

    /// `mail-aliases-add-sheet-submit-button`'s answer —
    /// `MailAliasesSnapshot::submit_possibility(editing, kind, pattern)` over
    /// the LIVE snapshot: the create gate (a create only), then the typed
    /// pattern for an exact or wildcard alias. `kind` is the sheet's
    /// `AliasKind` (its serde variant name). Sync.
    #[wasm_bindgen(js_name = submitPossibility)]
    pub fn submit_possibility(
        &self,
        editing: bool,
        kind: JsValue,
        pattern: &str,
    ) -> Result<JsValue, JsValue> {
        let kind: fauna_client_mail_settings::AliasKind = from_js(kind)?;
        to_js(
            &self
                .inner
                .snapshot()
                .submit_possibility(editing, kind, pattern),
        )
    }
}

/// `mail-aliases-list-item-disabled-toggle`, `-edit-button`, `-revoke-button`
/// and `-overflow-menu`: `AliasView::row_controls_possibility` over a
/// snapshot row — absent on the canonical row.
#[wasm_bindgen(js_name = mailAliasRowControlsPossibility)]
pub fn mail_alias_row_controls_possibility(view: JsValue) -> Result<JsValue, JsValue> {
    let view: fauna_client_mail_settings::AliasView = from_js(view)?;
    to_js(&view.row_controls_possibility())
}

/// Web user-facing `mail-spam` page (a sub-section of the mail-settings family) —
/// a person manages **their own** per-account spam classifier: reset the training
/// model, opt in/out of the deployment baseline, and undo individual training
/// events from the history. Same `snapshot`/`hydrate`/`dispatch` surface as the
/// macro wrappers, but a **bespoke** (non-macro) wrapper because undo of a
/// **client-written (sealed)** training row runs the reseal loop, which needs the
/// actor's MSEK — so the builder takes the actor `secret` + the deployment
/// `node_url` (to build the `MailSettingsMachine` sealed-model writer), exactly
/// like `WasmMailSettingsMachine`'s extra-arg shape, which the one-arg
/// `wasm_admin_machine!` macro can't express (`mail-spam.md` § Encrypted-mode
/// interaction). A server-written (plaintext) row still undoes via the server
/// path. See `docs/goal/behavior/mail-spam.md`.
#[wasm_bindgen]
pub struct WasmMailSpamMachine {
    inner: Rc<MailSpamMachine>,
}

impl WasmMailSpamMachine {
    /// Build over the SPA's browser WS-RPC client. Called by the
    /// `WsRpcClient::mailSpamMachine` factory in `src/rpc.rs`.
    pub(crate) fn build(
        client: InnerClient,
        secret: Vec<u8>,
        node_url: String,
    ) -> Result<Self, JsValue> {
        let arr: [u8; 32] = secret
            .try_into()
            .map_err(|_| JsValue::from_str("secret must be 32 bytes"))?;
        let keypair = ActorKeypair::from_secret(arr);
        Ok(Self {
            inner: Rc::new(build_mail_spam_machine(
                client,
                keypair,
                crate::account_runtime::mail_store(),
                &node_url,
                crate::account_runtime::ledger_seam(),
            )),
        })
    }
}

#[wasm_bindgen]
impl WasmMailSpamMachine {
    /// The rendered snapshot as a plain JS object (sync).
    #[wasm_bindgen(js_name = snapshot)]
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot())
    }

    /// Initial page load. Resolves `undefined`; read state via `snapshot()`.
    #[wasm_bindgen(js_name = hydrate)]
    pub fn hydrate(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.hydrate().await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Dispatch an action (a JS object decoded into `MailSpamAction`). Resolves
    /// `undefined` on success; read state via `snapshot()`.
    #[wasm_bindgen(js_name = dispatch)]
    pub fn dispatch(&self, action: JsValue) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let action: MailSpamAction = from_js(action)?;
            m.dispatch(action).await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }
}

/// Web user-facing `mail-export` page (a sub-section of the mail-settings
/// family) — a person exports **their own** whole mailbox in a standard format
/// (mbox / Maildir++ / EML-zip) over a resumable wizard (format → scope →
/// confirm → progress → done). Drives the User-class `MailExportMachine`; the
/// wizard's step nav + scope edits are client-side, only
/// `Start`/`Pause`/`Resume`/`Cancel`/`Download`/`Discard` touch the nest.
///
/// Bespoke rather than `wasm_admin_machine!`, for two reasons the one-arg macro
/// can't express. The machine has **key custody** — the run mints and wraps a
/// per-session key and opens every record under the account's MSEK — so the
/// builder takes the actor `secret` + the deployment `node_url`, as
/// `WasmMailSpamMachine` does, plus the user's `handle` (the archive's root
/// directory) and the page's save port (§ Download flow's browser half,
/// `mail_export_delivery.rs`). And it exposes the two calls custody obliges
/// the page to make: `runExport` (spawned after a `Start`/`Resume` that lands
/// `Running` — custody without the spawn would open a session nothing drives)
/// and `setActorHandle`. See `docs/goal/behavior/mail-export.md`.
#[wasm_bindgen]
pub struct WasmMailExportMachine {
    inner: Rc<MailExportMachine>,
}

impl WasmMailExportMachine {
    /// Build over the SPA's browser WS-RPC client. Called by the
    /// `WsRpcClient::mailExportMachine` factory in `src/rpc.rs`.
    pub(crate) fn build(
        client: InnerClient,
        secret: Vec<u8>,
        node_url: String,
        handle: String,
        save_port: MailExportSavePort,
    ) -> Result<Self, JsValue> {
        let arr: [u8; 32] = secret
            .try_into()
            .map_err(|_| JsValue::from_str("secret must be 32 bytes"))?;
        let keypair = ActorKeypair::from_secret(arr);
        let delivery = Arc::new(WebExportArchiveDelivery::new(client.clone(), save_port));
        Ok(Self {
            inner: Rc::new(build_mail_export_machine(
                client,
                keypair,
                crate::account_runtime::mail_store(),
                &node_url,
                &handle,
                delivery,
            )),
        })
    }
}

#[wasm_bindgen]
impl WasmMailExportMachine {
    /// The rendered snapshot as a plain JS object (sync).
    #[wasm_bindgen(js_name = snapshot)]
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot())
    }

    /// Initial page load. Resolves `undefined`; read state via `snapshot()`.
    #[wasm_bindgen(js_name = hydrate)]
    pub fn hydrate(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.hydrate().await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Dispatch an action (a JS object decoded into `MailExportAction`).
    /// Resolves `undefined` on success; read state via `snapshot()`.
    #[wasm_bindgen(js_name = dispatch)]
    pub fn dispatch(&self, action: JsValue) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let action: MailExportAction = from_js(action)?;
            m.dispatch(action).await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// The chunk-relay drive loop (`MailExportMachine::run_export`). The page
    /// calls it once after each `Start`/`Resume` that lands a `Running`
    /// session and does not await it: the loop mutates the machine's own
    /// snapshot as it goes (a failure lands on the snapshot's `error`), and the
    /// page's progress tick is what repaints it.
    #[wasm_bindgen(js_name = runExport)]
    pub fn run_export(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.run_export().await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Refresh the user's handle — the name of the archive's root directory
    /// and of the saved file. The page calls it at the gesture, before a
    /// `Start`, `Resume` or `Download`, since the handle can arrive or change
    /// after the machine is built.
    #[wasm_bindgen(js_name = setActorHandle)]
    pub fn set_actor_handle(&self, handle: String) {
        self.inner.set_actor_handle(handle);
    }

    /// `wizard-next-button`'s answer — `MailExportSnapshot::next_possibility`
    /// over the LIVE snapshot with the Scope step's typed date drafts folded
    /// in (`mail_export_next_possibility`; `mail-export.md` § Wizard steps), in
    /// `Possibility`'s serde form. Sync.
    #[wasm_bindgen(js_name = nextPossibility)]
    pub fn next_possibility(&self, date_from: &str, date_to: &str) -> Result<JsValue, JsValue> {
        to_js(&fauna_client_mail_settings::mail_export_next_possibility(
            self.inner.snapshot(),
            date_from,
            date_to,
        ))
    }

    /// `mail-export-start-button`'s answer —
    /// `MailExportSnapshot::start_possibility`. Sync.
    #[wasm_bindgen(js_name = startPossibility)]
    pub fn start_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().start_possibility())
    }

    /// `mail-export-pause-button`, `-resume-button`, `-cancel-button`'s
    /// answer — `MailExportSnapshot::run_control_possibility` (absent on a
    /// failed export, `mail-export.md`). Sync.
    #[wasm_bindgen(js_name = runControlPossibility)]
    pub fn run_control_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().run_control_possibility())
    }
}

wasm_admin_machine!(
    /// Web user-facing `mail-import` page — the export twin's mirror image: a
    /// person pulls their existing mail from a foreign IMAP server (Gmail /
    /// Outlook / iCloud / generic) into their Fauna mailbox over a five-screen
    /// wizard (source → scope → confirm → progress → done). Drives the
    /// User-class `MailImportMachine`; owner-scoped, so the builder takes only
    /// the connection (the macro fits).
    ///
    /// ⚠ **On web this machine has one real seam and one stub**, and the split
    /// is the opposite of the export twin's. `MailImportNest` is REAL here
    /// (`MailImportClient<WsRpcClient>`, wasm-clean) — so hydrate, the session
    /// list, and pause/resume/cancel on an already-open session all work
    /// against the nest. `ImportSourceNest` is the stub: the web IMAP transport
    /// (sans-io `rustls` over the relay) is unbuilt and the relay host is
    /// undeployed, so `Connect` returns the honest `Rejected`
    /// (`mailbox-migration.md` § Implementation status today — the last unbuilt
    /// leg). The page therefore ships the reduced slice and says so, rather
    /// than hiding a control that cannot work. See `mailbox-migration.md`.
    WasmMailImportMachine,
    MailImportMachine,
    MailImportAction,
    build_mail_import_machine,
);

#[wasm_bindgen]
impl WasmMailImportMachine {
    /// `MailImportSnapshot::outlook_source_possibility` over the machine's
    /// LIVE snapshot — whether the source picker offers Outlook and its
    /// sign-in (`mailbox-migration.md`; `docs/goal/ui/mail-settings.md` §
    /// Errors & edge cases, *The in-page predicates*), in `Possibility`'s
    /// serde form. Absent on web until the sign-in transport exists. Sync.
    #[wasm_bindgen(js_name = outlookSourcePossibility)]
    pub fn outlook_source_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().outlook_source_possibility())
    }

    /// `wizard-next-button`'s answer — `MailImportSnapshot::next_possibility`
    /// over the LIVE snapshot with the Scope step's typed since-date draft
    /// folded in (`mail_import_next_possibility`; `mailbox-migration.md`),
    /// in `Possibility`'s serde form. Sync.
    #[wasm_bindgen(js_name = nextPossibility)]
    pub fn next_possibility(&self, date_from: &str) -> Result<JsValue, JsValue> {
        to_js(&fauna_client_mail_settings::mail_import_next_possibility(
            self.inner.snapshot(),
            date_from,
        ))
    }

    /// `mail-import-start-button`'s answer —
    /// `MailImportSnapshot::start_possibility`. Sync.
    #[wasm_bindgen(js_name = startPossibility)]
    pub fn start_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().start_possibility())
    }

    /// `mail-import-pause-button`, `-resume-button`, `-cancel-button`'s
    /// answer — `MailImportSnapshot::run_control_possibility` (absent on a
    /// failed import). Sync.
    #[wasm_bindgen(js_name = runControlPossibility)]
    pub fn run_control_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().run_control_possibility())
    }

    /// `mail-import-dismiss-button`'s answer — `dismiss_possibility` (a
    /// failed import's one control). Sync.
    #[wasm_bindgen(js_name = dismissPossibility)]
    pub fn dismiss_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().dismiss_possibility())
    }

    /// `mail-import-restart-button`'s answer — `restart_possibility`. Sync.
    #[wasm_bindgen(js_name = restartPossibility)]
    pub fn restart_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().restart_possibility())
    }

    /// `mail-import-quota-skip-rest-button`'s answer — `skip_rest_possibility`.
    /// Sync.
    #[wasm_bindgen(js_name = skipRestPossibility)]
    pub fn skip_rest_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().skip_rest_possibility())
    }

    /// `mail-import-source-forget-button`'s answer —
    /// `forget_source_possibility`. Sync.
    #[wasm_bindgen(js_name = forgetSourcePossibility)]
    pub fn forget_source_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().forget_source_possibility())
    }
}

wasm_admin_machine!(
    /// Web user-facing `mail-lists` page (a sub-section of the mail-settings
    /// family) — a person manages **their own** per-account mailing lists (a list
    /// is a sixth alias kind): create / edit / delete a list, each with a friendly
    /// name, a send-from address on one of the user's domains, optional List-Help /
    /// List-Archive URLs, and a per-send recipient cap. Drives the User-class
    /// `MailListsMachine` (`fauna.bridges.{list,create,update,delete}_account_list`).
    /// Owner-scoped, so the builder takes only the connection (the macro fits). The
    /// list backend is unbuilt (`mail-mass-mailing.md` § Implementation status
    /// today), so the page surfaces the honest "unimplemented" rejection until it
    /// lands — never faked. The per-list members drill-down is the bespoke
    /// `WasmMailListMembersMachine` below. See `docs/goal/behavior/mail-mass-mailing.md`.
    WasmMailListsMachine,
    MailListsMachine,
    MailListsAction,
    build_mail_lists_machine,
);

#[wasm_bindgen]
impl WasmMailListsMachine {
    /// `MailListsSnapshot::create_possibility` over the machine's LIVE
    /// snapshot — the one answer the list add paints from and the machine's
    /// Create asks (`docs/goal/ui/mail-settings.md` § Errors & edge cases,
    /// *The in-page predicates*), in `Possibility`'s serde form. Sync.
    #[wasm_bindgen(js_name = createPossibility)]
    pub fn create_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().create_possibility())
    }
}

/// `fauna_client_mail_settings::archive_url_needs_confirm` — whether the
/// add/edit sheet's Submit must first arm with `mail_lists.archive_off_server_confirm`
/// (an archive link off the user's own domains goes out with every message;
/// `mail-mass-mailing.md` § Don't do these). The web door for the predicate the
/// native apps reach through UniFFI, so the SPA never re-derives the host check.
#[wasm_bindgen(js_name = archiveUrlNeedsConfirm)]
pub fn archive_url_needs_confirm(
    archive_url: String,
    saved_archive_url: Option<String>,
    local_domains: Vec<String>,
) -> bool {
    fauna_client_mail_settings::archive_url_needs_confirm(
        archive_url,
        saved_archive_url,
        local_domains,
    )
}

/// Web user-facing `mail-list-members` page (the per-list members drill-down off
/// `mail-lists`) — add / batch-import / unsubscribe / resubscribe the members of
/// one list. Same `snapshot`/`hydrate`/`dispatch` surface as the macro wrappers,
/// but a bespoke (non-macro) wrapper because the builder is scoped to one list:
/// it takes `list_id_hex` + `list_name` and returns `Result` (a malformed hex id
/// is an error), which the one-arg `wasm_admin_machine!` macro can't express —
/// exactly like `WasmMailSettingsMachine`'s extra-arg shape. Owner-scoped (the
/// nest derives the actor from the authenticated caller). The list backend is
/// unbuilt (`mail-mass-mailing.md` § Implementation status today), so the page
/// surfaces the honest rejection on hydrate until it lands — never faked.
#[wasm_bindgen]
pub struct WasmMailListMembersMachine {
    inner: Rc<MailListMembersMachine>,
}

impl WasmMailListMembersMachine {
    /// Build over the SPA's browser WS-RPC client, scoped to one list. Called by
    /// the `WsRpcClient::mailListMembersMachine` factory in `src/rpc.rs`. Errors
    /// only on a malformed `list_id_hex`.
    pub(crate) fn build(
        client: InnerClient,
        list_id_hex: String,
        list_name: String,
    ) -> Result<Self, JsValue> {
        let machine =
            build_mail_list_members_machine(client, list_id_hex, list_name).map_err(err_to_js)?;
        Ok(Self {
            inner: Rc::new(machine),
        })
    }
}

#[wasm_bindgen]
impl WasmMailListMembersMachine {
    /// The rendered snapshot as a plain JS object (sync).
    #[wasm_bindgen(js_name = snapshot)]
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot())
    }

    /// Initial page load. Resolves `undefined`; read state via `snapshot()`.
    #[wasm_bindgen(js_name = hydrate)]
    pub fn hydrate(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.hydrate().await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Dispatch an action (a JS object decoded into `MailListMembersAction`).
    /// Resolves `undefined` on success; read state via `snapshot()`.
    #[wasm_bindgen(js_name = dispatch)]
    pub fn dispatch(&self, action: JsValue) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let action: MailListMembersAction = from_js(action)?;
            m.dispatch(action).await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }
}

/// Web `mail-settings` page — the user-facing mail-credential lifecycle (enable
/// mail, add/revoke credentials, rotate keys). Same `snapshot`/`hydrate`/`dispatch`
/// surface as the four admin wrappers, but a bespoke (non-macro) wrapper because
/// the builder also takes the actor `secret` (it signs submission tokens + derives
/// the account's mail custody) and the deployment `node_url` (MUA connection details) — the
/// `wasm_admin_machine!` macro only fits the one-arg `build(client)` shape.
#[wasm_bindgen]
pub struct WasmMailSettingsMachine {
    inner: Rc<MailSettingsMachine>,
}

impl WasmMailSettingsMachine {
    /// Build over the SPA's browser WS-RPC client. Called by the
    /// `WsRpcClient::mailSettingsMachine` factory in `src/rpc.rs`.
    pub(crate) fn build(
        client: InnerClient,
        secret: Vec<u8>,
        node_url: String,
    ) -> Result<Self, JsValue> {
        let arr: [u8; 32] = secret
            .try_into()
            .map_err(|_| JsValue::from_str("secret must be 32 bytes"))?;
        let keypair = ActorKeypair::from_secret(arr);
        let folder_keys = crate::account_runtime::folder_key_store(keypair.actor_id_hex());
        Ok(Self {
            inner: Rc::new(build_mail_settings_machine(
                client,
                keypair,
                crate::account_runtime::mail_store(),
                &node_url,
                crate::account_runtime::ledger_seam(),
                Some(std::sync::Arc::new(
                    fauna_client_folders::CustodyServedSets(folder_keys),
                )),
            )),
        })
    }
}

/// Run the shared post-claim serving enablement over the SPA's browser client —
/// the body behind `WsRpcClient::applyPostClaimServingEnablement`.
pub(crate) fn apply_post_claim_serving_enablement(
    client: InnerClient,
    secret: Vec<u8>,
    node_url: String,
    intents: fauna_client_mail_settings::serving_enablement::ServingEnablementIntents,
) -> Result<js_sys::Promise, JsValue> {
    let arr: [u8; 32] = secret
        .try_into()
        .map_err(|_| JsValue::from_str("secret must be 32 bytes"))?;
    let keypair = ActorKeypair::from_secret(arr);
    Ok(future_to_promise(async move {
        let report = fauna_client_mail_settings::rpc_glue::dispatch_post_claim_serving_enablement(
            client,
            keypair,
            crate::account_runtime::mail_store(),
            node_url,
            crate::account_runtime::ledger_seam(),
            intents,
        )
        .await;
        // The page's `error-message` text for a step refused for good, else
        // `undefined` — painted at web's trickle-down (`onboarding.md` § 3b
        // *The step completes; it is not fired once*).
        Ok(report
            .error_message()
            .map_or(JsValue::UNDEFINED, |m| JsValue::from_str(&m)))
    }))
}

/// `fauna_e2e_agent::SERVING_ENABLEMENT_KEY`'s value as JSON text — the web
/// automation bridge re-parses it, so the shape is the shared derivation's
/// (`serving_enablement::serving_enablement_json`), never re-built in TS.
#[wasm_bindgen(js_name = servingEnablementJson)]
pub fn serving_enablement_json() -> String {
    fauna_client_mail_settings::serving_enablement::serving_enablement_json_text()
}

/// How often a long-lived connected SPA re-runs the submission-token refresh
/// between connects (`token_refresh::TOKEN_REFRESH_TICK_SECS`) — read from the
/// shared constant, never re-spelled in TypeScript.
#[wasm_bindgen(js_name = tokenRefreshTickSecs)]
pub fn token_refresh_tick_secs() -> f64 {
    fauna_client_mail_settings::token_refresh::TOKEN_REFRESH_TICK_SECS as f64
}

/// Move the submission-token refresh's clock
/// (`fauna_client_mail_settings::token_refresh`) — the `now` the 7-day re-mint
/// cadence is measured against and each re-minted token's `issued_at`, never
/// the bearer clock (testing.md convention 14). The wasm twin of the UniFFI
/// `set_mail_token_refresh_clock_offset_secs`, driven by the SPA's
/// `mail_token_refresh_advance_clock` command. Gated on `test-helpers`
/// (convention 15); the `ForTest` suffix is what
/// `scripts/check-wasm-seam-exclusion.py` keys on.
///
/// ⚠ Module-wide, and nothing auto-resets it — zero it once the assertions
/// are done.
#[cfg(feature = "test-helpers")]
#[wasm_bindgen(js_name = mailTokenRefreshSetClockOffsetForTest)]
pub fn mail_token_refresh_set_clock_offset_for_test(offset_secs: f64) {
    fauna_client_mail_settings::token_refresh::set_clock_offset_secs(offset_secs as i64);
}

#[wasm_bindgen]
impl WasmMailSettingsMachine {
    /// The rendered snapshot as a plain JS object (sync).
    #[wasm_bindgen(js_name = snapshot)]
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot())
    }

    /// `MailSettingsSnapshot::mail_usable` over the machine's LIVE snapshot —
    /// the one answer every mail sub-page and its settings rail row is gated
    /// on (`docs/goal/ui/mail-settings.md` § Errors & edge cases, the
    /// mail-usable gate), in `Possibility`'s serde form (`{state: "possible"}`,
    /// `{state: "blocked", reason}`, `{state: "absent"}`). Sync.
    #[wasm_bindgen(js_name = mailUsable)]
    pub fn mail_usable(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().mail_usable())
    }

    /// `MailSettingsSnapshot::credential_management_possibility` over the
    /// machine's LIVE snapshot — the one answer the credential section (Add
    /// password and the list beneath it) paints from
    /// (`docs/goal/ui/mail-settings.md` § Errors & edge cases, *The in-page
    /// predicates*), in `Possibility`'s serde form. Sync.
    #[wasm_bindgen(js_name = credentialManagementPossibility)]
    pub fn credential_management_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().credential_management_possibility())
    }

    /// `MailSettingsSnapshot::enable_toggle_possibility` over the machine's
    /// LIVE snapshot — `mail-settings-enabled-toggle`'s answer: still loading
    /// before the first hydrate, then blocked by the unavailable notice for a
    /// turn-on on a box that cannot serve mail (`docs/goal/ui/mail-settings.md`
    /// § Errors & edge cases, *Controls wait for their reads*). Sync.
    #[wasm_bindgen(js_name = enableTogglePossibility)]
    pub fn enable_toggle_possibility(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().enable_toggle_possibility())
    }

    /// `MailSettingsSnapshot::rotate_keys_possibility` over the machine's
    /// LIVE snapshot — `mail-settings-rotate-keys-button`'s and the rotate
    /// confirm's answer: blocked with `mail_settings.rotate_pending` while a
    /// rotation waits for the banner's Resume, *still saving* while this
    /// app's own rotation runs (`in_flight`) (`docs/goal/ui/mail-settings.md`
    /// § Errors & edge cases, *The in-page predicates*). Sync.
    #[wasm_bindgen(js_name = rotateKeysPossibility)]
    pub fn rotate_keys_possibility(&self, in_flight: bool) -> Result<JsValue, JsValue> {
        to_js(&self.inner.snapshot().rotate_keys_possibility(in_flight))
    }

    /// Initial page load. Resolves `undefined`; read state via `snapshot()`.
    #[wasm_bindgen(js_name = hydrate)]
    pub fn hydrate(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.hydrate().await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Opportunistically refresh the published mail content-sealing epoch
    /// schedule on every successful (re)connect
    /// (`docs/goal/architecture/encryption-at-rest.md` § Capability tiering →
    /// *Content-sealing epochs*), mirroring the native apps' posture
    /// (linux `FaunaClient::refresh_mail_epoch_schedule`, fired at the same
    /// universal post-auth hook as the deployment-seed custody leg,
    /// best-effort/log-only).
    /// Delegates to the shared, idempotent
    /// `MailSettingsMachine::refresh_epoch_schedule`, which no-ops when mail
    /// isn't enabled (no MSEK) — always safe to call unconditionally. Resolves
    /// `undefined`; the caller should treat a rejection as best-effort
    /// (re-converges next connect) and never surface it to the user.
    #[wasm_bindgen(js_name = refreshEpochSchedule)]
    pub fn refresh_epoch_schedule(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.refresh_epoch_schedule().await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// The background **submission-token refresh**
    /// (`docs/goal/behavior/mail-credentials.md` § Architectural rules, rule
    /// 10): re-mint every live credential's token that is a cadence old, on the
    /// shared token clock (`token_refresh::now_secs`, which the
    /// `mail_token_refresh_advance_clock` command moves). The web twin of the
    /// native connect-time trigger's token pass
    /// (`rpc_glue::refresh_epoch_schedule_on_every_connect`); the SPA calls it
    /// at every post-auth edge and on the [`token_refresh_tick_secs`] tick.
    /// Resolves the number of tokens re-minted; best-effort, never surfaced.
    #[wasm_bindgen(js_name = refreshSubmissionTokens)]
    pub fn refresh_submission_tokens(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let n = m
                .refresh_submission_tokens(fauna_client_mail_settings::token_refresh::now_secs())
                .await
                .map_err(err_to_js)?;
            Ok(JsValue::from(n))
        })
    }

    /// Dispatch an action (a JS object decoded into `MailSettingsAction`).
    /// Resolves `undefined` on success; read state via `snapshot()`.
    #[wasm_bindgen(js_name = dispatch)]
    pub fn dispatch(&self, action: JsValue) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let action: MailSettingsAction = from_js(action)?;
            m.dispatch(action).await.map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// The account's complete **standing** recipient-mail key set for the
    /// conversations SMTP receive rail, as a flat `Uint8Array` of
    /// `k × (32 + 2400)` bytes — `x25519_secret ∥ mlkem_dk` per generation, the
    /// current MSEK's first, then one per prior grace generation. Empty when
    /// mail isn't enabled. The web inbound-mail poll feeds it to
    /// `WasmConversationsManager.setRecipientKeypairs` so sealed inbound records
    /// open client-side under the same key set the MDA holds (the MSEK itself
    /// never crosses into JS — only the derived, generation-scoped secrets). See
    /// `MailSettingsMachine::standing_mail_keypairs`.
    #[wasm_bindgen(js_name = recipientStandingKeypairs)]
    pub fn recipient_standing_keypairs(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let keypairs = m.standing_mail_keypairs().await.map_err(err_to_js)?;
            const LEN: usize = 32 + fauna_mls::wrapped_blob::MLKEM768_DECAPS_KEY_LEN;
            let mut flat = Vec::with_capacity(keypairs.len() * LEN);
            for kp in &keypairs {
                flat.extend_from_slice(&kp.x25519_secret[..]);
                match kp.mlkem_dk.as_deref() {
                    Some(dk) => flat.extend_from_slice(dk),
                    // A derived keypair always carries the ML-KEM half; the
                    // boundary shape is fixed-width, so refuse rather than
                    // misalign the reader.
                    None => return Err(JsValue::from_str("standing keypair without ML-KEM half")),
                }
            }
            Ok(js_sys::Uint8Array::from(&flat[..]).into())
        })
    }

    /// The prior key generations' retirement instants (unix seconds) as a
    /// `Float64Array`, aligned with `recipientStandingKeypairs`' second generation
    /// onward — the web receive rail sets it on `WasmConversationsManager`
    /// (`setRecipientRetirements`) so the openers select a generation by seal
    /// time. `f64`, not `u64`, so the JS side stays `number` rather than
    /// `BigInt`. See `MailSettingsMachine::recipient_generation_retirements`.
    #[wasm_bindgen(js_name = recipientGenerationRetirements)]
    pub fn recipient_generation_retirements(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let instants = m
                .recipient_generation_retirements()
                .await
                .map_err(err_to_js)?;
            let as_f64: Vec<f64> = instants.into_iter().map(|t| t as f64).collect();
            Ok(js_sys::Float64Array::from(&as_f64[..]).into())
        })
    }

    /// The account's own X-Wing recipient **public** key as a `Uint8Array`
    /// (1216 B), empty when mail isn't enabled. The web receive rail sets it on
    /// `WasmConversationsManager` (`setRecipientPublicKey`) beside the standing
    /// key set, so the bridged rail can seal the user's own copy of a message
    /// it sends. See `MailSettingsMachine::recipient_public_key`.
    #[wasm_bindgen(js_name = recipientPublicKey)]
    pub fn recipient_public_key(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let public = m.recipient_public_key().await.map_err(err_to_js)?;
            let bytes = public.map(|p| p.to_bytes().to_vec()).unwrap_or_default();
            Ok(js_sys::Uint8Array::from(&bytes[..]).into())
        })
    }

    /// The client's **mail-epoch roots** (content-sealing-epochs opener chain,
    /// design § 4/§ 5) as a flat `Uint8Array` of `N × 32` bytes — the current
    /// MSEK's root then one per prior grace generation. The web receive rail
    /// sets these on `WasmConversationsManager` (`setMailEpochRoots`) alongside
    /// the recipient secret so it opens mail sealed under a mail epoch key once
    /// the write flip is thrown. Empty array when mail isn't enabled. The MSEK
    /// never crosses into JS — only the derived roots. See
    /// `MailSettingsMachine::mail_epoch_roots`.
    #[wasm_bindgen(js_name = mailEpochRoots)]
    pub fn mail_epoch_roots(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let roots = m.mail_epoch_roots().await.map_err(err_to_js)?;
            Ok(js_sys::Uint8Array::from(&roots[..]).into())
        })
    }

    /// Whether a spam-model write would take the **sealed client-side** path —
    /// the fetch-avoidance pre-check before paying for a train-text fetch
    /// (`fauna.posts.get`). Resolves a `boolean`. The WASM twin of
    /// `MailSettingsMachine::sealed_spam_write_available` (reads the
    /// `spam-model-sealed-at-rest` feature-presence token + MSEK presence).
    #[wasm_bindgen(js_name = sealedSpamWriteAvailable)]
    pub fn sealed_spam_write_available(&self) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let available = m.sealed_spam_write_available().await.map_err(err_to_js)?;
            Ok(JsValue::from_bool(available))
        })
    }

    /// Apply one **train** event to the caller's per-user spam model on the
    /// client — fetch sealed → unwrap → train on `text` → re-seal
    /// (hybrid-aware) → write back opaque via `fauna.bridges.put_spam_model`.
    /// The WASM twin of `MailSettingsMachine::train_spam_model_client` (the
    /// tier-1 model-write leg, `mail-spam.md` § Encrypted-mode interaction).
    /// Resolves `{ sealed: boolean, sample_count: number }`; `sealed == false`
    /// ⇒ no sealed write was possible (mail not enabled) and nothing was
    /// written. A moderation-queue *server* row's correction uses
    /// `trainModerationCorrection` instead (it also runs the nest half).
    #[wasm_bindgen(js_name = trainSpamModelClient)]
    pub fn train_spam_model_client(&self, text: String, is_spam: bool) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let outcome = m
                .train_spam_model_client(text, is_spam)
                .await
                .map_err(err_to_js)?;
            to_js(&outcome)
        })
    }

    /// Apply one **mail-surface train** event — the live `Insert` consumer, the
    /// WASM twin of `MailSettingsMachine::train_spam_model_client_mail`. A
    /// "mark as spam" / "mark as not spam" gesture on a conversation/mail message
    /// carries the message's `message_id` (opaque bytes) + `mailbox` + `subject`
    /// so the client-side train **also seals an audit row** (`SpamHistoryOp::Insert`)
    /// atomically with the model re-seal — unlike `trainSpamModelClient` (the
    /// model-only social train). Resolves `{ sealed: boolean, sample_count: number }`;
    /// `sealed == false` ⇒ no sealed write was possible (mail not enabled) and
    /// nothing was written — there is no server-side train to fall back to.
    #[wasm_bindgen(js_name = trainSpamModelClientMail)]
    pub fn train_spam_model_client_mail(
        &self,
        text: String,
        is_spam: bool,
        message_id: Vec<u8>,
        mailbox: String,
        subject: String,
    ) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let outcome = m
                .train_spam_model_client_mail(text, is_spam, message_id, mailbox, subject)
                .await
                .map_err(err_to_js)?;
            to_js(&outcome)
        })
    }

    /// The moderation-queue **training correction** for a server row — the WASM
    /// twin of `MailSettingsMachine::train_moderation_correction`, the one shared
    /// flow: when a sealed write is possible, `fauna.posts.get` → train the sealed
    /// model client-side; then ALWAYS `fauna.moderation.train` (the read gate +
    /// report capture), whose error is the flow's error. Resolves
    /// `{ sealed: boolean, sample_count: number }` (`sealed == false` ⇒ the model
    /// half was skipped).
    #[wasm_bindgen(js_name = trainModerationCorrection)]
    pub fn train_moderation_correction(
        &self,
        content_id: String,
        is_spam: bool,
    ) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let outcome = m
                .train_moderation_correction(content_id, is_spam)
                .await
                .map_err(err_to_js)?;
            to_js(&outcome)
        })
    }

    /// Reveal a single credential's secret (password / OAUTHBEARER token) on
    /// demand, for the `connected-apps-item-reveal-secret` toggle. A
    /// pure read from the client's own `fauna.state.mail` custody (sealed under `BackupKey`),
    /// so the secret is recoverable without a revoke + re-add. Resolves the plain
    /// secret `string` (shown for the user to copy into their MUA) — the WASM twin
    /// of the `MailSettingsMachine::reveal_credential_secret` UniFFI export,
    /// converting `SecretString` → plain `String` exactly as the native FFI
    /// custom-type marshalling does. Rejects `UnknownCredential` if no row matches.
    /// See `docs/goal/behavior/mail-credentials.md` § Re-reveal a credential secret.
    #[wasm_bindgen(js_name = revealCredentialSecret)]
    pub fn reveal_credential_secret(&self, credential_id: String) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let secret = m
                .reveal_credential_secret(credential_id)
                .await
                .map_err(err_to_js)?;
            Ok(JsValue::from_str(secret.as_str()))
        })
    }

    /// Enable mail for this actor with a **freshly generated** strong password,
    /// resolving that password `string` **once** (one-time reveal). The WASM twin
    /// of the `MailSettingsMachine::enable_mail_with_generated_password` UniFFI
    /// export — the shared "auto-mint mailbox with a generated password" path the
    /// onboarding auto-complete launch glue (`onboarding.md` § Enable-email at
    /// claim) calls instead of a bare `set_mail_enabled`, so the box gets a working
    /// mailbox with no hand-entered password. It runs the same `enable_mail` mint
    /// (MSEK + recipient pubkey + wrapped-MSEK + submission token + credential) and
    /// fires the deployment-wide Admin-class `set_mail_enabled(true)` as its final
    /// step (booting the co-located bridge, auto-approved nest-side). The web glue
    /// drops the returned password — it is sealed into the credential and
    /// re-revealable via `revealCredentialSecret` on the mail-settings page. Rejects
    /// `InvalidState` if mail is already enabled (the idempotency guard).
    #[wasm_bindgen(js_name = enableMailWithGeneratedPassword)]
    pub fn enable_mail_with_generated_password(&self, display_name: String) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let password = m
                .enable_mail_with_generated_password(display_name)
                .await
                .map_err(err_to_js)?;
            Ok(JsValue::from_str(password.as_str()))
        })
    }

    /// Auto-provision a freshly-registered **non-admin** user's bridge credential
    /// at their first authenticated client setup. The WASM twin of
    /// `MailSettingsMachine::auto_enable_mail_for_new_user` — with the policy on
    /// (`auto_enable_policy`) and no MSEK yet, mints the full mailbox when the
    /// deployment has mail on (`deployment_mail_enabled`) or the read recipe when
    /// it serves only CalDAV or CardDAV (`deployment_dav_enabled`) — all three read
    /// from `fauna.setup.status`. Resolves to the generated password `string` (the
    /// one-time reveal) on a mint, or `null` — **not** a reject — when a gate
    /// fails, so the web first-setup glue can call it unconditionally on the
    /// non-admin path. `mail-credentials.md` § Auto-enable for new users.
    #[wasm_bindgen(js_name = autoEnableMailForNewUser)]
    pub fn auto_enable_mail_for_new_user(
        &self,
        deployment_mail_enabled: bool,
        deployment_dav_enabled: bool,
        auto_enable_policy: bool,
        display_name: String,
    ) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let password = m
                .auto_enable_mail_for_new_user(
                    deployment_mail_enabled,
                    deployment_dav_enabled,
                    auto_enable_policy,
                    display_name,
                )
                .await
                .map_err(err_to_js)?;
            Ok(match password {
                Some(p) => JsValue::from_str(p.as_str()),
                None => JsValue::NULL,
            })
        })
    }

    /// Mint the **calendar-only credential** — the shared MSEK + one read
    /// credential, no submission token, no deployment flip — under a **freshly
    /// generated** strong password, resolving that password `string` **once**
    /// (one-time reveal). The WASM twin of
    /// `MailSettingsMachine::enable_dav_mailbox_with_generated_password`.
    /// Idempotent: a no-op once the account holds the MSEK and a live
    /// credential.
    #[wasm_bindgen(js_name = enableDavMailboxWithGeneratedPassword)]
    pub fn enable_dav_mailbox_with_generated_password(
        &self,
        display_name: String,
    ) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            let password = m
                .enable_dav_mailbox_with_generated_password(display_name)
                .await
                .map_err(err_to_js)?;
            Ok(JsValue::from_str(password.as_str()))
        })
    }

    /// The calendar-only credential under a **caller-provided** PLAIN bridge
    /// password — the WASM twin of
    /// `MailSettingsMachine::enable_dav_mailbox_with_password` (the e2e's
    /// known-password mint). Resolves `undefined` on success. Idempotent.
    #[wasm_bindgen(js_name = enableDavMailboxWithPassword)]
    pub fn enable_dav_mailbox_with_password(
        &self,
        display_name: String,
        password: String,
    ) -> js_sys::Promise {
        let m = self.inner.clone();
        future_to_promise(async move {
            m.enable_dav_mailbox_with_password(display_name, password)
                .await
                .map_err(err_to_js)?;
            Ok(JsValue::UNDEFINED)
        })
    }
}

// ── mail-add-credential password/token helpers ──────────────────────────────
//
// The WASM twin of the UniFFI exports in `fauna-ffi/src/mail_admin.rs`
// (`generate_bridge_password` / `generate_bridge_token` /
// `warn_manual_bridge_password`). Pure functions over
// `fauna_client_mail_settings::password_gen`, not machine methods — the
// `mail-add-credential` dialog mints a credential secret + decides the
// manual-password warning entirely from shared Rust (priority #2), so the web
// `MailSettingsSection` calls these instead of re-deriving the charset / token
// size / warning rule in TypeScript. The `SecretString` is converted to a plain
// `String` (shown-once for the user to copy into their MUA), exactly as the
// native FFI does. See `docs/goal/behavior/mail-credentials.md`
// § Auto-generated bridge password (PLAIN) + § OAUTHBEARER token issuer.

/// Generate a random `a-zA-Z0-9` bridge password (the "Auto-generate" default on
/// the `mail-add-credential` dialog, `mail-add-credential-autogenerate-toggle`).
#[wasm_bindgen(js_name = generateBridgePassword)]
pub fn generate_bridge_password() -> String {
    fauna_client_mail_settings::password_gen::generate_bridge_password().into()
}

/// Mint a fresh OAUTHBEARER credential token (32 random bytes → 64 lowercase hex
/// chars) for the `mail-add-credential` dialog's bearer-token kind. Replaces the
/// web's prior local 24-byte mint (a real under-spec divergence — the spec is 32
/// bytes / ≥128 bits).
#[wasm_bindgen(js_name = generateBridgeToken)]
pub fn generate_bridge_token() -> String {
    fauna_client_mail_settings::password_gen::generate_bridge_token().into()
}

/// Whether to show `mail-add-credential-weak-password-warning`: true only when
/// auto-generate is OFF on an encrypted nest (a plaintext nest's data already
/// rests unencrypted, so a weak password adds no incremental at-rest exposure).
#[wasm_bindgen(js_name = warnManualBridgePassword)]
pub fn warn_manual_bridge_password(auto_generate: bool, nest_encrypted: bool) -> bool {
    fauna_client_mail_settings::password_gen::warn_manual_password(auto_generate, nest_encrypted)
}

/// Resolve the PLAIN-form password field at a settled toggle edge (kind-select
/// → PLAIN, or the auto-generate toggle) — a freshly-minted secret when `kind`
/// is `"Plain"` and `autoGenerate` is on, `null` (clear the field for manual
/// entry) otherwise. `kind` is the serde variant-name string (`"Plain"` /
/// `"OAuthBearer"`), the same shape `credentialKindBadge` takes. **Call ONLY at
/// that settled edge, never again at submit** — store the returned value and
/// submit it verbatim, so the credential persisted is byte-identical to what
/// the user copied. See
/// `fauna_client_mail_settings::password_gen::resolve_autogenerated_password`.
#[wasm_bindgen(js_name = resolveAutogeneratedBridgePassword)]
pub fn resolve_autogenerated_bridge_password(
    kind: JsValue,
    auto_generate: bool,
) -> Result<JsValue, JsValue> {
    let kind: CredentialKind = from_js(kind)?;
    to_js(
        &fauna_client_mail_settings::password_gen::resolve_autogenerated_password(
            kind,
            auto_generate,
        )
        .map(String::from),
    )
}

/// `fauna_client_mail_settings::forward_all_to_draft_outcome` → `{ kind:
/// "clear" | "set" | "refused", address?, message? }` (`message` a
/// `LocalizedText`) — the `mail-settings-forward-all-to-input` draft check
/// before the round trip (`mail-forwarding.md` § Per-account "forward all").
#[wasm_bindgen(js_name = forwardAllToDraftOutcome)]
pub fn forward_all_to_draft_outcome(draft: &str) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_mail_settings::forward_all_to_draft_outcome(
        draft,
    ))
}

/// `fauna_client_mail_settings::forward_per_hour_draft_outcome` → `{ kind:
/// "value" | "refused", value?, message? }` — the
/// `mail-settings-forward-per-hour-input` draft check against the nest's ceiling.
#[wasm_bindgen(js_name = forwardPerHourDraftOutcome)]
pub fn forward_per_hour_draft_outcome(draft: &str, ceiling: u32) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_mail_settings::forward_per_hour_draft_outcome(
        draft, ceiling,
    ))
}

/// `fauna_client_mail_settings::autorespond_message_draft_outcome` → `{ kind:
/// "set" | "refused", text?, message? }` (`message` a `LocalizedText`) — the
/// automatic-reply message check before `emailAutorespondSet`
/// (`email-filters.md` § The auto-respond setting).
#[wasm_bindgen(js_name = autorespondMessageDraftOutcome)]
pub fn autorespond_message_draft_outcome(draft: &str) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_mail_settings::autorespond_message_draft_outcome(draft))
}

/// `fauna_client_mail_settings::mail_quota_display_of` → `{ label, used, limit }`
/// (three `LocalizedText`s; the label's `{used}`/`{limit}` are filled from the
/// other two once resolved) for a `MailQuotas` from `mailQuotasGet`.
#[wasm_bindgen(js_name = mailQuotaDisplay)]
pub fn mail_quota_display(quotas: JsValue) -> Result<JsValue, JsValue> {
    let quotas: fauna_client_mail_settings::MailQuotas = from_js(quotas)?;
    to_js(&fauna_client_mail_settings::mail_quota_display_of(quotas))
}

/// `fauna_client_mail_settings::mail_submission_quota_display_of` → a
/// `LocalizedText` (`{used}`/`{limit}` as plain args) for a `MailQuotas` from
/// `mailQuotasGet`.
#[wasm_bindgen(js_name = mailSubmissionQuotaDisplay)]
pub fn mail_submission_quota_display(quotas: JsValue) -> Result<JsValue, JsValue> {
    let quotas: fauna_client_mail_settings::MailQuotas = from_js(quotas)?;
    to_js(&fauna_client_mail_settings::mail_submission_quota_display_of(quotas))
}

/// `fauna_client_mail_settings::mail_over_quota_notice_of` → a `LocalizedText`
/// naming the limit that ran out, or `null` while none has.
#[wasm_bindgen(js_name = mailOverQuotaNotice)]
pub fn mail_over_quota_notice(quotas: JsValue) -> Result<JsValue, JsValue> {
    let quotas: fauna_client_mail_settings::MailQuotas = from_js(quotas)?;
    to_js(&fauna_client_mail_settings::mail_over_quota_notice_of(
        quotas,
    ))
}

/// `fauna_mail::aliases::delivered::delivered_alias` → the "Delivered to" tag
/// `{ address, kind: { kind, domain? }, pattern, label }`, or `null`, for an
/// opened message's raw bytes against the user's alias rows (`AliasLabelRow[]`,
/// `{ kind, local_domain, pattern, label }` — `mail-aliases.md` § Label).
#[wasm_bindgen(js_name = deliveredAlias)]
pub fn delivered_alias(raw_message: &[u8], rows: JsValue) -> Result<JsValue, JsValue> {
    let rows: Vec<fauna_mail::aliases::delivered::AliasLabelRow> = from_js(rows)?;
    to_js(&fauna_mail::aliases::delivered::delivered_alias(
        raw_message,
        &rows,
    ))
}

/// `fauna_client_mail_settings::admin_policy::secret_rotation_text` → the
/// `admin-mail` line for the last secret rotation (`MailPolicySnapshot
/// .secret_rotation`), a `LocalizedText` `{ key, args }` the SPA resolves
/// through `resolveLocalized`. Throws when `view` is not a `SecretRotationView`.
#[wasm_bindgen(js_name = secretRotationText)]
pub fn secret_rotation_text(view: JsValue) -> Result<JsValue, JsValue> {
    let view: fauna_client_mail_settings::admin_policy::SecretRotationView = from_js(view)?;
    to_js(&fauna_client_mail_settings::admin_policy::secret_rotation_text(&view))
}

/// `fauna_client_mail_settings::forward_per_hour_hint` → a `LocalizedText`
/// naming the ceiling, the limit field's subtitle.
#[wasm_bindgen(js_name = forwardPerHourHint)]
pub fn forward_per_hour_hint(ceiling: u32) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_mail_settings::forward_per_hour_hint(ceiling))
}

/// `fauna_client_mail_settings::password_gen::password_strength_label` → a
/// `LocalizedText` `{ key, args }` (`settings.mail.strength_{weak,fair,strong}`)
/// the SPA resolves through `resolveLocalized`, or `null` for an empty password.
/// The advisory `mail-add-credential-password-strength-meter` readout: length-only
/// (charset is fixed), canonical `<8` Weak / `<16` Fair / `≥16` Strong — so web
/// stops hand-rolling the raw-English `>= 12 Strong / >= 8 Fair / Weak` meter and
/// gains i18n + the reference threshold. See mail-settings.md.
#[wasm_bindgen(js_name = passwordStrengthLabel)]
pub fn password_strength_label(password: &str) -> Result<JsValue, JsValue> {
    to_js(&fauna_client_mail_settings::password_gen::password_strength_label(password))
}

/// Substitute the logged-in `handle` into a `MailCredentialSummary.mua_username`
/// template (which carries `{handle}` as its only remaining placeholder), yielding
/// the exact `local@domain` a third-party MUA configures. The WASM twin of the
/// `resolve_mua_username` UniFFI export in `fauna-ffi/src/mail_admin.rs` — web's
/// `mail-settings` credential rows call it instead of hand-rolling a `replace`
/// that could diverge (priority #2). The bug-prone parts (the `+<credential_id>`
/// suffix, the `default`→bare rule, the domain) are already baked into the shared
/// `mua_username` field.
#[wasm_bindgen(js_name = resolveMuaUsername)]
pub fn resolve_mua_username(mua_username: String, handle: String) -> String {
    fauna_client_mail_settings::resolve_mua_username(&mua_username, &handle)
}

/// What the `nest_retire` page passes its machine from the signed-in account
/// (`nest-retirement.md` § Credential stance (b) and § DNS cleanup — scope and
/// order, the remembered-slot arm): the account's DNS record
/// (`fauna.state.dns`), read through this tab's account runtime, projected into
/// the retire binding face's own input shapes — `providerIds[i]` pairs with
/// `credsJson[i]` (the `providers.yaml`-keyed bag `setHeldDnsJson` takes, one
/// per held credential, in the record's order, as
/// `HeldDnsCredential::all_from` projects it natively), and `dkim` / `atproto`
/// / `faunaSelf` are the record's remembered slot names as the
/// `{"<domain>": ["<fqdn>", …]}` JSON `setRememberedSlotsJson` takes.
///
/// The retire machine lives in the pre-auth onboarding chunk and this record
/// in the core chunk's runtime, so the two meet in JSON, not a shared Rust
/// object. Resolves `undefined` when no runtime runs in this tab (the launch
/// entry, before any session — the page then passes nothing), and
/// `{"error": …, "notReady": bool}` when the read failed — `notReady` set on
/// the first-listing gate's refusal, which the page surfaces through
/// `setInputError` rather than reading it as "the account holds none".
#[wasm_bindgen(js_name = retireHeldDnsJson)]
pub async fn retire_held_dns_json() -> Option<String> {
    let handle = crate::account_runtime::handle()?;
    let value = match handle.dns().await {
        Ok(dns) => {
            let (provider_ids, creds_json): (Vec<_>, Vec<_>) = dns
                .credentials
                .iter()
                .map(|c| {
                    let bag: std::collections::BTreeMap<&str, &str> = c
                        .fields
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_str()))
                        .collect();
                    (
                        c.provider_id.clone(),
                        serde_json::to_string(&bag).unwrap_or_default(),
                    )
                })
                .unzip();
            let names = |m| serde_json::to_string(m).unwrap_or_default();
            serde_json::json!({
                "providerIds": provider_ids,
                "credsJson": creds_json,
                "dkim": names(&dns.dkim_published_names),
                "atproto": names(&dns.atproto_published_names),
                "faunaSelf": names(&dns.fauna_self_published_names),
            })
        }
        Err(e) => {
            let reason = fauna_account_plane::preference_surfaces::plane_failure(e);
            let not_ready = fauna_account_plane::preference_surfaces::refused_as_not_ready(&reason);
            serde_json::json!({ "error": reason, "notReady": not_ready })
        }
    };
    Some(value.to_string())
}
