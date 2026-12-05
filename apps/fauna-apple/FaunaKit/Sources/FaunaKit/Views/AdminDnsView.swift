// Excised from the Fauna Kids build — a whole plane the kids flavor compiles
// out (family-safety.md § The account age band, the kids-app bullet, item (4)).
#if !FAUNA_KIDS
import SwiftUI

/// The admin **`admin-dns`** page (`docs/goal/behavior/dns-management.md`
/// § App surface + `docs/goal/architecture/nest/tls-certificates.md` § C),
/// shared by macOS + iOS (one FaunaKit view, thin per-target mount points).
/// A dumb renderer of two shared-Rust snapshots merged by
/// domain name (`DnsSnapshot` + `LocalDomainsSnapshot`, via `AdminDnsVM`) and a
/// dispatcher of `DnsAction` / `LocalDomainAction`; no DNS logic here. Element IDs
/// match `tests/e2e-unified/ui.yaml` `admin-dns` / `admin-dns-domain` /
/// `admin-dns-record` / `admin-dns-credential-item` / `admin-dns-removed-domain`
/// exactly. Reference renderer: linux
/// (`apps/fauna-linux/src/views/admin.rs::build_dns_page`).
///
/// `admin-nav-back` is provided by the admin shell rail (macOS) / the navigation
/// stack (iOS), not this page.
public struct AdminDnsView: View {
    @Environment(FaunaClient.self) private var client: FaunaClient?
    @State private var vm = AdminDnsVM()
    /// Reload trigger — macOS passes the shell's `navGeneration`; iOS leaves it 0
    /// (the NavigationLink re-mounts the view, re-running the load).
    var reloadToken: Int = 0

    @State private var showAddDomain = false
    @State private var addDomainText = ""
    /// The domain whose inline delegate zone-picker is currently revealed.
    @State private var delegatingDomain: String?
    @State private var delegateZone = ""
    // Add-credential reveal form (managed-mode DNS-provider credential).
    @State private var showAddCredential = false
    @State private var selectedProvider: String?
    @State private var credValues: [String: String] = [:]

    // Primary-domain rename (mail-primary-domain-rename.md § UX surface).
    // Inline @State-driven reveals — NOT a real `.sheet`/`.confirmationDialog`:
    // system presentation layers don't reliably `.onAppear`-register in-process
    // (`apple-e2e-automation.md` § limitation 3) — matching this file's own
    // `addDomainSection`/`addCredentialForm` idiom.
    @State private var renameSheetOpen = false
    @State private var renameTarget = ""       // the picked new-primary domain name
    @State private var renameGraceDays = ""    // '' → nest default (7)
    @State private var confirmingComplete = false
    @State private var confirmingAbort = false
    @State private var extendDays = "7"

    public init(reloadToken: Int = 0) { self.reloadToken = reloadToken }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(L.admin.dns.title)
                    .font(.title)
                    .accessibilityIdentifier(Ids.pageHeading)
                Text(L.admin.dns.description)
                    .font(.caption)
                    .foregroundStyle(.secondary)

                HStack {
                    manageAllToggle
                    Spacer()
                    Button {
                        Task { await vm.refresh() }
                    } label: {
                        Label(L.admin.dns.refresh, systemImage: "arrow.clockwise")
                    }
                    .disabled(vm.isBusy)
                    .accessibilityIdentifier(Ids.adminDnsRefreshButton)
                    .automationActivate(Ids.adminDnsRefreshButton, isEnabled: { !vm.isBusy }) {
                        Task { await vm.refresh() }
                    }
                }

                // Waits for both reads, needs a domain, and its "on" needs every
                // active domain covered by a held credential.
                FaunaPossibilityReason(vm.manageAllAnswer(managed: !vm.allManaged))

                addDomainSection

                if let error = vm.errorMessage {
                    ErrorBanner(message: error)
                }

                removeConfirmSection
                renameBanner
                renameSheetSection

                certIssuanceErrorLines
                domainList
                removedDomainsSection
                credentialsSection
            }
            .padding(24)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: reloadToken) {
            guard let client else { return }
            await vm.configure(api: client.api)
        }
        // The open page's background re-check (`dns-management.md` § Manual +
        // live verification — the slow cadence): the task lives exactly as long
        // as the page is on screen, and its first fire is a full period out
        // (opening the page already verifies once). Cadence and tick are the
        // shared crate's (`recordRecheckSecs`, `backgroundRecheck`); this owns
        // only the timer.
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(Int64(recordRecheckSecs())))
                guard !Task.isCancelled else { break }
                await vm.backgroundRecheck()
            }
        }
    }

    // MARK: - Manage-all + add-domain

    private var manageAllToggle: some View {
        Toggle(isOn: Binding(
            get: { vm.allManaged },
            set: { v in Task { await vm.setAllManaged(v) } }
        )) {
            Text(L.admin.dns.manageAll)
        }
        .toggleStyle(.switch)
        .disabled(vm.isBusy)
        .accessibilityIdentifier(Ids.adminDnsManageAllToggle)
        .automationActivate(
            Ids.adminDnsManageAllToggle,
            isEnabled: { !vm.isBusy },
            value: { vm.allManaged ? "on" : "off" }
        ) {
            Task { await vm.setAllManaged(!vm.allManaged) }
        }
        // The shared answer for the flip this switch would make
        // (`dns-management.md` § Errors & edge cases), outside `automation*` so
        // the registry reads the same enabled-ness (`Possibility.swift`).
        .faunaPossible(vm.manageAllAnswer(managed: !vm.allManaged))
    }

    @ViewBuilder
    private var addDomainSection: some View {
        if showAddDomain {
            VStack(alignment: .leading, spacing: 8) {
                TextField(L.admin.dns.addDomainPlaceholder, text: $addDomainText)
                    .textFieldStyle(.roundedBorder)
                    .autocorrectionDisabled()
                    .accessibilityIdentifier(Ids.adminDnsAddDomainInput)
                    .automationField(Ids.adminDnsAddDomainInput, text: $addDomainText)
                // A domainless nest's first add is a one-way door — say so
                // before the submit that makes it irreversible
                // (`mail-multidomain.md` § Removing a local domain). The
                // nest, not this client, is authority on whether the add is
                // actually first — `addingFirstDomain` is a UX hint off the
                // already-fetched domain list.
                if vm.local?.addingFirstDomain == true {
                    Text(L.admin.dns.addDomainPrimaryWarning)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .accessibilityIdentifier(Ids.adminDnsAddDomainPrimaryWarning)
                        .automationValue(Ids.adminDnsAddDomainPrimaryWarning,
                                         text: { L.admin.dns.addDomainPrimaryWarning })
                }
                HStack {
                    Button(L.admin.dns.addDomainSubmit) { submitAddDomain() }
                        .disabled(vm.isBusy)
                        .accessibilityIdentifier(Ids.adminDnsAddDomainSubmitButton)
                        .automationActivate(
                            Ids.adminDnsAddDomainSubmitButton,
                            isEnabled: { !vm.isBusy }
                        ) { submitAddDomain() }
                        // The nest-side domain plane: adding a local domain is a
                        // nest write. (Revealing the form and typing into it are
                        // local, so those stay live — same split as the invite
                        // form.) The admin's OWN config document, by contrast,
                        // saves through `fauna.account.state.put`, which is OfflineSafe:
                        // the credential/managed/auto-renew/delegation controls on
                        // this page therefore carry NO gate on purpose.
                        .faunaGate("fauna.bridges.add_local_domain")
                        // The shared draft answer: the domains read resolved, a
                        // well-formed name, not already active.
                        .faunaPossible(vm.addDomainAnswer(draft: addDomainText))
                    Button(L.common.cancel) {
                        showAddDomain = false
                        addDomainText = ""
                    }
                    .accessibilityIdentifier(Ids.adminDnsAddDomainCancelButton)
                    .automationActivate(Ids.adminDnsAddDomainCancelButton) {
                        showAddDomain = false
                        addDomainText = ""
                    }
                }
                FaunaPossibilityReason(vm.addDomainAnswer(draft: addDomainText))
            }
        } else {
            Button(L.admin.dns.addDomain) { showAddDomain = true }
                .accessibilityIdentifier(Ids.adminDnsAddDomainButton)
                .automationActivate(Ids.adminDnsAddDomainButton) { showAddDomain = true }
        }
    }

    /// The VM refuses with the draft's reason first; the form closes, dropping
    /// what was typed, only once the nest added the domain.
    private func submitAddDomain() {
        let draft = addDomainText
        Task {
            if await vm.addDomain(draft) {
                addDomainText = ""
                showAddDomain = false
            }
        }
    }

    // MARK: - Remove confirm

    /// The shared remove confirm (`mail-multidomain.md` § Removing a local
    /// domain): painted while `LocalDomainsSnapshot.remove_confirm_domain` is
    /// set, titled and worded by the shared `remove_confirm_title/_body`. Inline
    /// (not a system sheet) like the rename reveals — see the `@State` note above.
    /// Only the confirm removes; cancel clears the shared arm.
    @ViewBuilder
    private var removeConfirmSection: some View {
        if let domain = vm.removeConfirmDomain {
            VStack(alignment: .leading, spacing: 8) {
                Text(renderLocalizedText(removeConfirmTitle(domain: domain))).font(.headline)
                Text(renderLocalizedText(removeConfirmBody(domain: domain)))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                HStack(spacing: 12) {
                    Button(L.admin.dns.removeConfirm, role: .destructive) {
                        Task { await vm.confirmRemoveDomain() }
                    }
                    .disabled(vm.isBusy)
                    .accessibilityIdentifier(Ids.adminDnsDomainRemoveConfirmButton)
                    .automationActivate(Ids.adminDnsDomainRemoveConfirmButton,
                                        isEnabled: { !vm.isBusy }) {
                        Task { await vm.confirmRemoveDomain() }
                    }
                    .faunaGate("fauna.bridges.remove_local_domain")
                    Button(L.common.cancel, role: .cancel) { vm.cancelRemoveDomain() }
                        .accessibilityIdentifier(Ids.adminDnsDomainRemoveCancelButton)
                        .automationActivate(Ids.adminDnsDomainRemoveCancelButton) {
                            vm.cancelRemoveDomain()
                        }
                }
            }
            .padding(12)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(Ids.adminDnsDomainRemoveConfirmModal)
            .automationValue(Ids.adminDnsDomainRemoveConfirmModal,
                             text: {
                                renderLocalizedText(removeConfirmTitle(domain: domain))
                                    + "\n" + renderLocalizedText(removeConfirmBody(domain: domain))
                             })
        }
    }

    // MARK: - Failing certificate orders

    /// One deployment-level line per failing nest-placed ACME order, above the
    /// per-domain rows; absent when no order is failing. The wording is the shared
    /// `cert_issuance_error_line` (never this view's own), the date the shared local `YYYY-MM-DD`
    /// render (`formatUnixLocalDate`). Plain `Text(verbatim:)` — the CA's detail is
    /// untrusted third-party text, never markdown (`tls-certificates.md` § Keeping
    /// the cert alive, *The admin sees why issuance is failing*).
    @ViewBuilder
    private var certIssuanceErrorLines: some View {
        let errors = vm.dns?.certIssuanceErrors ?? []
        if !errors.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(errors.enumerated()), id: \.offset) { _, row in
                    let line = FaunaFFISwift.certIssuanceErrorLine(
                        e: row, date: formatUnixLocalDate(secs: row.failedAtUnix))
                    Text(verbatim: line)
                        .font(.callout)
                        .foregroundStyle(.red)
                        .accessibilityIdentifier(Ids.adminDnsCertIssuanceError)
                        .automationValue(Ids.adminDnsCertIssuanceError, text: { line })
                }
            }
        }
    }

    // MARK: - Domain list

    @ViewBuilder
    private var domainList: some View {
        let names = vm.activeDomainNames
        if names.isEmpty && vm.resolvedLocal == nil {
            // Loading is not empty (`dns-management.md` § Errors & edge cases).
            Text(L.common.loading)
                .font(.callout)
                .foregroundStyle(.secondary)
        } else if names.isEmpty {
            Text(L.admin.dns.empty)
                .font(.callout)
                .foregroundStyle(.secondary)
        } else {
            VStack(alignment: .leading, spacing: 20) {
                ForEach(Array(names.enumerated()), id: \.element) { offset, name in
                    // Scoped container (goal-doc rule 5): the admin actions drive
                    // `scope="admin-dns-domain[N]/..."`, and the cert-delegate
                    // form's submit/cancel are SINGLETONS revealed on one row —
                    // the flat occurrence-index heuristic maps scope index N to
                    // occurrence N of a 1-element id and can never resolve N≥1.
                    // Real subtree paths make those scoped queries containment-
                    // based, like media-item / post-card.
                    domainSection(name)
                        .automationScope(Ids.adminDnsDomain, index: offset)
                    Divider()
                }
            }
        }
    }

    private func domainSection(_ name: String) -> some View {
        let ld = vm.localDomain(name)
        let dd = vm.dnsDomain(name)
        let isPrimary = ld?.isPrimary ?? dd?.isPrimary ?? false
        return VStack(alignment: .leading, spacing: 10) {
            domainHeader(name: name, isPrimary: isPrimary, hasDns: dd != nil)
            domainRowReasons(name: name, isPrimary: isPrimary, hasDns: dd != nil)
            if vm.isManagedOrDelegated(name) {
                autoRenewToggle(name: name, current: dd?.autoRenew ?? true)
            }
            if let ld {
                catchAllPicker(ld)
                catchAllClearedBySuccessionState(ld)
                dmarcPolicyPicker(ld)
                roleAddressPickers(ld)
            }
            certStatusBadge(name)
            certIssuanceBlock(name)
            certDelegationBlock(name)
            if let dd {
                ForEach(Array(dd.records.enumerated()), id: \.offset) { _, record in
                    recordCard(record)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(Ids.adminDnsDomain)
        // Per-row presence entry so the flat in-process registry can `count`
        // `admin-dns-domain` sections (one entry per rendered domain).
        .automationValue(Ids.adminDnsDomain, text: { name })
    }

    /// The visible reasons of the header's disabled controls — each renders
    /// nothing unless its answer is blocked. Opting in to managed mode needs a
    /// covering credential; the add-credential button stays offered as the step
    /// that unblocks it.
    @ViewBuilder
    private func domainRowReasons(name: String, isPrimary: Bool, hasDns: Bool) -> some View {
        if hasDns {
            FaunaPossibilityReason(vm.setModeAnswer(domain: name, managed: !vm.isManaged(name)))
        }
        FaunaPossibilityReason(vm.removeAnswer(domain: name))
        FaunaPossibilityReason(isPrimary ? vm.renameAnswer : vm.promoteAnswer)
    }

    private func domainHeader(name: String, isPrimary: Bool, hasDns: Bool) -> some View {
        HStack(alignment: .firstTextBaseline) {
            automationText(Ids.adminDnsDomainName, name)
                .font(.headline)
                .textSelection(.enabled)
            if isPrimary {
                // `automationText` registers the in-process read `count` uses on iOS;
                // a bare `.accessibilityIdentifier` is invisible to that registry.
                automationText(Ids.adminDnsDomainPrimaryBadge, L.admin.dns.primaryBadge)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            if hasDns {
                Toggle(isOn: Binding(
                    get: { vm.isManaged(name) },
                    set: { v in Task { await vm.setMode(domain: name, managed: v) } }
                )) {
                    Text(vm.isManaged(name) ? L.admin.dns.modeManaged : L.admin.dns.modeManual)
                        .font(.caption)
                }
                .toggleStyle(.button)
                .disabled(vm.isBusy)
                .accessibilityIdentifier(Ids.adminDnsDomainMode)
                .automationActivate(
                    Ids.adminDnsDomainMode,
                    isEnabled: { !vm.isBusy },
                    value: { vm.isManaged(name) ? L.admin.dns.modeManaged : L.admin.dns.modeManual }
                ) {
                    Task { await vm.setMode(domain: name, managed: !vm.isManaged(name)) }
                }
                // For the flip this control would make: opting out always may,
                // opting in needs a held credential covering the domain.
                .faunaPossible(vm.setModeAnswer(domain: name, managed: !vm.isManaged(name)))
            }
            // Present on every active row; disabled on the primary with the
            // shared answer's reason (it is renamed away, never removed). Arms
            // the shared confirm (synchronous, no nest); the removal itself is
            // the modal's confirm button.
            Button(L.admin.dns.remove, role: .destructive) {
                vm.armRemoveDomain(name)
            }
            .controlSize(.small)
            .disabled(vm.isBusy)
            .accessibilityIdentifier(Ids.adminDnsDomainRemoveButton)
            .automationActivate(
                Ids.adminDnsDomainRemoveButton,
                isEnabled: { !vm.isBusy }
            ) {
                vm.armRemoveDomain(name)
            }
            .faunaGate("fauna.bridges.remove_local_domain")
            .faunaPossible(vm.removeAnswer(domain: name))
            renamePromoteAffordance(name: name, isPrimary: isPrimary)
        }
    }

    /// Primary-domain rename affordances (`mail-primary-domain-rename.md`
    /// § UX surface). On the **primary** row: "Rename primary" (disabled with
    /// the shared answer's reason while a rename is in flight or until a
    /// non-primary domain exists — the two-step rule) + the in-flight state
    /// text. On a **non-primary** row: "Promote to primary" (disabled with its
    /// reason while a rename is running — `dns-management.md` § Errors & edge
    /// cases). Structural if/else — each branch is a genuine mount/unmount as
    /// `isPrimary`/`vm.activeRename` flip (`apple-e2e-automation.md`'s documented-safe
    /// "conditionally-hidden element must be ABSENT" pattern) — NOT a captured
    /// struct snapshot, so this never hits the stale-closure class of bug
    /// found in `task-delegation-kind-runner` (every dynamic read
    /// below routes through `vm.` live, never a locally-bound `let` snapshot).
    @ViewBuilder
    private func renamePromoteAffordance(name: String, isPrimary: Bool) -> some View {
        if isPrimary {
            Button(L.admin.dns.rename.button) { openRenameSheet(target: "") }
                .controlSize(.small)
                .disabled(vm.isBusy)
                .accessibilityIdentifier(Ids.adminDnsDomainRenameButton)
                .automationActivate(
                    Ids.adminDnsDomainRenameButton,
                    isEnabled: { !vm.isBusy }
                ) { openRenameSheet(target: "") }
                .faunaPossible(vm.renameAnswer)
            if vm.activeRename != nil {
                automationText(
                    Ids.adminDnsDomainRenameState,
                    vm.activeRename.map { "\(L.admin.dns.rename.renamingTo) \($0.newPrimaryDomain) (\($0.state))" } ?? ""
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        } else {
            Button(L.admin.dns.rename.promote) { openRenameSheet(target: name) }
                .controlSize(.small)
                .disabled(vm.isBusy)
                .accessibilityIdentifier(Ids.adminDnsDomainPromoteButton)
                .automationActivate(Ids.adminDnsDomainPromoteButton, isEnabled: { !vm.isBusy }) {
                    openRenameSheet(target: name)
                }
                .faunaPossible(vm.promoteAnswer)
        }
    }

    private func autoRenewToggle(name: String, current: Bool) -> some View {
        Toggle(isOn: Binding(
            get: { current },
            set: { v in Task { await vm.setAutoRenew(domain: name, enabled: v) } }
        )) {
            Text(L.admin.dns.cert.autoRenew).font(.caption)
        }
        // `.switch` (not macOS-only `.checkbox`, which fails to compile on iOS:
        // "'checkbox' is unavailable in iOS" — it broke the FaunaiOS build, so
        // the whole iOS e2e suite skipped "iOS setup not available"). Matches the
        // sibling toggles in this view (domain-mode l.85) — cross-platform + uniform.
        .toggleStyle(.switch)
        .disabled(vm.isBusy)
        .accessibilityIdentifier(Ids.adminDnsDomainAutoRenew)
        .automationActivate(
            Ids.adminDnsDomainAutoRenew,
            isEnabled: { !vm.isBusy },
            // Re-read live state (the `current` param is the render-time snapshot);
            // `value` backs the `state` test-attr → "on"/"off".
            value: { (vm.dnsDomain(name)?.autoRenew ?? current) ? "on" : "off" }
        ) {
            let now = vm.dnsDomain(name)?.autoRenew ?? current
            Task { await vm.setAutoRenew(domain: name, enabled: !now) }
        }
    }

    // MARK: - Catch-all + role-address pickers

    private func catchAllPicker(_ d: LocalDomainView) -> some View {
        let current = d.catchAllActorId.map { data_to_hex($0) } ?? ""
        return Picker(L.admin.dns.catchAllLabel, selection: Binding(
            get: { current },
            set: { hex in
                Task { await vm.setCatchAll(domain: d.domain, actorId: hex.isEmpty ? nil : hex_to_data(hex)) }
            }
        )) {
            Text(L.admin.dns.catchAllNone).tag("")
            ForEach(vm.actors, id: \.actorId) { a in
                Text(vm.actorLabel(a.actorId)).tag(data_to_hex(a.actorId))
            }
            // Keep the current designation selectable if it's outside the loaded page.
            if let id = d.catchAllActorId, !vm.actors.contains(where: { $0.actorId == id }) {
                Text(vm.actorLabel(id)).tag(current)
            }
        }
        .pickerStyle(.menu)
        .disabled(vm.isBusy)
        .accessibilityIdentifier(Ids.adminDnsDomainCatchAllSelect)
        .automationSelect(
            Ids.adminDnsDomainCatchAllSelect,
            // Read the current selection's *display text* (the action layer's
            // `catch_all_selected` get_text expects the label, not the hex tag).
            value: {
                guard let id = vm.localDomain(d.domain)?.catchAllActorId else {
                    return L.admin.dns.catchAllNone
                }
                return vm.actorLabel(id)
            },
            // Every painted option text (the Picker's own rows, in order), so
            // the picker-label collision witness can assert the whole set is
            // injective (drivers/base.py `option_texts`).
            options: {
                var texts = [L.admin.dns.catchAllNone] + vm.actors.map { vm.actorLabel($0.actorId) }
                if let id = d.catchAllActorId, !vm.actors.contains(where: { $0.actorId == id }) {
                    texts.append(vm.actorLabel(id))
                }
                return texts
            },
            isEnabled: { !vm.isBusy }
        ) { displayText in
            let actorId = actorIdForLabel(displayText)
            Task { await vm.setCatchAll(domain: d.domain, actorId: actorId) }
        }
        // The picker COMMITS on pick (no draft), and designate/clear are the same
        // kind — `actor: None` is the clear.
        .faunaGate("fauna.bridges.set_catch_all_actor")
    }

    /// Present only when a SUCCESSION (not an admin) last cleared this domain's
    /// catch-all — tells the admin why the picker above reads "None"
    /// and that unmatched mail is now bouncing; re-designating via that same
    /// picker is the fix. Same read-only-explainer idiom as the rename-state
    /// label (`Ids.adminDnsDomainRenameState` above) — linux's `build_domain_section`
    /// is the reference (`ADMIN_DNS_DOMAIN_CATCH_ALL_CLEARED_STATE`).
    @ViewBuilder
    private func catchAllClearedBySuccessionState(_ d: LocalDomainView) -> some View {
        if d.catchAllClearedBySuccessionAt != nil {
            automationText(Ids.adminDnsDomainCatchAllClearedState, L.admin.dns.catchAllClearedBySuccession)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    /// Map a picker option's *display text* (what the driver's `select(id, value)`
    /// sends, and what the menu shows) back to an actor id. Returns `nil` for the
    /// "None" / "Admin (default)" sentinel rows (which clear the designation). The
    /// inverse of `vm.actorLabel(_:)` over the loaded actor page.
    private func actorIdForLabel(_ text: String) -> Data? {
        if text == L.admin.dns.catchAllNone || text == L.admin.dns.roleAddressAdminDefault {
            return nil
        }
        return vm.actors.first { vm.actorLabel($0.actorId) == text }?.actorId
    }

    /// Per-domain published DMARC policy (`dmarc-reporting.md` § Multi-domain
    /// deployments). A RAW-VALUE picker: the option list, the RFC 7489 tag each
    /// option round-trips and the policy it names all come from the shared
    /// `dmarcPolicyOptions()`; the localized label only paints. `reject`, the
    /// default, clears the override. The write sets only `dmarcPolicy`.
    private func dmarcPolicyPicker(_ d: LocalDomainView) -> some View {
        let options = dmarcPolicyOptions()
        return Picker(L.admin.dns.dmarcPolicyLabel, selection: Binding(
            get: { d.dmarcPolicy },
            set: { policy in Task { await vm.setDmarcPolicy(domain: d.domain, policy: policy) } }
        )) {
            ForEach(options, id: \.value) { option in
                Text(renderLocalizedText(option.label)).tag(option.policy)
            }
        }
        .pickerStyle(.menu)
        .disabled(vm.isBusy)
        .accessibilityIdentifier(Ids.adminDnsDomainDmarcPolicySelect)
        .automationSelect(
            Ids.adminDnsDomainDmarcPolicySelect,
            // The RFC 7489 tag, not the localized label (the action layer's
            // `dmarc_policy_selected` get_text and `set_dmarc_policy` select).
            value: {
                let live = vm.localDomain(d.domain)?.dmarcPolicy ?? d.dmarcPolicy
                return options.first { $0.policy == live }?.value ?? ""
            },
            isEnabled: { !vm.isBusy }
        ) { tag in
            guard let policy = options.first(where: { $0.value == tag })?.policy else { return }
            Task { await vm.setDmarcPolicy(domain: d.domain, policy: policy) }
        }
        .faunaGate("fauna.bridges.update_local_domain_config")
    }

    private func roleAddressPickers(_ d: LocalDomainView) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(L.admin.dns.roleAddressLabel).font(.caption).foregroundStyle(.secondary)
            ForEach(roleAddressOptions(), id: \.key) { option in
                roleAddressPicker(d, option)
            }
        }
    }

    private func roleAddressPicker(_ d: LocalDomainView, _ option: RoleAddressOption) -> some View {
        let role = option.kind
        let key = option.key
        let currentId = d.roleAddressOverrides.first { $0.role == role }?.actorId
        let current = currentId.map { data_to_hex($0) } ?? ""
        return Picker("\(key)@", selection: Binding(
            get: { current },
            set: { hex in
                Task { await vm.setRoleAddress(domain: d.domain, role: role, actorId: hex.isEmpty ? nil : hex_to_data(hex)) }
            }
        )) {
            Text(L.admin.dns.roleAddressAdminDefault).tag("")
            ForEach(vm.actors, id: \.actorId) { a in
                Text(vm.actorLabel(a.actorId)).tag(data_to_hex(a.actorId))
            }
            if let id = currentId, !vm.actors.contains(where: { $0.actorId == id }) {
                Text(vm.actorLabel(id)).tag(current)
            }
        }
        .pickerStyle(.menu)
        .disabled(vm.isBusy)
        .accessibilityIdentifier("admin-dns-domain-role-address-\(key)-select")
        .automationSelect(
            "admin-dns-domain-role-address-\(key)-select",
            // Read the current selection's *display text* (the action layer's
            // `role_address_selected` get_text expects the label, not the hex tag).
            value: {
                let liveId = vm.localDomain(d.domain)?
                    .roleAddressOverrides.first { $0.role == role }?.actorId
                guard let liveId else { return L.admin.dns.roleAddressAdminDefault }
                return vm.actorLabel(liveId)
            },
            // Every painted option text, as on the catch-all picker above.
            options: {
                var texts = [L.admin.dns.roleAddressAdminDefault] + vm.actors.map { vm.actorLabel($0.actorId) }
                if let id = currentId, !vm.actors.contains(where: { $0.actorId == id }) {
                    texts.append(vm.actorLabel(id))
                }
                return texts
            },
            isEnabled: { !vm.isBusy }
        ) { displayText in
            let actorId = actorIdForLabel(displayText)
            Task { await vm.setRoleAddress(domain: d.domain, role: role, actorId: actorId) }
        }
        .faunaGate("fauna.bridges.set_role_address")
    }

    // MARK: - Cert lifecycle (status badge + issuance + delegation)

    @ViewBuilder
    private func certStatusBadge(_ name: String) -> some View {
        let cert = vm.certStatus(name)
        // One shared call decides the whole badge: the state word AND which of the
        // two mutually-exclusive sub-labels follows it. `nil` = still checking.
        let view = cert.map { FaunaFFISwift.certRowStatusView(row: $0) }
        HStack(spacing: 6) {
            Text(L.admin.dns.cert.label).font(.caption).foregroundStyle(.secondary)
            Text(view.map { renderLocalizedText($0.state) } ?? L.admin.dns.statusChecking)
                .font(.caption.weight(.medium))
                .foregroundStyle(certStateColor(cert))
            // The shared `cert_status_view` decides the sub-label — the floor's
            // "(self-signed)", or a trusted cert's expiry, NEVER both. Suppressing
            // the floor's reassuring-looking `not_after` on an untrusted cert is
            // now `show_self_signed`, not a per-app `else if` (value-formatting.md
            // § Cert status badge; the exclusion is the shared contract's).
            if let view {
                if view.showSelfSigned {
                    Text(L.admin.dns.cert.selfSigned).font(.caption2).foregroundStyle(.secondary)
                } else if let exp = view.expiresAtUnix {
                    Text(L.admin.dns.cert.expires(date: formatDate(exp)))
                        .font(.caption2).foregroundStyle(.secondary)
                }
            }
        }
        .accessibilityIdentifier(Ids.adminDnsCertStatus)
        // Composite label (label + state + badges); register the state text the
        // `cert_statuses` get_text reads. Re-read live so a refresh updates it.
        .automationValue(Ids.adminDnsCertStatus, text: { certStateWord(vm.certStatus(name)) })
    }

    // The state word is the shared `cert_status_label` (via `cert_status_view`);
    // The typed row crosses the FFI whole (`cert_row_status_view`), so the
    // state->key map lives once in shared Rust, not per app. `nil` cert = still checking.
    private func certStateWord(_ cert: CertStatusRow?) -> String {
        guard let cert else { return L.admin.dns.statusChecking }
        return renderLocalizedText(FaunaFFISwift.certRowStatusView(row: cert).state)
    }
    private func certStateColor(_ cert: CertStatusRow?) -> Color {
        switch cert?.state {
        case .validTrusted: .green
        case .onFloorRenewNeeded, .expiring: .orange
        case .none: .secondary
        }
    }

    @ViewBuilder
    private func certIssuanceBlock(_ name: String) -> some View {
        let pending = vm.pendingCert(name)
        VStack(alignment: .leading, spacing: 8) {
            Button(L.admin.dns.cert.issue) {
                Task { await vm.issueCert(domain: name, managedOrDelegated: vm.isManagedOrDelegated(name)) }
            }
            .controlSize(.small)
            .disabled(vm.isBusy)
            .accessibilityIdentifier(Ids.adminDnsCertIssueButton)
            .automationActivate(
                Ids.adminDnsCertIssueButton,
                isEnabled: { !vm.isBusy }
            ) {
                Task { await vm.issueCert(domain: name, managedOrDelegated: vm.isManagedOrDelegated(name)) }
            }
            // This button covers BOTH issuance paths and they have different
            // classes, so the kind is taken from the SAME discriminant the action
            // itself uses rather than guessed: managed/delegated runs the whole
            // order and ends by delivering the cert to the nest
            // (`fauna.tls.publish_cert`), while manual *phase 1* only opens the CA
            // order and stashes the breadcrumb in the admin's own config document
            // (`fauna.account.state.put`, OfflineSafe — so that path stays live, decided
            // by the shared table, never by a class test written here).
            .faunaGate(vm.isManagedOrDelegated(name)
                       ? "fauna.tls.publish_cert" : "fauna.account.state.put")
            // The page's own answer: not while this domain's manual order waits
            // to be finished or cancelled (`cert_issue_possibility`).
            .faunaPossible(vm.certIssueAnswer(domain: name))
            FaunaPossibilityReason(vm.certIssueAnswer(domain: name))

            if let pending {
                Text(L.admin.dns.cert.pasteInstructions).font(.caption).foregroundStyle(.secondary)
                ForEach(Array(pending.challenges.enumerated()), id: \.offset) { _, challenge in
                    recordCard(challenge)
                }
                HStack {
                    Button(L.admin.dns.cert.issueComplete) {
                        Task { await vm.completeManualIssue() }
                    }
                    .disabled(vm.isBusy)
                    .accessibilityIdentifier(Ids.adminDnsCertCompleteButton)
                    .automationActivate(
                        Ids.adminDnsCertCompleteButton,
                        isEnabled: { !vm.isBusy }
                    ) {
                        Task { await vm.completeManualIssue() }
                    }
                    // Manual phase 2 finishes the order and DELIVERS the cert to
                    // the nest; Cancel beside it only clears the local breadcrumb,
                    // so it stays live with no nest.
                    .faunaGate("fauna.tls.publish_cert")
                    Button(L.admin.dns.cert.issueCancel) {
                        Task { await vm.cancelManualIssue() }
                    }
                    .accessibilityIdentifier(Ids.adminDnsCertCancelButton)
                    .automationActivate(Ids.adminDnsCertCancelButton) {
                        Task { await vm.cancelManualIssue() }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func certDelegationBlock(_ name: String) -> some View {
        if let delegation = vm.delegation(name) {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text(L.admin.dns.cert.renewalsAutomated)
                        .font(.caption).foregroundStyle(.green)
                    Spacer()
                    Button(L.admin.dns.cert.removeDelegation, role: .destructive) {
                        Task { await vm.removeDelegation(domain: name) }
                    }
                    .controlSize(.small)
                    .disabled(vm.isBusy)
                    .accessibilityIdentifier(Ids.adminDnsCertRemoveDelegationButton)
                    .automationActivate(
                        Ids.adminDnsCertRemoveDelegationButton,
                        isEnabled: { !vm.isBusy }
                    ) {
                        Task { await vm.removeDelegation(domain: name) }
                    }
                }
                recordCard(delegation.cname)
            }
        } else if delegatingDomain == name {
            HStack {
                Picker(L.admin.dns.cert.delegateZoneLabel, selection: $delegateZone) {
                    ForEach(vm.credZones, id: \.self) { zone in Text(zone).tag(zone) }
                }
                .pickerStyle(.menu)
                .accessibilityIdentifier(Ids.adminDnsCertDelegateZoneSelect)
                .automationSelect(
                    Ids.adminDnsCertDelegateZoneSelect,
                    value: { delegateZone },
                    isEnabled: { !vm.isBusy }
                ) { zone in delegateZone = zone }
                Button(L.admin.dns.cert.delegateSubmit) {
                    let zone = delegateZone
                    Task { await vm.delegateRenewal(domain: name, zone: zone); delegatingDomain = nil }
                }
                .disabled(vm.isBusy || !vm.delegateSubmitPossibility(zone: delegateZone).isPossible)
                .accessibilityIdentifier(Ids.adminDnsCertDelegateSubmitButton)
                .automationActivate(
                    Ids.adminDnsCertDelegateSubmitButton,
                    isEnabled: { !vm.isBusy && vm.delegateSubmitPossibility(zone: delegateZone).isPossible }
                ) {
                    let zone = delegateZone
                    Task { await vm.delegateRenewal(domain: name, zone: zone); delegatingDomain = nil }
                }
                .faunaPossible(vm.delegateSubmitPossibility(zone: delegateZone))
                Button(L.admin.dns.cert.delegateCancel) { delegatingDomain = nil }
                    .accessibilityIdentifier(Ids.adminDnsCertDelegateCancelButton)
                    .automationActivate(Ids.adminDnsCertDelegateCancelButton) {
                        delegatingDomain = nil
                    }
            }
        } else {
            Button(L.admin.dns.cert.delegate) { beginDelegate(name) }
            .controlSize(.small)
            .disabled(vm.isBusy)
            .accessibilityIdentifier(Ids.adminDnsCertDelegateButton)
            .automationActivate(
                Ids.adminDnsCertDelegateButton,
                isEnabled: { !vm.isBusy && vm.delegatePossibility.isPossible }
            ) { beginDelegate(name) }
            // Blocked until a held credential covers a zone; the reason names
            // the unblocking step (add a DNS-provider credential).
            .faunaPossible(vm.delegatePossibility)
        }
    }

    /// Reveal the inline CNAME renewal-delegation form for `name`, defaulting the
    /// zone-picker to the first held-credential zone. Shared by the reveal Button
    /// and its `.automationActivate` so the two never diverge.
    private func beginDelegate(_ name: String) {
        if vm.refused(vm.delegatePossibility) { return }
        delegateZone = vm.credZones.first ?? ""
        delegatingDomain = name
    }

    // MARK: - Primary-domain rename (mail-primary-domain-rename.md § UX surface)

    /// Deployment-wide in-flight/grace-window rename banner. A dumb render of
    /// `vm.activeRename` — the descriptive text (title/old→new/state/countdown)
    /// is plain, un-registered `Text` (ui.yaml's `admin-dns-rename-banner`
    /// component carries no dedicated state/countdown child id, only the
    /// container + the 6 action-button ids below), so re-reading it fresh on
    /// every body pass is sufficient; only the action affordances need
    /// automation registration.
    @ViewBuilder
    private var renameBanner: some View {
        if let rename = vm.activeRename {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text(L.admin.dns.rename.bannerTitle).font(.headline)
                    Text("\(rename.oldPrimaryDomain) → \(rename.newPrimaryDomain)")
                        .font(.callout.monospaced())
                }
                HStack(spacing: 12) {
                    Text("\(L.admin.dns.rename.stateLabel) \(rename.state)")
                    if rename.isPostFlipActive, let endsAt = rename.graceEndsAt {
                        Text("\(L.admin.dns.rename.graceEnds) \(graceRemaining(endsAt))")
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                renameBannerActions
            }
            .padding(12)
            .background(Color.secondary.opacity(0.08))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(Ids.adminDnsRenameBanner)
            // Presence entry so the flat in-process registry can `count`
            // the banner (a bare `.accessibilityIdentifier` is invisible to it).
            .automationValue(Ids.adminDnsRenameBanner, text: { "" })
        }
    }

    /// Complete / extend / abort, each gated on the rename view's `can*` flags
    /// (the nest owns validation; the client only shows/hides) and reveal-then-
    /// confirm for the two destructive-ish transitions. Every `isEnabled`/
    /// dispatch closure re-reads `vm.activeRename` live rather than closing
    /// over the `rename` snapshot bound above, so this stays correct across
    /// the rename's whole non-terminal lifetime without the banner itself
    /// remounting (the fixed-identity / live-changing-field hazard
    /// documented for `task-delegation-kind-runner`).
    @ViewBuilder
    private var renameBannerActions: some View {
        if let rename = vm.activeRename {
            HStack(spacing: 8) {
                Group {
                    if confirmingComplete {
                        if rename.canForceComplete {
                            Text(L.admin.dns.rename.completeForceWarning)
                                .font(.caption2)
                                .foregroundStyle(.orange)
                        }
                        Button(L.admin.dns.rename.completeConfirm) { completeRename() }
                            .accessibilityIdentifier(Ids.adminDnsRenameCompleteConfirmButton)
                            .automationActivate(Ids.adminDnsRenameCompleteConfirmButton) { completeRename() }
                            .faunaGate("fauna.bridges.complete_primary_domain_rename")
                    } else {
                        Button(L.admin.dns.rename.complete) { confirmingComplete = true }
                            .accessibilityIdentifier(Ids.adminDnsRenameCompleteButton)
                            .automationActivate(Ids.adminDnsRenameCompleteButton) {
                                confirmingComplete = true
                            }
                    }
                }
                .faunaPossible(vm.renamePossibility(.complete))
                Group {
                    TextField("", text: $extendDays)
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 50)
                        .accessibilityIdentifier(Ids.adminDnsRenameExtendDaysInput)
                        .automationField(Ids.adminDnsRenameExtendDaysInput, text: $extendDays)
                    Button(L.admin.dns.rename.extend) { extendRename() }
                        .accessibilityIdentifier(Ids.adminDnsRenameExtendButton)
                        .automationActivate(Ids.adminDnsRenameExtendButton) { extendRename() }
                        .faunaGate("fauna.bridges.extend_primary_domain_rename_grace")
                        // Held to the nest's day range (blank or 1–30) by the
                        // shared answer; an invalid draft is refused, never
                        // replaced by the default.
                        .faunaPossible(localDomainExtendDraftPossibility(days: extendDays))
                    FaunaPossibilityReason(localDomainExtendDraftPossibility(days: extendDays))
                }
                .faunaPossible(vm.renamePossibility(.extend))
                Group {
                    if confirmingAbort {
                        if !rename.isPreFlip {
                            Text(L.admin.dns.rename.abortPostflipWarning)
                                .font(.caption2)
                                .foregroundStyle(.orange)
                        }
                        Button(L.admin.dns.rename.abortConfirm, role: .destructive) { abortRename() }
                            .accessibilityIdentifier(Ids.adminDnsRenameAbortConfirmButton)
                            .automationActivate(Ids.adminDnsRenameAbortConfirmButton) { abortRename() }
                            .faunaGate("fauna.bridges.abort_primary_domain_rename")
                    } else {
                        Button(L.admin.dns.rename.abort, role: .destructive) { confirmingAbort = true }
                            .accessibilityIdentifier(Ids.adminDnsRenameAbortButton)
                            .automationActivate(Ids.adminDnsRenameAbortButton) {
                                confirmingAbort = true
                            }
                    }
                }
                .faunaPossible(vm.renamePossibility(.abort))
            }
            .controlSize(.small)
            .disabled(vm.isBusy)
        }
    }

    /// Start-a-rename wizard (inline reveal, single instance — opened from
    /// either the primary row's "Rename primary" or a non-primary row's
    /// "Promote to primary"). Picks the new primary from the existing active
    /// non-primary domains (the two-step rule — the wizard never adds a
    /// domain) plus an optional grace-days override, then dispatches
    /// `StartPrimaryRename`.
    @ViewBuilder
    private var renameSheetSection: some View {
        if renameSheetOpen {
            VStack(alignment: .leading, spacing: 8) {
                Text(L.admin.dns.rename.sheetTitle).font(.headline)
                renameTargetPicker
                TextField(L.admin.dns.rename.graceDaysLabel, text: $renameGraceDays)
                    .textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier(Ids.adminDnsRenameGraceDaysInput)
                    .automationField(Ids.adminDnsRenameGraceDaysInput, text: $renameGraceDays)
                HStack {
                    Button(L.admin.dns.rename.submit) { submitRename() }
                        .disabled(vm.isBusy)
                        .accessibilityIdentifier(Ids.adminDnsRenameSubmitButton)
                        .automationActivate(
                            Ids.adminDnsRenameSubmitButton,
                            isEnabled: { !vm.isBusy }
                        ) { submitRename() }
                        // Opening this wizard and picking a target are local; only
                        // the submit starts the nest-side rename.
                        .faunaGate("fauna.bridges.start_primary_domain_rename")
                        // The sheet's shared draft answer: no rename in flight,
                        // an active non-primary target, a grace blank or 1–30.
                        .faunaPossible(vm.renameDraftAnswer(target: renameTarget, graceDays: renameGraceDays))
                    Button(L.admin.dns.rename.cancel) { cancelRenameSheet() }
                        .accessibilityIdentifier(Ids.adminDnsRenameCancelButton)
                        .automationActivate(Ids.adminDnsRenameCancelButton) { cancelRenameSheet() }
                }
                FaunaPossibilityReason(vm.renameDraftAnswer(target: renameTarget, graceDays: renameGraceDays))
            }
            .padding(12)
            .background(Color.secondary.opacity(0.06))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(Ids.adminDnsRenameSheet)
            .automationValue(Ids.adminDnsRenameSheet, text: { "" })
        }
    }

    /// The promotion-target picker (`admin-dns-rename-new-primary-select`) —
    /// active non-primary domains, re-derived from `vm` live on every render
    /// (never a captured snapshot) so it stays current for as long as the
    /// sheet happens to stay open.
    private var renameTargetPicker: some View {
        let options = vm.activeDomainNames.filter { !(vm.localDomain($0)?.isPrimary ?? false) }
        return Picker(L.admin.dns.rename.newPrimaryLabel, selection: $renameTarget) {
            ForEach(options, id: \.self) { d in Text(d).tag(d) }
        }
        .pickerStyle(.menu)
        .accessibilityIdentifier(Ids.adminDnsRenameNewPrimarySelect)
        .automationSelect(
            Ids.adminDnsRenameNewPrimarySelect,
            value: { renameTarget },
            isEnabled: { !vm.isBusy }
        ) { picked in renameTarget = picked }
    }

    /// Reveal the sheet, pre-targeting `target` when opened from a non-primary
    /// row's "Promote to primary" (mirrors web `openRenameSheet`,
    /// `admin/dns/+page.svelte`). An empty `target` (opened from the primary
    /// row's "Rename primary") defaults to the first active non-primary domain.
    private func openRenameSheet(target: String) {
        guard !vm.refused(target.isEmpty ? vm.renameAnswer : vm.promoteAnswer) else { return }
        renameTarget = target.isEmpty
            ? (vm.activeDomainNames.first { !(vm.localDomain($0)?.isPrimary ?? false) } ?? "")
            : target
        renameGraceDays = ""
        renameSheetOpen = true
    }
    private func cancelRenameSheet() {
        renameSheetOpen = false
        renameTarget = ""
        renameGraceDays = ""
    }
    /// Refuses with the sheet's draft answer first; the sheet closes only once
    /// the nest started the rename, and a refusal keeps the pick and the grace.
    private func submitRename() {
        guard !vm.refused(vm.renameDraftAnswer(target: renameTarget, graceDays: renameGraceDays)),
              let domainId = vm.localDomain(renameTarget)?.domainId else { return }
        // Blank → the nest's default window; anything else passed the answer
        // above, so it is never silently replaced by a default.
        let days = localDomainRenameDays(draft: renameGraceDays)
        Task {
            if await vm.startPrimaryRename(newPrimaryDomainId: domainId, graceDays: days) {
                cancelRenameSheet()
            }
        }
    }
    private func completeRename() {
        guard let rename = vm.activeRename else { return }
        let force = rename.canForceComplete
        confirmingComplete = false
        Task { await vm.completePrimaryRename(renameId: rename.renameId, force: force) }
    }
    private func extendRename() {
        guard let rename = vm.activeRename,
              !vm.refused(localDomainExtendDraftPossibility(days: extendDays)) else { return }
        // Blank → the default extension (tui's `DEFAULT_RENAME_EXTEND_DAYS`).
        let days = localDomainRenameDays(draft: extendDays) ?? Self.defaultRenameExtendDays
        Task { await vm.extendPrimaryRenameGrace(renameId: rename.renameId, additionalDays: days) }
    }
    /// How many days the extend button adds when its input is blank — the
    /// nest's own default window (tui's `DEFAULT_RENAME_EXTEND_DAYS`).
    private static let defaultRenameExtendDays: Int64 = 7
    private func abortRename() {
        guard let rename = vm.activeRename else { return }
        confirmingAbort = false
        Task { await vm.abortPrimaryRename(renameId: rename.renameId, reason: nil) }
    }
    /// Client-rendered countdown to `graceEndsAt` (the state is nest-
    /// authoritative; only the *display* is client-side). Shared formatting
    /// via `fauna_core::format::grace_countdown`.
    private func graceRemaining(_ endsAtMs: Int64) -> String {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        guard let lt = FaunaFFISwift.graceCountdown(deadlineMs: endsAtMs, nowMs: nowMs) else {
            return L.admin.dns.rename.graceElapsed
        }
        return renderLocalizedText(lt)
    }

    // MARK: - Record card

    private func recordCard(_ record: DnsRecordRow) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(L.admin.dns.fieldName).font(.caption2).foregroundStyle(.secondary)
                automationText(Ids.adminDnsRecordName, record.name)
                    .font(.caption.monospaced()).textSelection(.enabled)
            }
            HStack {
                Text(L.admin.dns.fieldType).font(.caption2).foregroundStyle(.secondary)
                automationText(Ids.adminDnsRecordType, record.recordType)
                    .font(.caption)
            }
            HStack(alignment: .top) {
                Text(L.admin.dns.fieldValue).font(.caption2).foregroundStyle(.secondary)
                automationText(Ids.adminDnsRecordValue, record.expected)
                    .font(.caption.monospaced()).textSelection(.enabled)
            }
            HStack {
                automationText(Ids.adminDnsRecordStatus, verdictText(record.verdict))
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(verdictColor(record.verdict))
                Spacer()
                // The shared CopyButton, so the `copied` attribute reports what
                // this row put on the clipboard.
                CopyButton(Ids.adminDnsRecordCopyButton, text: record.expected, title: L.admin.dns.copy)
            }
            // Reverse DNS is set at the admin's server/VPS provider, never
            // zone-published (dns-management.md § Records covered) — the one
            // record type that needs this advisory (rule-A approved 2026-08-15).
            if record.recordType == "PTR" {
                automationText(Ids.adminDnsRecordProviderNote, L.admin.dns.ptrProviderNote)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(8)
        .background(Color.secondary.opacity(0.06))
        .clipShape(RoundedRectangle(cornerRadius: 6))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(Ids.adminDnsRecord)
        // Per-row presence entry so the flat in-process registry can `count`
        // `admin-dns-record` rows (the test reads records by index).
        .automationValue(Ids.adminDnsRecord, text: { record.name })
    }

    // The verdict word is the shared `dns_verdict_label`; apple only crosses the
    // stringly serde boundary (verdict status -> its variant name) and hands over
    // what public DNS actually served, so a `Mismatch` reads "found 1.2.3.4"
    // instead of dead-ending. windows/android carry the identical leg.
    private func verdictText(_ v: RecordVerdict?) -> String {
        let serde: String
        switch v?.status {
        case .ok: serde = "Ok"
        case .missing: serde = "Missing"
        case .mismatch: serde = "Mismatch"
        case .checking, .none: serde = "Checking"
        }
        return renderLocalizedText(
            FaunaFFISwift.dnsVerdictLabel(status: serde, observed: v?.observed ?? [])
        )
    }
    private func verdictColor(_ v: RecordVerdict?) -> Color {
        switch v?.status {
        case .ok: .green
        case .missing, .mismatch: .red
        case .checking, .none: .secondary
        }
    }

    // MARK: - Removed domains + credentials

    @ViewBuilder
    private var removedDomainsSection: some View {
        if !vm.removedDomains.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text(L.admin.dns.removedTitle).font(.headline)
                Text(L.admin.dns.removedDesc).font(.caption).foregroundStyle(.secondary)
                ForEach(vm.removedDomains, id: \.domain) { d in
                    HStack {
                        automationText(Ids.adminDnsRemovedDomainName, d.domain)
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button(L.admin.dns.restore) {
                            Task { await vm.restoreDomain(d.domain) }
                        }
                        .controlSize(.small)
                        .disabled(vm.isBusy)
                        .accessibilityIdentifier(Ids.adminDnsRemovedDomainRestoreButton)
                        .automationActivate(
                            Ids.adminDnsRemovedDomainRestoreButton,
                            isEnabled: { !vm.isBusy }
                        ) {
                            Task { await vm.restoreDomain(d.domain) }
                        }
                        .faunaGate("fauna.bridges.restore_local_domain")
                    }
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier(Ids.adminDnsRemovedDomain)
                }
            }
        }
    }

    @ViewBuilder
    private var credentialsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(L.admin.dns.credentialsTitle).font(.headline)
            if vm.credentials.isEmpty {
                Text(L.admin.dns.credentialsEmpty)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier(Ids.adminDnsCredentialsList)
                    // Presence entry so the in-process `is_visible` check finds the
                    // section even when it holds no credential rows yet.
                    .automationValue(Ids.adminDnsCredentialsList, text: { "" })
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(vm.credentials.enumerated()), id: \.offset) { idx, cred in
                        credentialItem(index: UInt32(idx), cred: cred)
                    }
                }
                .accessibilityIdentifier(Ids.adminDnsCredentialsList)
                .automationValue(Ids.adminDnsCredentialsList, text: { "" })
            }
            addCredentialForm
        }
    }

    @ViewBuilder
    private var addCredentialForm: some View {
        if showAddCredential {
            VStack(alignment: .leading, spacing: 8) {
                ProviderButtonRow(
                    providers: Self.dnsProviders,
                    selectedId: selectedProvider,
                    kind: "admin-dns-add-credential",
                    isEnabled: { _ in !vm.isBusy },
                    onSelect: { pid in
                        selectedProvider = pid
                        credValues = [:]
                    }
                )
                if let provider = Self.dnsProviders.first(where: { $0.id == selectedProvider }) {
                    credentialFields(provider)
                }
                HStack {
                    Button(L.admin.dns.addCredentialSubmit) { submitAddCredential() }
                        .disabled(vm.isBusy)
                        .accessibilityIdentifier(Ids.adminDnsAddCredentialSubmitButton)
                        .automationActivate(
                            Ids.adminDnsAddCredentialSubmitButton,
                            isEnabled: { !vm.isBusy }
                        ) { submitAddCredential() }
                        .faunaPossible(credentialDraftAnswer)
                    Button(L.common.cancel) { resetAddCredential() }
                        .accessibilityIdentifier(Ids.adminDnsAddCredentialCancelButton)
                        .automationActivate(Ids.adminDnsAddCredentialCancelButton) {
                            resetAddCredential()
                        }
                }
                FaunaPossibilityReason(credentialDraftAnswer)
            }
        } else {
            Button(L.admin.dns.addCredential) { showAddCredential = true }
                .accessibilityIdentifier(Ids.adminDnsAddCredentialButton)
                .automationActivate(Ids.adminDnsAddCredentialButton) {
                    showAddCredential = true
                }
        }
    }

    /// The selected provider's DNS credential fields (each id'd by its bare
    /// `field.id`, matching linux `rebuild_credential_fields`).
    private func credentialFields(_ provider: ProviderMeta) -> some View {
        let fields = provider.fields.filter { $0.kinds.contains(.dns) }
        return VStack(alignment: .leading, spacing: 6) {
            ForEach(fields, id: \.id) { field in
                LabeledContent(L.lookup(field.labelKey)) {
                    if field.type == .secret {
                        SecureField("", text: credBinding(field.id))
                            .accessibilityIdentifier(field.id)
                            .automationField(field.id, text: credBinding(field.id))
                    } else {
                        TextField("", text: credBinding(field.id))
                            .accessibilityIdentifier(field.id)
                            .automationField(field.id, text: credBinding(field.id))
                    }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(Ids.adminDnsAddCredentialForm)
    }

    private func credBinding(_ id: String) -> Binding<String> {
        Binding(get: { credValues[id] ?? "" }, set: { credValues[id] = $0 })
    }

    /// The shared draft answer: a provider picked and every one of its DNS
    /// fields typed (`credential_draft_possibility`).
    private var credentialDraftAnswer: Possibility {
        let provider = Self.dnsProviders.first(where: { $0.id == selectedProvider })
        let values = (provider?.fields ?? [])
            .filter { $0.kinds.contains(.dns) }
            .map { credValues[$0.id] ?? "" }
        return dnsCredentialDraftPossibility(providerPicked: provider != nil, values: values)
    }

    /// Refuses with the draft's reason first. The write-only form, and the
    /// secrets typed into it, stay until the provider verified the credential
    /// and it is sealed; a rejection leaves it open to correct.
    private func submitAddCredential() {
        guard !vm.refused(credentialDraftAnswer),
              let provider = Self.dnsProviders.first(where: { $0.id == selectedProvider }) else { return }
        let fields = provider.fields
            .filter { $0.kinds.contains(.dns) }
            .map { DnsCredentialField(id: $0.id, value: credValues[$0.id] ?? "") }
        let label = L.lookup(provider.displayNameKey)
        Task {
            if await vm.putCredentials(providerId: provider.id, fields: fields, label: label) {
                resetAddCredential()
            }
        }
    }

    private func resetAddCredential() {
        showAddCredential = false
        selectedProvider = nil
        credValues = [:]
    }

    private static let dnsProviders: [ProviderMeta] = PROVIDERS.filter { $0.capabilities.contains(.dns) }

    private func credentialItem(index: UInt32, cred: CredentialSummary) -> some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                automationText(
                    Ids.adminDnsCredentialItemProvider,
                    cred.label.isEmpty ? cred.providerId : cred.label
                )
                .font(.body)
                automationText(
                    Ids.adminDnsCredentialItemZones,
                    cred.zones.isEmpty ? L.admin.dns.credentialZones
                                       : cred.zones.joined(separator: ", ")
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }
            Spacer()
            Button(L.admin.dns.remove, role: .destructive) {
                Task { await vm.clearCredentials(index: index) }
            }
            .controlSize(.small)
            .disabled(vm.isBusy)
            .accessibilityIdentifier(Ids.adminDnsCredentialItemClearButton)
            .automationActivate(
                Ids.adminDnsCredentialItemClearButton,
                isEnabled: { !vm.isBusy }
            ) {
                Task { await vm.clearCredentials(index: index) }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(Ids.adminDnsCredentialItem)
        // Per-row presence entry so the flat registry can `count` credential rows.
        .automationValue(Ids.adminDnsCredentialItem, text: { cred.label.isEmpty ? cred.providerId : cred.label })
    }

    // MARK: - Helpers

    private func formatDate(_ unix: Int64) -> String {
        ValueFormat.absoluteDate(epochMs: unix * 1000)
    }
}

private extension String {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
}
#endif // !FAUNA_KIDS
