import SwiftUI
import FaunaFFISwift

/// Stage 4d: choose providers (`docs/goal/behavior/onboarding-provisioning.md`
/// § 3d) — one page between the handle check and `nest_provisioning`, in place
/// of `dns_config` → `vps_config` on the set-up path.
///
/// **The table** (§ 3d *The table*, fourth round): rows are the providers plus
/// the manual row, columns the goals (Domain / DNS / Server), each cell one
/// radio `provider-cell[<provider-id>|manual][domain|dns|vps]` and a column's
/// radios one group. The row's name is a label and beside it one button
/// `provider-row[<provider-id>]` — *Connect* (opens the provider's dialog) or,
/// on a connected provider, *Disconnect* — and, on a connected registrar whose
/// dialog still holds something of the person's, `provider-contact-button[<id>]`.
/// Under the table one line per goal (`provider-goal-row[domain|dns|vps]`), the
/// status line and Back / Continue. The dialog is a sheet over the page, its
/// status line and buttons pinned under the scrolling form, and a successful
/// Connect closes it by itself. A table wider than the window scrolls sideways
/// inside its own container, never the page (`ui/README.md` § Floors).
///
/// **Every rule is the machine's** (§ 3d *Where logic lives*): the columns
/// (`providerTableGoals()`), whether a cell holds a radio (`providerCellShown`),
/// whether it is selected (`providerCellSelected`), whether it can be pressed
/// and why not (`providerCellPossibility`), the press itself
/// (`pickProviderCell` — on the Domain column it also carries the buy choice),
/// what each provider says in words (`ProviderRow.tableReasons`), a dialog's
/// fields (`visibleProviderFields`), Connect (`connectProviderPossibility`), the
/// registrar note / contact form, and why Continue is dead
/// (`providersContinuePossibility()`). The view keeps two pieces of state, both
/// presentation: which dialog is open (and whether it was opened on an
/// unconnected provider, the only kind that closes itself on Connect), and the
/// typed credentials it paints (the machine stores them as secrets and hands
/// nothing back — tui's `inputs` buffer; every keystroke is still pushed
/// through `setProviderCred`).
///
/// Shared by macOS and iOS (priority #2). Reference: the linux table, the lead
/// app for this page by the owner's word (2026-11-22).
public struct ProviderChoiceView: View {
    @Bindable var vm: OnboardingVM
    /// The open dialog's provider id — presentation only, like tui's
    /// `Wizard::provider_dialog`.
    @State private var openDialog: String?
    /// Whether the open dialog was opened on a provider that was not connected
    /// (its *Connect*), as against reopened on a connected one (*Contact
    /// details*): only the first closes by itself once the connect succeeds.
    @State private var openedUnconnected = false
    /// Typed credentials, keyed `"<provider>/<field>"`, for paint only.
    @State private var typed: [String: String] = [:]

    /// The manual row's key in `provider-cell[manual][...]`.
    static let manual = "manual"

    public init(vm: OnboardingVM) {
        self.vm = vm
    }

    public var body: some View {
        // The tracked read: `errorMessage` reads the VM's observation tick, so
        // every machine change (a connect landing, a cover moving) re-renders
        // this body and its untracked `vm.machine.<getter>()` reads.
        let error = vm.errorMessage
        let m = vm.machine
        let goals = m.goalRows()
        let rows = m.providerRows()
        // Nested args: `status_contact_missing`'s `{provider}` is the
        // registrar's display-name key (onboarding-provisioning.md § 3d).
        let continuePossible = m.providersContinuePossibility().resolvingNestedArgs()
        // The open dialog's provider, connected now — a successful Connect
        // closes the sheet by itself (§ 3d *The table*, point 7).
        let openConnected = openDialog.map { id in
            rows.first { $0.providerId == id }?.connected ?? false
        } ?? false

        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                automationText(Ids.pageHeading, L.onboarding.providerChoice.title)
                    .font(.title2)
                Text(L.onboarding.providerChoice.description)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                if let error {
                    ErrorBanner(message: error)
                }

                if m.shouldShowNoProviderMessage() {
                    automationText(
                        Ids.dnsNoProviderMessage,
                        L.onboarding.dnsConfig.noProviderCarriesTld(
                            tld: handleTld(handle: vm.machine.currentHandle()) ?? ""))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }

                providerTable(rows)

                goalSummary(goals)

                automationText(
                    Ids.providerChoiceStatusText,
                    continuePossible.reasonText ?? "")
                    .font(.callout)
                    .foregroundStyle(.secondary)

                HStack {
                    Button(L.common.back) { goBack() }
                        .accessibilityIdentifier(Ids.providerChoiceBackButton)
                        .automationActivate(Ids.providerChoiceBackButton) { goBack() }
                    Spacer()
                    Button(L.common.continue) { continueFromProviders() }
                        .keyboardShortcut(.defaultAction)
                        .accessibilityIdentifier(Ids.providerChoiceContinueButton)
                        .automationActivate(Ids.providerChoiceContinueButton) {
                            continueFromProviders()
                        }
                        // Enabled is the machine's answer (`ui/README.md`
                        // § Offer only what is possible, rule 6).
                        .faunaPossible(continuePossible)
                }
            }
            .padding()
        }
        .onChange(of: openConnected) { _, connected in
            if connected && openedUnconnected { openDialog = nil }
        }
        .sheet(isPresented: Binding(
            get: { openDialog != nil },
            set: { if !$0 { openDialog = nil } }
        )) {
            if let pid = openDialog {
                dialogSheet(pid)
            }
        }
    }

    private func goBack() {
        openDialog = nil
        vm.machine.back()
    }

    private func continueFromProviders() {
        openDialog = nil
        vm.machine.surface { try $0.continueFromProviders() }
    }

    // ── The table ──────────────────────────────────────────────────────────

    /// A cell's width: wide enough for the column heading, narrow enough that
    /// the table scrolls sideways rather than the page on a phone.
    private static let cellWidth: CGFloat = 64

    @ViewBuilder
    private func providerTable(_ rows: [FaunaFFISwift.ProviderRow]) -> some View {
        let columns = vm.machine.providerTableGoals()
        ScrollView(.horizontal, showsIndicators: true) {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 6) {
                GridRow {
                    Color.clear.frame(width: 0, height: 0)
                    Color.clear.frame(width: 0, height: 0)
                    ForEach(columns, id: \.self) { goal in
                        Text(Self.columnTitle(goal))
                            .font(.headline)
                            .frame(width: Self.cellWidth, alignment: .leading)
                            .help(goalName(goal))
                    }
                }
                Divider().gridCellColumns(2 + columns.count)
                ForEach(rows, id: \.providerId) { row in
                    providerRow(row, columns: columns)
                }
            }
            .padding(.vertical, 4)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(Ids.providerRow)
        .automationValue(Ids.providerRow, text: { L.onboarding.providerChoice.providersHeading })
    }

    @ViewBuilder
    private func providerRow(_ row: FaunaFFISwift.ProviderRow, columns: [ProviderGoal]) -> some View {
        let pid = row.providerId
        let manual = pid == Self.manual
        GridRow {
            Text(Self.providerName(pid))
                .help(manual ? L.onboarding.providerChoice.manualRowHelp : "")
                .gridColumnAlignment(.leading)
            // The row's one button (none on the manual row), and beside it the
            // *Contact details* button where the connected registrar's dialog
            // still holds something of the person's.
            HStack(spacing: 6) {
                if !manual {
                    rowButton(row)
                    if row.connected && hasContactSomething(pid) {
                        contactButton(pid)
                    }
                }
            }
            .frame(minWidth: manual ? 0 : 130, alignment: .leading)
            ForEach(columns, id: \.self) { goal in
                cell(pid, goal)
            }
        }
        // What a row says in words that its cells do not: the account-based and
        // delegation reasons (§ 3d point 8), and a held credential.
        let reasons = row.tableReasons.map(renderLocalizedTextNested).joined(separator: " ")
        if row.held || !reasons.isEmpty {
            GridRow {
                VStack(alignment: .leading, spacing: 2) {
                    if row.held {
                        Text(L.onboarding.providerChoice.heldCredential)
                    }
                    if !reasons.isEmpty {
                        Text(reasons)
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: 360, alignment: .leading)
                .gridCellColumns(2 + columns.count)
            }
        }
    }

    /// The row's button: *Connect* opens the provider's dialog, *Disconnect*
    /// on a connected provider disconnects (§ 3d point 5).
    @ViewBuilder
    private func rowButton(_ row: FaunaFFISwift.ProviderRow) -> some View {
        let pid = row.providerId
        let id = "\(Ids.providerRow)[\(pid)]"
        let label = row.connecting
            ? L.onboarding.providerChoice.stateConnecting
            : row.connected
                ? L.onboarding.providerChoice.disconnect
                : L.onboarding.providerChoice.connect
        let tap = {
            if row.connected {
                vm.machine.disconnectProvider(providerId: pid)
            } else {
                openedUnconnected = true
                openDialog = pid
            }
        }
        Button(label, action: tap)
            .buttonStyle(.bordered)
            .disabled(row.connecting)
            .accessibilityIdentifier(id)
            .automationActivate(
                id,
                isEnabled: { !row.connecting },
                text: { label },
                attributes: { ["state": row.connected ? "connected" : "available"] },
                perform: tap
            )
            .id("\(id):\(label)")
    }

    @ViewBuilder
    private func contactButton(_ pid: String) -> some View {
        let id = "provider-contact-button[\(pid)]"
        let tap = {
            openedUnconnected = false
            openDialog = pid
        }
        Button(L.onboarding.providerChoice.contactDetails, action: tap)
            .buttonStyle(.bordered)
            .accessibilityIdentifier(id)
            .automationActivate(id, perform: tap)
    }

    /// Whether a connected registrar's dialog still holds the contact form or
    /// the registrar's note — the machine's answers, never a rule here.
    private func hasContactSomething(_ pid: String) -> Bool {
        vm.machine.providerShowsContactForm(providerId: pid)
            || vm.machine.providerRegistrarNotesKey(providerId: pid) != nil
    }

    /// One cell: a radio where the machine says the row's provider has one,
    /// empty space where it does not (the absent radio says the provider
    /// cannot do it).
    @ViewBuilder
    private func cell(_ pid: String, _ goal: ProviderGoal) -> some View {
        let m = vm.machine
        if m.providerCellShown(providerId: pid, goal: goal) {
            let selected = m.providerCellSelected(providerId: pid, goal: goal)
            let answer = m.providerCellPossibility(providerId: pid, goal: goal)
                .resolvingNestedArgs()
            let id = "provider-cell[\(pid)][\(Self.goalKey(goal))]"
            let press = {
                // The machine asks the same answer the paint did; a refusal
                // reaches `error-message` (rule 7).
                _ = vm.machine.surface { try $0.pickProviderCell(providerId: pid, goal: goal) }
            }
            Button(action: press) {
                Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                    .imageScale(.large)
                    .frame(width: Self.cellWidth, alignment: .leading)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(Self.providerName(pid)), \(Self.columnTitle(goal))")
            .accessibilityAddTraits(selected ? .isSelected : [])
            .accessibilityIdentifier(id)
            .automationActivate(
                id,
                value: { selected ? "on" : "off" },
                attributes: { ["checked": selected ? "true" : "false"] },
                perform: press
            )
            .faunaPossible(answer)
            .id("\(id):\(selected)")
        } else {
            Color.clear.frame(width: Self.cellWidth, height: 1)
        }
    }

    // ── The summary ────────────────────────────────────────────────────────

    /// One line per goal under the table: the column and its cover, lit when
    /// covered. Registration left to the person (the manual row's radio) is a
    /// covered goal too: nothing is bought.
    @ViewBuilder
    private func goalSummary(_ goals: [GoalRow]) -> some View {
        let m = vm.machine
        VStack(alignment: .leading, spacing: 6) {
            ForEach(m.providerTableGoals(), id: \.self) { goal in
                let g = Self.goalKey(goal)
                let id = "\(Ids.providerGoalRow)[\(g)]"
                let row = goals.first { $0.goal == goal }
                let cover: GoalCover? = row?.cover
                    ?? (m.providerCellSelected(providerId: Self.manual, goal: goal) ? .manual : nil)
                let text = "\(Self.columnTitle(goal)): \(summaryCell(row, cover))"
                Text(text)
                    .foregroundStyle(cover == nil ? Color.secondary : Color.green)
                    .accessibilityIdentifier(id)
                    .automationValue(id, text: { text }, attributes: {
                        var attrs = ["state": cover == nil ? "open" : "covered"]
                        if let c = cover { attrs["provider"] = Self.coverKey(c) }
                        return attrs
                    })
                    .help(goalName(goal))
                    // A goal line changes text and attributes in place as
                    // covers move; key the identity on both so the registration
                    // is re-read.
                    .id("\(id):\(text):\(cover.map(Self.coverKey) ?? "")")
            }
            // DNS covered at a provider whose zone the domain does not point at
            // yet (§ 3d, *A zone the domain does not point at*).
            if let note = goals.compactMap({ $0.note }).first {
                Text(renderLocalizedTextNested(note))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(Ids.providerGoalRow)
        .automationValue(Ids.providerGoalRow, text: { "" })
    }

    /// A goal's summary text: the covering provider and, on registration, the
    /// registrar's price after it; *Open* while nobody covers it.
    private func summaryCell(_ row: GoalRow?, _ cover: GoalCover?) -> String {
        guard let cover else { return L.onboarding.providerChoice.goalCellOpen }
        var text = Self.providerName(Self.coverKey(cover))
        if let row, let price = row.priceCents {
            let cur = row.currency ?? "USD"
            let first = formatPrice(cents: price, currency: cur)
            let priced = row.renewalCents.map {
                L.onboarding.providerChoice.goalPrice(
                    price: first, renewal: formatPrice(cents: $0, currency: cur))
            } ?? L.onboarding.providerChoice.goalPriceFirstYear(price: first)
            text += " · \(priced)"
        }
        return text
    }

    /// The goal in full, a column heading's and a summary line's tooltip.
    private func goalName(_ goal: ProviderGoal) -> String {
        let d = vm.machine.providerGoalDomain()
        switch goal {
        case .domain: return L.onboarding.providerChoice.goalDomain(domain: d)
        case .dns: return L.onboarding.providerChoice.goalDns(domain: d)
        case .vps: return L.onboarding.providerChoice.goalVps
        }
    }

    // ── The dialog ─────────────────────────────────────────────────────────

    /// The sign-in pop-up, a sheet over the page: the provider's own content
    /// scrolls, its status line and its buttons are pinned under it —
    /// *Cancel* (*Close* once connected) and *Connect* on one row.
    @ViewBuilder
    private func dialogSheet(_ pid: String) -> some View {
        let m = vm.machine
        if let row = m.providerRows().first(where: { $0.providerId == pid }) {
            VStack(spacing: 0) {
                ScrollView {
                    dialogContent(row)
                        .padding()
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                Divider()
                dialogFooter(row)
                    .padding()
            }
            #if os(macOS)
            .frame(minWidth: 440, minHeight: 360)
            #endif
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(Ids.providerDialog)
            .automationValue(Ids.providerDialog, text: { Self.providerName(pid) })
        }
    }

    @ViewBuilder
    private func dialogContent(_ row: FaunaFFISwift.ProviderRow) -> some View {
        let pid = row.providerId
        let m = vm.machine
        VStack(alignment: .leading, spacing: 8) {
            Text(Self.providerName(pid)).font(.headline)
            if let p = PROVIDERS.first(where: { $0.id == pid }) {
                if let url = URL(string: p.signupUrl) {
                    Link(p.signupUrl, destination: url)
                        .accessibilityIdentifier(Ids.providerDialogLink)
                        .automationValue(Ids.providerDialogLink, text: { p.signupUrl })
                    Button(L.onboarding.dnsConfig.openInBrowser) { OpenURL.open(url) }
                        .accessibilityIdentifier(Ids.providerDialogOpenBrowserButton)
                        .automationActivate(Ids.providerDialogOpenBrowserButton) { OpenURL.open(url) }
                }
                automationText(Ids.providerDialogHelpText, L.lookup(p.helpKey))
                    .fixedSize(horizontal: false, vertical: true)
                if let notes = m.providerRegistrarNotesKey(providerId: pid) {
                    DnsRegistrarNotes(notesKey: notes)
                }

                CredentialsForm(
                    fields: m.visibleProviderFields(providerId: pid),
                    kind: "provider",
                    getCred: { typed["\(pid)/\($0)"] ?? "" },
                    setCred: { field, value in
                        typed["\(pid)/\(field)"] = value
                        vm.machine.setProviderCred(providerId: pid, fieldId: field, value: value)
                    },
                    hostedAuthPossibility: { vm.machine.providerHostedAuthPossibility(providerId: pid, fieldId: $0) },
                    hostedAuthState: { vm.machine.providerHostedAuthState(providerId: pid, fieldId: $0) },
                    hostedAuthBegin: { try? await vm.machine.providerHostedAuthBegin(providerId: pid, fieldId: $0) },
                    hostedAuthWait: { _ = try? await vm.machine.providerHostedAuthWait(providerId: pid, fieldId: $0) }
                )

                // The WHOIS contact form of a registrar that requires one.
                if m.providerShowsContactForm(providerId: pid) {
                    DnsContactForm(
                        contact: m.providerContact(providerId: pid),
                        onSet: { vm.machine.setProviderContact(providerId: pid, contact: $0) }
                    )
                }
            }
        }
    }

    @ViewBuilder
    private func dialogFooter(_ row: FaunaFFISwift.ProviderRow) -> some View {
        let pid = row.providerId
        let status = row.connecting
            ? L.onboarding.providerChoice.dialogConnecting
            : row.error ?? (row.connected ? L.onboarding.providerChoice.dialogConnected : "")
        VStack(alignment: .leading, spacing: 8) {
            automationText(Ids.providerDialogStatusText, status)
                .font(.callout)
                .foregroundStyle(row.error == nil ? Color.secondary : Color.red)
            HStack {
                Spacer()
                Button(row.connected ? L.onboarding.providerChoice.close : L.common.cancel) {
                    openDialog = nil
                }
                .accessibilityIdentifier(Ids.providerDialogCloseButton)
                .automationActivate(Ids.providerDialogCloseButton) { openDialog = nil }
                // The row's own button disconnects (§ 3d point 5), so a
                // connected provider's dialog has no Connect.
                if !row.connected {
                    // The shared answer names the field left empty or the check
                    // on its way (`ui/README.md` § Offer only what is possible,
                    // rules 2 and 6).
                    let connectAnswer = vm.machine.connectProviderPossibility(providerId: pid)
                    Button(L.onboarding.providerChoice.connect) { connect(pid) }
                        .buttonStyle(.borderedProminent)
                        .accessibilityIdentifier(Ids.providerConnectButton)
                        .automationActivate(Ids.providerConnectButton) { connect(pid) }
                        .faunaPossible(connectAnswer)
                }
            }
            if !row.connected {
                FaunaPossibilityReason(vm.machine.connectProviderPossibility(providerId: pid))
            }
        }
    }

    private func connect(_ pid: String) {
        Task { try? await vm.machine.connectProvider(providerId: pid) }
    }

    // ── Labels ─────────────────────────────────────────────────────────────

    static func goalKey(_ goal: ProviderGoal) -> String {
        switch goal {
        case .domain: return "domain"
        case .dns: return "dns"
        case .vps: return "vps"
        }
    }

    static func coverKey(_ cover: GoalCover) -> String {
        switch cover {
        case .provider(let providerId): return providerId
        case .manual: return manual
        }
    }

    /// A column's heading.
    static func columnTitle(_ goal: ProviderGoal) -> String {
        switch goal {
        case .domain: return L.onboarding.providerChoice.columnDomain
        case .dns: return L.onboarding.providerChoice.columnDns
        case .vps: return L.onboarding.providerChoice.columnVps
        }
    }

    /// A provider's display name, or the id for one the registry does not know.
    static func providerName(_ id: String) -> String {
        if id == manual { return L.onboarding.providerChoice.manualProvider }
        return PROVIDERS.first { $0.id == id }.map { L.lookup($0.displayNameKey) } ?? id
    }
}
