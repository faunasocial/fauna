// Excised from the Fauna Kids build — a whole plane the kids flavor compiles
// out (family-safety.md § The account age band, the kids-app bullet, item (4)).
#if !FAUNA_KIDS
import SwiftUI

/// The user-facing **mail-export** wizard page (`docs/goal/behavior/mail-export.md`),
/// shared by macOS + iOS (one FaunaKit view, thin per-target call sites).
/// A dumb renderer of `MailExportSnapshot` + dispatcher of
/// `MailExportAction` over the shared `MailExportMachine` (via `MailExportVM`); the
/// five-step FSM (Format → Scope → Confirm → Progress → Done) lives in the shared
/// machine, not here. Element IDs match `tests/e2e-unified/ui.yaml` `mail-export` /
/// `mail-export-mailbox-progress-list` exactly. Reference implementation: linux
/// `apps/fauna-linux/src/settings/mail_export.rs`.
///
/// **This page drives the export** (`MailExportVM`'s doc): Start spawns the
/// shared drive loop, Progress repaints on a tick, and Download writes the
/// recovered archive — the Done summary names where it went, and on iOS the
/// finished file is offered through the share sheet (an app-owned directory is
/// the save target there, `APIClient.mailExportSaveDir`). Only the active step's
/// section is shown, which is exactly what makes the SHARED `wizard-next-button` /
/// `wizard-back-button` unambiguous although each is painted on two steps
/// (Format+Scope carry a Next, Scope+Confirm a Back): the `switch step` below puts
/// exactly one of the two in the view tree at a time, the same answer tui, linux,
/// android and web give for these ids. The durable commit stays the separately
/// tagged `mail-export-start-button`.
public struct MailExportView: View {
    @Environment(FaunaClient.self) private var client: FaunaClient?
    @State private var vm = MailExportVM()
    @State private var cancelArmed = false

    /// Synchronous echo of a mailbox toggle, by mailbox name — read in preference
    /// to the snapshot so a driver's immediate `state` read-back is never stale
    /// (reading the last-rendered snapshot reports the PREVIOUS selection: early
    /// would be tolerable, wrong is not). Safe by construction: `ToggleMailbox` is
    /// a pure client action in the shared machine (`fauna-client-mail-settings`'s
    /// `apply_client_action`), so the echo can never disagree with the outcome.
    /// `MailImportView` keeps its own copy of this state (each `@State` is
    /// per-View), but the toggle/read logic itself is shared —
    /// `toggleMailboxPending`/`isMailboxSelected` (`MailboxToggleSelection.swift`).
    @State private var pendingSelection: [String: Bool] = [:]

    public init() {}

    private var step: ExportStep { vm.snapshot?.step ?? .format }

    public var body: some View {
        // Eager `ScrollView { VStack { GroupBox } }`, NOT a lazy `Form` (rule 6 —
        // apple-e2e-automation.md § Registration rules): the scope step's
        // mailbox-toggle list and the progress step's mailbox-progress rows can
        // both grow past one screenful, and an iOS `Form` never registers a row
        // below the fold. Mirrors the `GroupBox { VStack }` idiom every
        // `Admin*View`/`MailSettingsView` uses.
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(L.mailExport.description)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                switch step {
                case .format: formatSection
                case .scope: scopeSection
                case .confirm: confirmSection
                case .progress: progressSection
                case .done: doneSection
                }
                if let error = vm.errorMessage {
                    ErrorBanner(message: error)
                }
            }
            .padding()
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .pageTitle(L.mailExport.title)
        .task {
            guard let client else { return }
            await vm.configure(api: client.api) { client.sessionMaterial?.handle ?? "" }
        }
        .onMailExportChanged { await vm.dispatch(.refresh) }
        .onDisappear { vm.reset() }
    }

    // MARK: - Step 1 — Format

    private var formatSection: some View {
        groupedSection(title: L.mailExport.formatTitle) {
            Picker(L.mailExport.formatTitle, selection: Binding(
                get: { vm.snapshot?.format ?? .mbox },
                set: { fmt in Task { await vm.dispatch(.selectFormat(format: fmt)) } }
            )) {
                Text(L.mailExport.formatMbox).tag(ExportFormat.mbox)
                Text(L.mailExport.formatMaildir).tag(ExportFormat.maildirPlus)
                Text(L.mailExport.formatEml).tag(ExportFormat.emlZip)
            }
            .accessibilityIdentifier(Ids.mailExportFormatPicker)
            .automationSelect(
                Ids.mailExportFormatPicker,
                value: { renderLocalizedText(exportFormatLabel(format: vm.snapshot?.format ?? .mbox)) },
                options: { Self.exportFormats.map { renderLocalizedText(exportFormatLabel(format: $0)) } },
                set: { label in
                    if let fmt = Self.exportFormats.first(where: {
                        renderLocalizedText(exportFormatLabel(format: $0)) == label
                    }) {
                        Task { await vm.dispatch(.selectFormat(format: fmt)) }
                    }
                })
            nextButton
        }
    }

    // MARK: - Step 2 — Scope

    private var scopeSection: some View {
        Group {
            groupedSection(title: L.mailExport.scopeMailboxesLabel) {
                let mailboxes = vm.snapshot?.mailboxes ?? []
                if mailboxes.isEmpty {
                    Text(L.mailExport.scopeMailboxesEmpty).foregroundStyle(.secondary)
                } else {
                    ForEach(Array(mailboxes.enumerated()), id: \.element.name) { _, mb in
                        // The row's own id is indexed (convention 1) and addressed by
                        // FLAT position: `actions/mail_export.py` finds a mailbox by
                        // reading `get_text(id, index=i)` and its selection by
                        // `get_attr(id, "state", index=…)`, with no `scope=`. So `text`
                        // must be the mailbox NAME — `/element/text` answers
                        // `text ?? value`, so a value-only entry would report "on"/"off"
                        // as the row's text and no name could ever match — and `value`
                        // carries the on/off contract. Both faces go on ONE entry: a
                        // second registration of the same id splits click and read
                        // across two index slots. No `.automationScope` — that is the
                        // container idiom (apple-e2e-automation.md rule 5) and this leaf
                        // has no child ids to scope.
                        Toggle(mb.name, isOn: Binding(
                            get: { isSelected(mb) },
                            set: { _ in toggleMailbox(mb.name) }
                        ))
                        .accessibilityIdentifier(Ids.mailExportScopeMailboxItem)
                        .automationActivate(
                            Ids.mailExportScopeMailboxItem,
                            text: { mb.name },
                            value: { isSelected(mb) ? "on" : "off" },
                            perform: { toggleMailbox(mb.name) })
                    }
                }
            }
            .accessibilityIdentifier(Ids.mailExportScopeMailboxes)
            // A container's `.accessibilityIdentifier` alone does not register it in
            // the in-process registry — `is_visible`/`wait_for` read the registry, not
            // the AX tree — and `.contain` keeps the child row ids queryable.
            .accessibilityElement(children: .contain)
            .automationValue(Ids.mailExportScopeMailboxes, text: {
                L.mailExport.scopeMailboxesLabel
            })

            groupedSection(title: L.mailExport.scopeTitle) {
                let dateFromBinding = Binding<String>(
                    get: { vm.snapshot?.dateFrom ?? "" },
                    set: { v in Task { await vm.dispatch(.setDateFrom(value: v)) } }
                )
                TextField(L.mailExport.scopeDateFromPlaceholder, text: dateFromBinding)
                    .accessibilityIdentifier(Ids.mailExportScopeDateFrom)
                    .automationField(Ids.mailExportScopeDateFrom, text: dateFromBinding)
                let dateToBinding = Binding<String>(
                    get: { vm.snapshot?.dateTo ?? "" },
                    set: { v in Task { await vm.dispatch(.setDateTo(value: v)) } }
                )
                TextField(L.mailExport.scopeDateToPlaceholder, text: dateToBinding)
                    .accessibilityIdentifier(Ids.mailExportScopeDateTo)
                    .automationField(Ids.mailExportScopeDateTo, text: dateToBinding)
                Toggle(L.mailExport.scopeStripHeadersLabel, isOn: Binding(
                    get: { vm.snapshot?.stripHeaders ?? false },
                    set: { on in Task { await vm.dispatch(.setStripHeaders(on: on)) } }
                ))
                .accessibilityIdentifier(Ids.mailExportScopeStripHeadersToggle)
                .automationActivate(
                    Ids.mailExportScopeStripHeadersToggle,
                    value: { (vm.snapshot?.stripHeaders ?? false) ? "on" : "off" },
                    perform: {
                        let now = vm.snapshot?.stripHeaders ?? false
                        Task { await vm.dispatch(.setStripHeaders(on: !now)) }
                    })
                HStack {
                    backButton
                    nextButton
                }
                FaunaPossibilityReason(vm.nextAnswer)
            }
        }
    }

    // MARK: - Step 3 — Confirm

    private var confirmSection: some View {
        groupedSection(title: L.mailExport.confirmTitle) {
            let confirm = confirmText
            automationText(Ids.mailExportConfirmSummary, confirm.summary)
            if confirm.showsEstimateUnavailable {
                Text(L.mailExport.confirmEstimateUnavailable)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            HStack {
                backButton
                Button(L.mailExport.startButton) { Task { await vm.pressStart() } }
                    .accessibilityIdentifier(Ids.mailExportStartButton)
                    .settingsSearchTarget(Ids.mailExportStartButton)
                    .automationActivate(Ids.mailExportStartButton) {
                        Task { await vm.pressStart() }
                    }
                    // The durable commit — opens the export session row.
                    .faunaGate("fauna.bridges.start_export_session")
                    // Offered only while the scope can start (mail-export.md § Wizard
                    // steps); the reason rides the control and reads beside it.
                    .faunaPossible(vm.startAnswer)
            }
            FaunaPossibilityReason(vm.startAnswer)
        }
    }

    // MARK: - Shared wizard navigation

    /// The shared wizard Next, painted on Format (→ Scope) and Scope (→ Confirm).
    /// Only the active step's copy is ever in the view tree, so the two paint sites
    /// never put two `wizard-next-button` slots in the registry at once.
    private var nextButton: some View {
        Button(L.mailExport.next) { Task { await vm.pressNext() } }
            .accessibilityIdentifier(Ids.wizardNextButton)
            // Same dispatch the Button action runs. Env-gated no-op in production.
            .automationActivate(Ids.wizardNextButton) { Task { await vm.pressNext() } }
            // Blocked on Scope while no mailbox is selected or a date is malformed
            // or inverted (the shared answer over the typed dates).
            .faunaPossible(vm.nextAnswer)
    }

    /// The shared wizard Back, painted on Scope (→ Format) and Confirm (→ Scope).
    private var backButton: some View {
        Button(L.mailExport.back) { Task { await vm.dispatch(.back) } }
            .accessibilityIdentifier(Ids.wizardBackButton)
            .automationActivate(Ids.wizardBackButton) { Task { await vm.dispatch(.back) } }
    }

    // MARK: - Step 4 — Progress

    private var progressSection: some View {
        groupedSection(title: L.mailExport.progressTitle) {
            automationText(Ids.mailExportProgressSummary, progressSummary)
            automationProgressBar(Ids.mailExportProgressBar, fraction: progressFraction)
            // The run controls' shared answer decides: absent on a failed
            // export, whose one control is Dismiss.
            let runControls = vm.runControlAnswer
            if !runControls.isShown {
                Button(L.mailExport.dismissFailedButton) { Task { await vm.dispatch(.discard) } }
                    .accessibilityIdentifier(Ids.mailExportDiscardButton)
                    .automationActivate(
                        Ids.mailExportDiscardButton, text: { L.mailExport.dismissFailedButton }
                    ) {
                        Task { await vm.dispatch(.discard) }
                    }
                    .faunaGate("fauna.bridges.discard_export_blob")
            } else {
                HStack {
                    Button(L.mailExport.pauseButton) { Task { await vm.pressRunControl(.pause) } }
                        .accessibilityIdentifier(Ids.mailExportPauseButton)
                        .automationActivate(Ids.mailExportPauseButton) {
                            Task { await vm.pressRunControl(.pause) }
                        }
                        .faunaGate("fauna.bridges.pause_export_session")
                        .faunaPossible(runControls)
                    Button(L.mailExport.resumeButton) { Task { await vm.pressRunControl(.resume) } }
                        .accessibilityIdentifier(Ids.mailExportResumeButton)
                        .automationActivate(Ids.mailExportResumeButton) {
                            Task { await vm.pressRunControl(.resume) }
                        }
                        .faunaGate("fauna.bridges.resume_export_session")
                        .faunaPossible(runControls)
                    Button(cancelLabel, role: .destructive) { tapCancel() }
                        .accessibilityIdentifier(Ids.mailExportCancelButton)
                        .automationActivate(Ids.mailExportCancelButton, text: { cancelLabel }) { tapCancel() }
                        // Arm and confirm are the same control (two-click inline),
                        // so this is the control that issues Cancel.
                        .faunaGate("fauna.bridges.cancel_export_session")
                        .faunaPossible(runControls)
                }
            }
            automationText(Ids.mailExportErrorLog, (vm.snapshot?.errorLog ?? []).joined(separator: "\n"))
                .font(.caption.monospaced())
            mailboxProgressList
        }
    }

    /// The cancel button's label: `Cancel`, relabelled `Confirm?` once armed.
    /// Shared by the `Button` title and its `.automationActivate` `text:`.
    private var cancelLabel: String {
        cancelArmed ? L.common.confirmQ : L.mailExport.cancelButton
    }

    /// Two-click inline cancel arm-then-confirm (no modal), the same shape as
    /// `MailImportView.tapCancel`; the arm disarms itself after 4 s.
    private func tapCancel() {
        if refusePress(vm.runControlAnswer, errorMessage: &vm.errorMessage) { return }
        if cancelArmed {
            cancelArmed = false
            Task { await vm.pressRunControl(.cancel) }
        } else {
            cancelArmed = true
            Task {
                try? await Task.sleep(for: .seconds(4))
                cancelArmed = false
            }
        }
    }

    private var mailboxProgressList: some View {
        let rows = vm.snapshot?.mailboxProgress ?? []
        // The container is a real `VStack`, not a bare modifier on the
        // `ForEach`: a modifier applied to a `ForEach` lands on each ROW, so
        // the list id would register once per row — mirrors
        // `MailImportView.mailboxProgressList`'s own `VStack` wrap. No
        // `.automationScope` on the rows: the import twin's row-level ids
        // (matching this file's) are read by FLAT count/index in the action
        // layer (`actions/mail_export.py::mailbox_progress_count`), not by
        // scoped containment.
        return VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(rows.enumerated()), id: \.element.name) { _, mp in
                HStack {
                    automationText(Ids.mailExportMailboxProgressListItemName, mp.name)
                    Spacer()
                    automationText(Ids.mailExportMailboxProgressListItemProgress, "\(mp.exported)/\(mp.total)")
                        .font(.caption.monospaced())
                }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier(Ids.mailExportMailboxProgressListItem)
                .automationValue(Ids.mailExportMailboxProgressListItem, text: { mp.name })
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(Ids.mailExportMailboxProgressList)
        .automationValue(Ids.mailExportMailboxProgressList, text: {
            String((vm.snapshot?.mailboxProgress ?? []).count)
        })
    }

    // MARK: - Step 5 — Done

    private var doneSection: some View {
        groupedSection(title: L.mailExport.doneTitle) {
            automationText(Ids.mailExportDoneSummary, doneSummary)
            // The archive's bytes ride the bulk-binary carve-out, issuing no
            // wire kind of its own, so the offline half is the carve-out answer
            // (`mail-export.md` § Download flow; tui's
            // `mail_export_download_possibility`) — painted here, asked again
            // by the press.
            let carveOut = carveOutAnswer(client)
            Button(L.mailExport.downloadButton) { Task { await download() } }
                .accessibilityIdentifier(Ids.mailExportDownloadButton)
                .automationActivate(Ids.mailExportDownloadButton) {
                    Task { await download() }
                }
                .faunaPossible(carveOut)
            FaunaPossibilityReason(carveOut)
            automationText(Ids.mailExportDownloadUrl, vm.snapshot?.downloadUrl ?? "")
                .font(.caption.monospaced())
                .textSelection(.enabled)
            Button(L.mailExport.discardButton, role: .destructive) { Task { await vm.dispatch(.discard) } }
                .accessibilityIdentifier(Ids.mailExportDiscardButton)
                .automationActivate(Ids.mailExportDiscardButton) {
                    Task { await vm.dispatch(.discard) }
                }
                .faunaGate("fauna.bridges.discard_export_blob")
        }
    }

    private static let exportFormats: [ExportFormat] = [.mbox, .maildirPlus, .emlZip]

    /// § Download flow: the shared machine GETs, opens and writes the archive
    /// (a refused one leaves no file). On iOS the save target is app-owned, so a
    /// completed download is handed to the share sheet — the user's own
    /// destination, as the account data export does (`AccountSettingsView`).
    /// Under e2e the file stays in `FAUNA_E2E_DOWNLOAD_DIR` with no sheet.
    private func download() async {
        if refusePress(carveOutAnswer(client), errorMessage: &vm.errorMessage) { return }
        await vm.dispatch(.download)
        #if os(iOS)
        guard SnapshotFileSaver.e2eDownloadDir == nil, vm.errorMessage == nil,
              let path = vm.snapshot?.savedArchivePath, !path.isEmpty else { return }
        ShareSheet.present(items: [URL(fileURLWithPath: path)])
        #endif
    }

    // MARK: - Selection

    /// Toggle one mailbox. The local echo is written FIRST and synchronously — the
    /// driver reads this row's `state` back with no wait in between.
    private func toggleMailbox(_ name: String) {
        toggleMailboxPending(name, in: vm.snapshot?.mailboxes, pendingSelection: &pendingSelection)
        Task { await vm.dispatch(.toggleMailbox(mailbox: name)) }
    }

    private func isSelected(_ mb: MailboxOption) -> Bool {
        isMailboxSelected(mb, pendingSelection: pendingSelection)
    }

    // MARK: - Derived text

    private var confirmText: MailExportConfirmText {
        guard let snap = vm.snapshot else {
            return MailExportConfirmText(summary: "", showsEstimateUnavailable: false)
        }
        // Through the same echo the rows render from, so the Confirm step never
        // disagrees with the checkboxes the user just left behind.
        let echoed = snap.mailboxes.map { mb -> MailboxOption in
            var copy = mb
            copy.selected = isSelected(mb)
            return copy
        }
        return MailExportConfirmText.make(
            format: renderLocalizedText(exportFormatLabel(format: snap.format)),
            mailboxes: echoed)
    }

    /// The shared elapsed time / time left of this session (`mail-export.md`
    /// § Wizard steps steps 4–5), at the device's clock.
    private func timing(_ snap: MailExportSnapshot) -> TransferTiming {
        MailTransferText.timing(
            startedAt: snap.startedAt, lastProgressAt: snap.lastProgressAt,
            running: snap.sessionState == .running,
            processed: UInt64(snap.exportedCount) + UInt64(snap.skippedCount) + UInt64(snap.erroredCount),
            total: UInt64(snap.totalCount))
    }

    private var progressSummary: String {
        guard let snap = vm.snapshot else { return "" }
        return MailTransferText.exportProgress(
            summary: L.mailExport.progressSummaryFmt(
                exported: String(snap.exportedCount), total: String(snap.totalCount),
                skipped: String(snap.skippedCount), errored: String(snap.erroredCount)),
            timing: timing(snap))
    }

    private var progressFraction: Double {
        guard let snap = vm.snapshot else { return 0 }
        return quotaFraction(usedBytes: Int64(snap.exportedCount), maxBytes: Int64(snap.totalCount))
    }

    private var doneSummary: String {
        guard let snap = vm.snapshot else { return "" }
        let format = renderLocalizedText(exportFormatLabel(format: snap.format))
        if let bytes = snap.blobBytes {
            // Once the archive is on disk the summary says WHERE — the visible
            // answer to the Download press (tui's and linux's shape).
            return MailTransferText.exportDone(
                exported: UInt64(snap.exportedCount), format: format, bytes: bytes,
                savedPath: snap.savedArchivePath, timing: timing(snap))
        }
        return format
    }
}

// `groupedSection` (`GroupedSection.swift`) is the shared eager-container
// replacement for `Form`'s `Section` this file's wizard steps use.
#endif // !FAUNA_KIDS
