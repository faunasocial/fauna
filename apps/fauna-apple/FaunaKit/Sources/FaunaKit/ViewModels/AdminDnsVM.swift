// Excised from the Fauna Kids build — a whole plane the kids flavor compiles
// out (family-safety.md § The account age band, the kids-app bullet, item (4)).
#if !FAUNA_KIDS
import SwiftUI

/// Shared view-model for the admin **`admin-dns`** page (macOS + iOS, one FaunaKit
/// VM). The page is the deployment's single
/// DNS-management surface: the per-domain record matrix + live red/green
/// verification, domain add/remove/restore CRUD, the per-domain catch-all +
/// role-address designations, managed-mode DNS-provider credentials + publish,
/// and the full TLS-cert lifecycle (status badge, managed/manual issuance,
/// manual-paste, one-time CNAME renewal-delegation, default-on auto-renew).
///
/// Two shared-Rust machines drive it, merged by domain name (priority #2 — the
/// merge is the same per-app glue linux/web/windows do):
///   - `DnsManagementMachine` (`fauna-client-dns`) — record matrix, verify, cert,
///     managed-mode credentials/publish. Held **credentialed** (loads the
///     `fauna.state.dns` tip-sealed DNS-provider credential + ACME account
///     per-operation; the nest never sees the key — `dns-management.md` § Where
///     the credential lives).
///   - `LocalDomainMachine` (`fauna-client-mail-settings`) — domain CRUD +
///     catch-all + role-address designation.
///
/// Both are **pull-based** (no observer callback, like `ForwardersVM` /
/// `BridgeApprovalVM`): re-assigning a snapshot drives the SwiftUI re-render.
/// Both machines are held for the page lifetime so a suspended manual ACME order
/// survives `BeginManualIssueCert` → `CompleteManualIssueCert`
/// (`tls-certificates.md` § C; linux `client.rs::dns_machine`).
///
/// Target behavior: `docs/goal/behavior/dns-management.md` § App surface +
/// `docs/goal/architecture/nest/tls-certificates.md` § C. Reference renderer:
/// linux (`apps/fauna-linux/src/views/admin.rs::build_dns_page` /
/// `build_domain_section` / `build_cert_issuance` / `build_cert_delegation`).
@MainActor @Observable
public final class AdminDnsVM {
    // MARK: - Rendered state (re-read after each hydrate/dispatch)

    /// DNS record matrix + verify + cert + held credentials. `nil` until configure.
    public private(set) var dns: DnsSnapshot?
    /// Domain CRUD + catch-all + role-address. `nil` until configure.
    public private(set) var local: LocalDomainsSnapshot?
    /// Admin actors for the catch-all + role-address pickers (id → label).
    /// Plain `public var`, not `private(set)`, matching `AdminVM.users` —
    /// both back a pure display-option derivation a unit test seeds directly.
    public var actors: [FfiAdminUser] = []

    /// The single page error surface (`error-message`) — both connect/build
    /// failures and the machines' `snapshot.error` route here (admin-dns has no
    /// separate action-error element, unlike admin-aliases).
    public var errorMessage: String?
    public private(set) var isLoading = false

    /// Whether each machine's first read has answered — the `Possibility`
    /// answers below read a snapshot only once it has (`docs/goal/ui/README.md`
    /// § Offer only what is possible, rule 5: a read that has not resolved is
    /// never possible; `dns-management.md` § Errors & edge cases, *Loading is
    /// not empty*). A thrown first read leaves it unresolved.
    private var dnsRead = false
    private var localRead = false

    private var api: APIClient?
    private var dnsMachine: DnsManagementMachine?
    private var localMachine: LocalDomainMachine?
    private var admin: FfiAdminClient?
    /// Cached connection-bound nest id (`boundNestId()`) — the cert `target_nest_id`.
    private var targetNestId: Data?

    public init() {}

    // MARK: - Merge accessors (by domain name)

    /// Active-domain names — authoritative from the CRUD machine (is_primary /
    /// catch-all / role-address), falling back to the DNS record-matrix domain
    /// list when the CRUD snapshot hasn't loaded yet (read-only; linux does the
    /// same fall-back).
    public var activeDomainNames: [String] {
        if let active = local?.active, !active.isEmpty { return active.map(\.domain) }
        return dns?.domains.map(\.domain) ?? []
    }
    public var removedDomains: [LocalDomainView] { local?.softDeleted ?? [] }
    public func localDomain(_ name: String) -> LocalDomainView? {
        local?.active.first { $0.domain == name }
    }
    public func dnsDomain(_ name: String) -> DomainView? {
        dns?.domains.first { $0.domain == name }
    }
    public func certStatus(_ name: String) -> CertStatusRow? {
        dns?.certStatuses.first { $0.domain == name }
    }
    public func delegation(_ name: String) -> DelegationView? {
        dns?.delegations.first { $0.domain == name }
    }
    /// The single in-flight manual ACME order, if it targets `name`.
    public func pendingCert(_ name: String) -> PendingCertIssue? {
        guard let p = dns?.pendingCert, p.domain == name else { return nil }
        return p
    }
    public var credentials: [CredentialSummary] { dns?.credentials ?? [] }
    /// Sorted, de-duped zones across all held credentials — the delegate-zone
    /// picker; an empty result disables the delegate affordance.
    public var credZones: [String] {
        Array(Set((dns?.credentials ?? []).flatMap(\.zones))).sorted()
    }

    /// The single in-flight primary-domain rename, or `nil` — drives
    /// `admin-dns-rename-banner` + the per-row `admin-dns-domain-rename-state`
    /// (`mail-primary-domain-rename.md` § UX surface).
    public var activeRename: PrimaryDomainRenameView? { local?.activeRename }

    /// `admin-dns-cert-delegate-button`'s answer — the shared
    /// `delegate_possibility` over the held credentials' zones
    /// (`dns-management.md` § Errors & edge cases, *Renewal delegation and the
    /// rename banner answer too*): blocked until a credential covers a zone.
    public var delegatePossibility: Possibility {
        dnsDelegatePossibility(credentialZones: credZones)
    }

    /// `admin-dns-cert-delegate-submit-button`'s answer — the shared
    /// `delegate_submit_possibility`: blocked until the pick is a zone a held
    /// credential covers (`admin.dns.cert.delegate_pick_zone`).
    public func delegateSubmitPossibility(zone: String) -> Possibility {
        dnsDelegateSubmitPossibility(credentialZones: credZones, targetZone: zone)
    }

    /// The rename banner's `action` answer — the shared
    /// `PrimaryDomainRenameView::{complete,extend,abort}_possibility`: possible
    /// in the states that take it, absent outside them (and absent with no
    /// rename in flight).
    public func renamePossibility(_ action: FfiPrimaryDomainRenameAction) -> Possibility {
        guard let rename = activeRename else { return .absent }
        return primaryDomainRenameActionPossibility(view: rename, action: action)
    }
    /// Whether "Rename primary domain" is offerable — a primary plus at least
    /// one active non-primary domain to promote (the two-step rule). A UX hint
    /// only; the nest re-validates every dispatch.
    public var renameAvailable: Bool { local?.renameAvailable ?? false }

    /// Whether every active domain is managed — drives the `admin-dns-manage-all-toggle`
    /// reflected state (the shared `DnsSnapshot::all_domains_managed` projection;
    /// adopting clients call it, never re-fold `mode == "managed"`).
    public var allManaged: Bool {
        guard let dnsMachine, !activeDomainNames.isEmpty else { return false }
        return dnsMachine.allDomainsManaged(activeDomains: activeDomainNames)
    }
    /// Per-domain managed read — the shared `DomainView::is_managed()` projection.
    public func isManaged(_ name: String) -> Bool {
        guard let d = dnsDomain(name) else { return false }
        return domainIsManaged(view: d)
    }
    /// The auto-renew checkbox + cert issuance treat managed OR delegated domains
    /// alike (only those can auto-issue — `tls-certificates.md` § C.3).
    public func isManagedOrDelegated(_ name: String) -> Bool {
        isManaged(name) || delegation(name) != nil
    }
    public var isBusy: Bool {
        isLoading || dns?.status == .working || dns?.status == .loading
            || local?.status == .working || local?.status == .loading
    }

    /// Display label for an actor id (catch-all / role-address picker): the
    /// shared cross-app `adminPickerOption` (handle, else full actor hex —
    /// never the editable, non-unique `label`; `admin.md` § 2's two-halves
    /// rule), or the full hex directly when the actor isn't in the loaded
    /// list (mirrors linux's fallback).
    public func actorLabel(_ id: Data) -> String {
        if let a = actors.first(where: { $0.actorId == id }) {
            return adminPickerOption(user: a)
        }
        return L.admin.actorIdFallbackLabel(short: hexFull(bytes: id))
    }

    // MARK: - Possibility answers (`dns-management.md` § Errors & edge cases)
    //
    // Every gated control on the page is painted from one shared answer
    // (`fauna_client_dns::affordances`, `fauna_client_mail_settings::domain_forms`,
    // over their UniFFI faces in `fauna-ffi`'s `mail_admin`), and its action
    // asks the SAME answer first, refusing with its reason on `error-message`
    // (`refused(_:)`) — tui's `refuse_dns`. Nothing is re-derived here.

    /// The DNS snapshot once its first read answered; `nil` before (never possible).
    public var resolvedDns: DnsSnapshot? { dnsRead ? dns : nil }
    /// The domains snapshot once its first read answered; `nil` before (the page
    /// says it is loading, never "No domains yet").
    public var resolvedLocal: LocalDomainsSnapshot? { localRead ? local : nil }
    /// The active domain names the master switch's answer reads (`nil` until
    /// the domains read resolved).
    private var resolvedActiveNames: [String]? { resolvedLocal?.active.map(\.domain) }

    /// `admin-dns-domain-mode` on `domain`, for the flip to `managed`: opting
    /// in needs a held credential covering the domain; opting out always may.
    public func setModeAnswer(domain: String, managed: Bool) -> Possibility {
        dnsSetModePossibility(dns: resolvedDns, domain: domain, managed: managed)
    }
    /// `admin-dns-manage-all-toggle`, for the flip to `managed`: both reads
    /// resolved, a domain, and every domain covered for "on".
    public func manageAllAnswer(managed: Bool) -> Possibility {
        dnsManageAllPossibility(dns: resolvedDns, activeDomains: resolvedActiveNames, managed: managed)
    }
    /// `admin-dns-cert-issue-button` on `domain`: not while its manual order waits.
    public func certIssueAnswer(domain: String) -> Possibility {
        dnsCertIssuePossibility(pending: dns?.pendingCert, domain: domain)
    }
    /// `admin-dns-domain-remove-button` on `domain` (the primary is renamed
    /// away, never removed). A row the domains read does not hold yet is loading.
    public func removeAnswer(domain: String) -> Possibility {
        guard let row = localDomain(domain) else { return readPossibility(read: .pending) }
        return localDomainRemovePossibility(row: row)
    }
    /// `admin-dns-domain-rename-button` (the primary row).
    public var renameAnswer: Possibility {
        guard let ld = resolvedLocal else { return readPossibility(read: .pending) }
        return localDomainRenamePossibility(domains: ld)
    }
    /// `admin-dns-domain-promote-button` (a non-primary row).
    public var promoteAnswer: Possibility {
        guard let ld = resolvedLocal else { return readPossibility(read: .pending) }
        return localDomainPromotePossibility(domains: ld)
    }
    /// `admin-dns-add-domain-submit-button` over the typed draft.
    public func addDomainAnswer(draft: String) -> Possibility {
        localDomainAddPossibility(domains: resolvedLocal, draft: draft)
    }
    /// `admin-dns-rename-submit-button` over the picked target and grace draft.
    public func renameDraftAnswer(target: String, graceDays: String) -> Possibility {
        localDomainRenameDraftPossibility(domains: resolvedLocal, target: target, graceDays: graceDays)
    }

    /// Refuse a page action with the reason of the answer its control was
    /// painted from, on `error-message`; nothing is dispatched. Returns whether
    /// it refused, so a caller reads `guard !vm.refused(answer) else { return }`.
    @discardableResult
    public func refused(_ answer: Possibility) -> Bool {
        guard let refusal = answer.refusal else { return false }
        if !refusal.isEmpty { errorMessage = refusal }
        return true
    }

    // MARK: - Lifecycle (pull-based; machines built once, hydrate on every appear)

    public func configure(api: APIClient) async {
        self.api = api
        if dnsMachine == nil {
            do {
                dnsMachine = try await api.dnsManagementMachine()
                localMachine = try await api.localDomainsMachine()
                admin = try await api.adminClient()
            } catch {
                errorMessage = DisplayError.message(error)
                return
            }
        }
        await hydrate()
    }

    /// Full page load: matrix → live verify → cert-status → domain list → actors.
    /// Mirrors linux `fetch_dns_records` + the cert-status refresh.
    public func hydrate() async {
        isLoading = true
        defer { isLoading = false }
        await refreshDnsMatrix()
        await localRefresh()
        await loadActors()
    }
    public func refresh() async { await hydrate() }

    /// One tick of the open page's background re-check (the view's timer —
    /// `dns-management.md` § Manual + live verification, the slow cadence): the
    /// shared `background_recheck` re-reads the matrix and verifies it,
    /// re-publishing a managed record public DNS no longer serves. No
    /// `isLoading` — a tick the admin did not ask for never disables the page
    /// (android `AdminDnsVM.backgroundRecheck`).
    public func backgroundRecheck() async {
        guard let dnsMachine else { return }
        await dnsMachine.backgroundRecheck()
        let snap = dnsMachine.snapshot()
        dns = snap
        if let e = snap.error { errorMessage = e }
    }

    /// Re-fetch the DNS record matrix → live verify → served-cert status, for
    /// `hydrate()`. A local-domain action re-checks through the shared
    /// `recheck_matrix` instead (`localDispatch`).
    private func refreshDnsMatrix() async {
        await dnsDispatch(.refresh)
        await dnsDispatch(.verifyRecords(domain: nil))
        await dnsDispatch(.refreshCertStatus)
    }

    // MARK: - DNS-management actions

    /// `admin-dns-domain-mode` toggle — mirror linux `dns_set_mode`: Refresh,
    /// SetMode (the shared machine publishes the records itself on opt-in), then
    /// — ONLY when SetMode succeeded — re-verify. The guard keeps SetMode's
    /// error (a missing covering credential, or a failed publish after the
    /// committed opt-in) on screen: a trailing verify would clear it.
    public func setMode(domain: String, managed: Bool) async {
        guard !refused(setModeAnswer(domain: domain, managed: managed)) else { return }
        await dnsDispatch(.refresh)
        guard await dnsDispatch(.setMode(domain: domain, managed: managed)) else { return }
        await dnsDispatch(.verifyRecords(domain: nil))
    }

    /// `admin-dns-manage-all-toggle` — mirror linux `dns_set_all_managed`:
    /// Refresh, then SetMode (which publishes on opt-in) per domain, STOPPING at the first failure so the offending domain's error
    /// (typically a missing covering credential) survives; only a clean sweep
    /// re-verifies. Same guard as `setMode` — an unguarded chain would wipe the
    /// rejection (domains already switched keep their new mode).
    public func setAllManaged(_ managed: Bool) async {
        guard !refused(manageAllAnswer(managed: managed)) else { return }
        await dnsDispatch(.refresh)
        var errored = false
        for name in activeDomainNames {
            guard await dnsDispatch(.setMode(domain: name, managed: managed)) else {
                errored = true; break
            }
        }
        if !errored {
            await dnsDispatch(.verifyRecords(domain: nil))
        }
    }

    /// Verify and seal a provider credential. Returns whether it was stored:
    /// the write-only form closes only then, and a rejection keeps what was typed.
    @discardableResult
    public func putCredentials(providerId: String, fields: [DnsCredentialField], label: String) async -> Bool {
        await dnsDispatch(.putCredentials(providerId: providerId, fields: fields, label: label))
    }
    public func clearCredentials(index: UInt32) async {
        await dnsDispatch(.clearCredentials(index: index))
    }

    // MARK: - Cert-lifecycle actions

    /// Single "Get / Renew" button: managed/delegated → one-step `IssueCert`;
    /// manual → two-phase `BeginManualIssueCert` (populates `pending_cert`).
    public func issueCert(domain: String, managedOrDelegated: Bool) async {
        guard !refused(certIssueAnswer(domain: domain)) else { return }
        guard let nestId = await resolveTargetNestId() else { return }
        if managedOrDelegated {
            await dnsDispatch(.issueCert(domain: domain, targetNestId: nestId))
        } else {
            await dnsDispatch(.beginManualIssueCert(domain: domain, targetNestId: nestId))
        }
        await dnsDispatch(.refreshCertStatus)
    }
    public func completeManualIssue() async {
        await dnsDispatch(.completeManualIssueCert)
        await dnsDispatch(.refreshCertStatus)
    }
    public func cancelManualIssue() async { await dnsDispatch(.cancelManualIssueCert) }
    public func delegateRenewal(domain: String, zone: String) async {
        if refused(delegatePossibility) { return }
        if refused(delegateSubmitPossibility(zone: zone)) { return }
        await dnsDispatch(.delegateRenewal(domain: domain, targetZone: zone))
    }
    public func removeDelegation(domain: String) async {
        await dnsDispatch(.removeDelegation(domain: domain))
    }
    public func setAutoRenew(domain: String, enabled: Bool) async {
        await dnsDispatch(.setAutoRenew(domain: domain, enabled: enabled))
    }

    // MARK: - Local-domain (CRUD + catch-all + role-address) actions

    /// Add the typed domain. Refuses with the draft's own reason first (the
    /// domains read resolved, a well-formed name, not already active); returns
    /// whether the nest added it — the form closes only then, and a failed save
    /// keeps what was typed.
    @discardableResult
    public func addDomain(_ draft: String) async -> Bool {
        guard !refused(addDomainAnswer(draft: draft)) else { return false }
        let domain = draft.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        // The default mirrors `local_domains.rs` DEFAULT_CERT_MODE. The MTA-STS
        // policy mode is not sent: the nest sets and advances it.
        return await localDispatch(.addDomain(domain: domain,
                                              mtaStsCertMode: "expand_primary"))
    }
    /// The domain whose remove confirm is open, or `nil` — the shared
    /// `LocalDomainsSnapshot.remove_confirm_domain` (`mail-multidomain.md`
    /// § Removing a local domain); drives `admin-dns-domain-remove-confirm-modal`.
    public var removeConfirmDomain: String? { local?.removeConfirmDomain }
    /// `admin-dns-domain-remove-button` — arms the shared confirm. Synchronous
    /// and reaches no nest; only `confirmRemoveDomain` removes.
    public func armRemoveDomain(_ domain: String) {
        guard !refused(removeAnswer(domain: domain)) else { return }
        guard let localMachine else { return }
        localMachine.armRemoveDomain(domain: domain)
        local = localMachine.snapshot()
    }
    /// `admin-dns-domain-remove-cancel-button`.
    public func cancelRemoveDomain() {
        guard let localMachine else { return }
        localMachine.cancelRemoveDomain()
        local = localMachine.snapshot()
    }
    /// `admin-dns-domain-remove-confirm-button` — removes the armed domain.
    public func confirmRemoveDomain() async {
        await localDispatch(.confirmRemoveDomain)
    }
    public func restoreDomain(_ domain: String) async {
        await localDispatch(.restoreDomain(domain: domain))
    }
    public func setCatchAll(domain: String, actorId: Data?) async {
        await localDispatch(.setCatchAllActor(domain: domain, actorId: actorId))
    }
    /// Only `dmarcPolicy` is set, so no other per-domain knob is touched.
    public func setDmarcPolicy(domain: String, policy: DomainDmarcPolicy) async {
        await localDispatch(.updateConfig(domain: domain, mtaStsMaxAgeSeconds: nil, mtaStsCertMode: nil,
                                          spfRecord: nil, dmarcPolicy: policy))
    }
    public func setRoleAddress(domain: String, role: RoleAddressKind, actorId: Data?) async {
        await localDispatch(.setRoleAddress(domain: domain, role: role, actorId: actorId))
    }

    // MARK: - Primary-domain rename (mail-primary-domain-rename.md § UX surface)
    //
    // The nest owns all validation (single-active-rename / new-primary-is-
    // additional / cert-mode / TLS-posture / SAN-cap / grace-not-expired);
    // every dispatch surfaces a refusal via `local.error`. The client only
    // picks the target + grace override and reads back the projected state.
    // Mirrors web `admin/dns/+page.svelte` (`submitRename`/`completeRename`/
    // `extendRename`/`abortRename`).

    /// `admin-dns-rename-submit-button` — begin renaming the primary to an
    /// existing active additional. `graceDays` is `nil` for the nest default (7).
    /// Returns whether the nest started it — the sheet closes only then.
    @discardableResult
    public func startPrimaryRename(newPrimaryDomainId: Data, graceDays: Int64?) async -> Bool {
        await localDispatch(.startPrimaryRename(newPrimaryDomainId: newPrimaryDomainId, graceDays: graceDays))
    }
    /// `admin-dns-rename-complete-confirm-button` — `force` is the caller's
    /// `canForceComplete` read (early-complete from `grace`, accepting the
    /// cache-flush risk); a plain complete from `readyToComplete` otherwise.
    public func completePrimaryRename(renameId: Data, force: Bool) async {
        if refused(renamePossibility(.complete)) { return }
        await localDispatch(.completePrimaryRename(renameId: renameId, force: force))
    }
    /// `admin-dns-rename-extend-button` — push the grace window out by
    /// `additionalDays`. Only the watched deadline moves, so no matrix re-check.
    public func extendPrimaryRenameGrace(renameId: Data, additionalDays: Int64) async {
        if refused(renamePossibility(.extend)) { return }
        await localDispatch(.extendPrimaryRenameGrace(renameId: renameId, additionalDays: additionalDays))
    }
    /// `admin-dns-rename-abort-confirm-button` — unwind the in-flight rename
    /// (the cheap pre-flip path, or the expensive post-flip inverse re-flip).
    public func abortPrimaryRename(renameId: Data, reason: String?) async {
        if refused(renamePossibility(.abort)) { return }
        await localDispatch(.abortPrimaryRename(renameId: renameId, reason: reason))
    }

    // MARK: - Plumbing

    /// Dispatch a DNS-machine action and return whether it COMMITTED — false if
    /// the dispatch threw OR the resulting snapshot carries an error. Callers
    /// that chain a trailing dispatch (publish/verify after SetMode) must guard
    /// on this: each dispatch clears `snapshot.error` at its start, so an
    /// unguarded trailing dispatch on a failed step wipes the good error (the
    /// macOS analog of linux `dns_set_mode`'s `if set_result.is_ok()` guard,
    /// `apps/fauna-linux/src/client.rs:3442`).
    @discardableResult
    private func dnsDispatch(_ action: DnsAction) async -> Bool {
        guard let dnsMachine else { return false }
        var ok = true
        do {
            try await dnsMachine.dispatch(action: action)
            if case .refresh = action { dnsRead = true }
        } catch { errorMessage = DisplayError.message(error); ok = false }
        let snap = dnsMachine.snapshot()
        dns = snap
        if let e = snap.error { errorMessage = e; ok = false }
        return ok
    }

    /// A local-domain action, then — when it moved the record matrix — the
    /// shared `recheck_matrix` (re-read, served-cert health, verify) before
    /// either snapshot publishes, so an added domain appears with its records
    /// and their status (`mail-multidomain.md` § Wizard steps, step 8). A thrown
    /// dispatch skips the re-check.
    ///
    /// Returns whether the action itself COMMITTED (no throw, no snapshot
    /// error) — a form's save closes the form there and nowhere else.
    @discardableResult
    private func localDispatch(_ action: LocalDomainAction) async -> Bool {
        guard let localMachine else { return false }
        var ok = true
        do {
            try await localMachine.dispatch(action: action)
            localRead = true
            if localDomainActionMovesRecordMatrix(action: action), let dnsMachine {
                await dnsMachine.recheckMatrix()
                dns = dnsMachine.snapshot()
            }
        } catch { errorMessage = DisplayError.message(error); ok = false }
        let snap = localMachine.snapshot()
        local = snap
        if let e = snap.error { errorMessage = e; ok = false }
        else if let e = dns?.error { errorMessage = e }
        return ok
    }

    private func localRefresh() async {
        guard let localMachine else { return }
        do { try await localMachine.hydrate(); localRead = true }
        catch { errorMessage = DisplayError.message(error) }
        local = localMachine.snapshot()
    }

    private func loadActors() async {
        guard let admin else { return }
        // Every account on the nest for the catch-all + role-address pickers
        // (`fauna_client_admin::users_list_all`; `admin.md` § 2 → *Which
        // accounts a picker offers*) — never a single `fauna.admin.users.list`
        // page. A failed read keeps the list already held (mirrors linux
        // `picker_users_read`), never blocking the designation.
        if let all = try? await admin.usersListAll() {
            actors = all
        }
    }

    private func resolveTargetNestId() async -> Data? {
        if let targetNestId { return targetNestId }
        do {
            let id = try await api?.boundNestId()
            targetNestId = id
            return id
        } catch {
            errorMessage = DisplayError.message(error)
            return nil
        }
    }
}
#endif // !FAUNA_KIDS
