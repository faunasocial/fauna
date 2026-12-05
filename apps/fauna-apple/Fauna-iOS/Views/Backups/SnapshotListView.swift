import SwiftUI
import FaunaKit

struct SnapshotListView: View {
    @Environment(FaunaClient.self) private var client: FaunaClient?
    @State private var vm = BackupsMachineVM()
    /// The row whose delete confirm is armed. iOS shipped NO confirm before this
    /// leg — `snapshot-delete-button` deleted on the first tap, alone among the
    /// apps (`ui/backups.md` § Snapshot-list shape, *Delete* ruling: "windows and
    /// iOS ship no confirm today and gain one"). Untagged, exactly like macOS's:
    /// the confirm is client glue and ui.yaml scopes it no id.
    @State private var pendingDelete: SnapshotRow?

    /// The page's shape at the window's layout class (`docs/goal/ui/README.md`
    /// § Navigation model → *Page shape per class*). Backups is a three-region
    /// page — the folder list, the selected folder's snapshot list, an open
    /// snapshot's detail — so `hasThirdPane`.
    private var shape: PageShape {
        PageShape.of(FaunaLayout.shared.layoutClass, hasThirdPane: true)
    }

    var body: some View {
        // One wrapper the shapes swap inside, so the session `.task` below is
        // the page's, not a shape's: a class change remounts the shape, never
        // re-runs `configure`. The machine VM holds the folder and the open
        // snapshot, so both survive the change (README § *The selection
        // survives a class change*).
        ZStack {
            if shape == .pushStack {
                compactPage
            } else {
                widePage
            }
        }
        // Keyed on the session's client, not one-shot: this page survives an
        // account switch on iOS — More → Backups (`moreSelectedView` is never
        // cleared) and Settings → Backups (a closure-destination link the
        // `selectedSettingsPage` reset does not pop) — so the nil-client phase
        // drops the outgoing account's snapshots (`BackupsMachineVM.reset()`) and
        // the incoming client rebuilds (`account-scoping.md` § The scoping
        // taxonomy, the "reused shell" case).
        .task(id: SessionKey(client)) {
            if let client {
                await vm.configure(api: client.api, deviceIdHex: client.deviceId)
            } else {
                vm.reset()
            }
        }
    }

    // MARK: - Compact: one pane, the iPhone push stack

    /// The iPhone page as it always was: one column, the folder picker above
    /// the snapshot list, an open snapshot's files pushed over it.
    private var compactPage: some View {
        NavigationStack {
            pageChrome(VStack {
                folderPicker
                statusBlock

                restoreAndDestinations

                snapshotRows(highlightsOpen: false)
                    // Selection-driven, never a tap-driven `NavigationLink` (see
                    // `snapshotRows`): the machine's open snapshot IS the push, so
                    // narrowing a window with a snapshot open mounts this stack
                    // with the detail already pushed. The close is the compact
                    // shape's alone — a class change that tears this stack down
                    // mid-push must not close the snapshot the wider shape is
                    // about to show (the `closesOnLeave` reasoning of
                    // `ConversationDetailView`).
                    .navigationDestination(item: Binding(
                        get: { vm.openSnapshotId.map(OpenSnapshot.init(id:)) },
                        set: { newValue in
                            guard newValue == nil,
                                  PageShape.of(FaunaLayout.shared.layoutClass, hasThirdPane: true) == .pushStack
                            else { return }
                            vm.closeSnapshotDetail()
                        }
                    )) { open in
                        SnapshotFileListView(snapshotId: open.id, vm: vm)
                    }

                emptyState
                immediateDeleteModal
            })
        }
    }

    // MARK: - Medium and wider: panes side by side

    /// The macOS twin's split (`BackupSplitView.panes`): large paints the folder
    /// list, the snapshot list and the open snapshot's detail side by side;
    /// medium and expanded paint the folder list beside the snapshot list, the
    /// detail pushed over the second pane with a back. iOS has no `HSplitView`,
    /// and a three-column `NavigationSplitView` would collapse its own columns
    /// by size class and own the selection — so a plain `HStack` with dividers,
    /// the selection staying the machine's. The restore and destination
    /// sections sit in a fixed band beneath, as on macOS.
    private var widePage: some View {
        NavigationStack {
            pageChrome(VStack(spacing: 0) {
                widePanes
                    .frame(maxHeight: .infinity)

                Divider()

                // Fixed, never-zero height + `layoutPriority`, so the greedy
                // panes above cannot squeeze this band to nothing — a
                // zero-height container never lays out its content, and the
                // automation registrations inside it would never fire (the
                // macOS twin's measured failure).
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        RestoreSectionView(snapshotsChanged: vm.snapshotsChanged)
                        Divider()
                        BackupDestinationsView()
                    }
                    .padding()
                }
                .frame(height: 300)
                .layoutPriority(1)
            })
        }
    }

    @ViewBuilder
    private var widePanes: some View {
        HStack(spacing: 0) {
            folderPane
                .frame(minWidth: 200, maxWidth: 280)
            Divider()
            if shape == .threePanes {
                snapshotColumn
                    .frame(minWidth: 300, maxWidth: 420)
                Divider()
                if let id = vm.openSnapshotId {
                    SnapshotFileListView(snapshotId: id, vm: vm, embedded: true)
                        .frame(minWidth: 300, maxWidth: .infinity)
                } else {
                    ContentUnavailableView(L.backups.noSnapshots,
                        systemImage: "clock.arrow.circlepath",
                        description: Text(L.backups.noSnapshotsDesc))
                        .frame(minWidth: 300, maxWidth: .infinity)
                }
            } else if let id = vm.openSnapshotId {
                // The third pane pushed over the second; back closes the
                // snapshot, as choosing none does.
                PushedPane(onBack: { vm.closeSnapshotDetail() }) {
                    SnapshotFileListView(snapshotId: id, vm: vm, embedded: true)
                }
                .frame(minWidth: 280, maxWidth: .infinity)
            } else {
                snapshotColumn
                    .frame(maxWidth: .infinity)
            }
        }
    }

    /// The selected folder's snapshot list with its status lines, the second
    /// pane of the wide shapes.
    private var snapshotColumn: some View {
        VStack {
            statusBlock
            snapshotRows(highlightsOpen: true)
            emptyState
            immediateDeleteModal
        }
    }

    /// The folder list, the first pane of the wide shapes — the macOS twin's
    /// `folderSidebar`, carrying the same `backup-folder-selector` id and
    /// automation select the compact picker does (one is mounted at a time).
    /// Eager `ScrollView { VStack }` of plain buttons rather than a selection
    /// `List` (rule 6, apple-e2e-automation.md § Registration rules, as the
    /// snapshot rows below).
    private var folderPane: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(vm.snapshot?.folders ?? [], id: \.name) { folder in
                    Button {
                        selectFolder(folder.name)
                    } label: {
                        VStack(alignment: .leading, spacing: 4) {
                            // A kind entry's `name` is its label key (the
                            // selection value); the label is resolved.
                            Text(BackupsMachineVM.folderLabel(folder))
                                .font(.headline)
                            // Each set's own `lastSnapshotAt`, untagged — the
                            // one `last-backed-up` is the SELECTED set's and
                            // lives in the snapshot column (§ Snapshot-list
                            // shape, *`last-backed-up`* ruling).
                            if let at = folder.lastSnapshotAt {
                                Text(Date(epochSeconds: at).relativeFormatted)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Text(L.backups.snapshotCount(count: String(folder.snapshotCount)))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.vertical, 8)
                        .padding(.horizontal, 12)
                        .background(vm.selectedFolder == folder.name
                                    ? Color.accentColor.opacity(0.15) : Color.clear)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .accessibilityIdentifier(Ids.backupFolderSelector)
        // Driver `select("backup-folder-selector", <key or label>)` runs the
        // same selection path a row's tap does; `value` reads the machine's
        // current selection. One Entry (read + select).
        .automationSelect(Ids.backupFolderSelector,
                          value: { vm.selectedFolder },
                          options: { vm.folderOptionLabels },
                          optionKeys: { vm.folderOptionKeys }) { name in
            selectFolder(name)
        }
        // A folder to pick and an idle machine (`folder_selector_possibility`).
        .faunaPossible(vm.folderSelectorPossibility)
    }

    // MARK: - Shared regions

    /// The page's own chrome, the same in every shape: the bottom error
    /// banner, the title, the set actions in the toolbar, the delete confirm.
    private func pageChrome<Content: View>(_ content: Content) -> some View {
        content
            .safeAreaInset(edge: .bottom) {
                if let error = vm.errorMessage {
                    ErrorBanner(message: error)
                        .padding()
                }
            }
            .pageTitle(L.backups.title)
            .toolbar {
                ToolbarItemGroup(placement: .primaryAction) {
                    Button(L.common.create) {
                        Task { await vm.createSnapshot() }
                    }
                    .accessibilityIdentifier(Ids.snapshotCreateButton)
                    .automationActivate(Ids.snapshotCreateButton) {
                        Task { await vm.createSnapshot() }
                    }
                    .faunaPossible(vm.setActionPossibility)
                    // The tagged button RUNS the check (§ Snapshot-list shape,
                    // *Check* ruling) — it no longer opens a sheet whose own
                    // untagged button was the real actuator.
                    Button(L.common.check) {
                        Task { await vm.check() }
                    }
                    .accessibilityIdentifier(Ids.snapshotCheckButton)
                    .automationActivate(Ids.snapshotCheckButton) {
                        Task { await vm.check() }
                    }
                    .faunaPossible(vm.setActionPossibility)
                    // Prune previews THIS SET'S OWN resting policy; execute is
                    // offered from the preview (§ *Prune* ruling).
                    Button(L.common.prune) {
                        Task { await vm.prunePreview() }
                    }
                    .accessibilityIdentifier(Ids.snapshotPruneButton)
                    .automationActivate(Ids.snapshotPruneButton) {
                        Task { await vm.prunePreview() }
                    }
                    .faunaPossible(vm.setActionPossibility)
                    // Preview and execute are one kind with a `dry_run` flag,
                    // and it is `OnlineOnly` for the honest reason that a dry
                    // run with no nest would have nothing to dry-run.
                    // Create/delete/undelete beside it stay live — the table
                    // makes them queued or safe.
                    .faunaGate("fauna.filesync.snapshot.prune_set_policy")
                }
            }
            .snapshotDeleteConfirmation(pendingDelete: $pendingDelete) { snapshot in
                Task { await vm.deleteSnapshot(id: snapshot.id) }
            }
    }

    /// The compact shape's folder selector (the wide shapes paint `folderPane`).
    private var folderPicker: some View {
        Picker(L.backups.folder, selection: Binding(
            get: { vm.selectedFolder ?? "" },
            set: { selectFolder($0) }
        )) {
            // Tagged by the row's `name` (a kind entry's label key, the
            // locale-stable selection value), painted by its label.
            ForEach(vm.snapshot?.folders ?? [], id: \.name) { row in
                Text(BackupsMachineVM.folderLabel(row)).tag(row.name)
            }
        }
        .pickerStyle(.segmented)
        .padding(.horizontal)
        .accessibilityIdentifier(Ids.backupFolderSelector)
        // Driver `select("backup-folder-selector", <key or label>)` runs
        // the same selection path the Picker's binding does; `value` reads
        // the machine's current selection. One Entry (read + select).
        .automationSelect(Ids.backupFolderSelector,
                          value: { vm.selectedFolder },
                          options: { vm.folderOptionLabels },
                          optionKeys: { vm.folderOptionKeys }) { name in
            selectFolder(name)
        }
        // A folder to pick and an idle machine (`folder_selector_possibility`).
        .faunaPossible(vm.folderSelectorPossibility)
    }

    /// The selected set's status lines: last backed up, the single-flight
    /// line or the set actions' reason, a check verdict, a prune preview.
    @ViewBuilder
    private var statusBlock: some View {
        // ONE non-indexed `last-backed-up` for the SELECTED set, rendered
        // unconditionally — an empty set reads "never" rather than dropping
        // the element (§ Snapshot-list shape, *`last-backed-up`* ruling).
        automationText(Ids.lastBackedUp, vm.lastBackedUpText)
            .font(.caption)
            .foregroundStyle(.secondary)

        if let busyOpText = vm.busyOpText {
            Text(busyOpText)
                .font(.caption)
                .foregroundStyle(.secondary)
        } else {
            // Idle: the toolbar's set actions' own reason (no folder
            // selected, or none made yet — and where to make one).
            FaunaPossibilityReason(vm.setActionPossibility)
        }
        if let result = vm.snapshot?.checkResult {
            CheckResultView(result: result)
        }
        if let preview = vm.snapshot?.prunePreview {
            PrunePreviewView(preview: preview,
                             executePossibility: vm.pruneExecutePossibility,
                             onExecute: { Task { await vm.pruneExecute() } },
                             onCancel: { vm.cancelPrunePreview() })
        }
    }

    /// The compact shape's restore and destination sections, inline above the
    /// snapshot list (the wide shapes put them in a band beneath the panes).
    @ViewBuilder
    private var restoreAndDestinations: some View {
        // Message-kind (mail/calendar) restore surfaces (shared FaunaKit —
        // `backups.md` §§ Restore …); same view macOS uses. In a bounded
        // ScrollView (symmetric with the macOS bottom band) so it lays out
        // reliably above the greedy snapshot List AND the apple-bridge
        // `safeTap` can scroll to reach the divergence banner / inline modal.
        ScrollView {
            RestoreSectionView(snapshotsChanged: vm.snapshotsChanged)
                .padding(.horizontal)
        }
        .frame(maxHeight: 400)

        // Cross-location backup-destination management (shared FaunaKit —
        // `backups.md` § Manage backup destinations); same view macOS uses.
        BackupDestinationsView()
            .padding(.horizontal)
    }

    /// The snapshot rows. `highlightsOpen` marks the open snapshot's row where
    /// its detail sits beside the list (the wide shapes); in compact the open
    /// snapshot is pushed over the list, so there is no row to mark.
    private func snapshotRows(highlightsOpen: Bool) -> some View {
        // Eager `ScrollView { VStack }`, NOT a lazy `List` (rule 6 —
        // apple-e2e-automation.md § Registration rules): a lazy `List` only
        // realizes on-screen (+ small buffer) rows, AND `.swipeActions`
        // content is never laid out (no real geometry) until a user
        // actually swipes, so the automation registry can never observe
        // `snapshot-delete-button`/`snapshot-immediate-delete-button` —
        // confirmed 2026-07-18 (`test_snapshot_delete_button_indexed`).
        // The row's `NavigationLink` also never pushed when driven via
        // the automation registry (same class as iOS `FeedListView`'s
        // `selectedPost` — a tap-driven `NavigationLink` label doesn't
        // fire from an in-process activate closure), so `snapshot-item`
        // carried only a read-only Entry and `driver.click("snapshot-item")`
        // could never open the detail screen
        // (`test_snapshot_detail_files_visible`). Fixed by driving the
        // machine's own `open_snapshot` gesture + the compact shape's
        // `.navigationDestination(item:)` (mirrors `FeedListView`'s
        // `post-card`) and the two swipe actions to always-visible trailing
        // icon buttons (mirrors `FeedListView`'s `feed-delete-button`). Cost:
        // rows lose `List` inset styling + the swipe gesture (accepted rule-6
        // tradeoff). The same open drives the wide shapes' detail pane.
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(vm.rows.enumerated()), id: \.element.id) { offset, snapshot in
                    HStack {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(L.backups.snapshot(id: String(snapshot.id)))
                                .font(.headline)
                            HStack {
                                Text(L.backups.fileCount(count: String(snapshot.fileCount)))
                                Text("·")
                                Text(ValueFormat.byteSize(UInt64(max(0, snapshot.totalBytes))))
                            }
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            Text(Date(epochSeconds: snapshot.createdAt).relativeFormatted)
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                            // A non-Active lifecycle state renders ON the row,
                            // with the deadline the user can still act on.
                            if let stateText = SnapshotRowText.state(snapshot.state) {
                                Text(stateText)
                                    .font(.caption2)
                                    .foregroundStyle(.orange)
                            }
                            // Absent until a check runs this session.
                            if let integrityText = SnapshotRowText.integrity(snapshot.integrity) {
                                Text(integrityText)
                                    .font(.caption2)
                                    .foregroundStyle(snapshot.integrity == .implicated ? .red : .secondary)
                            }
                        }
                        Spacer()
                        // Owner-only immediate delete — OPENS the friction-bar
                        // modal, never a one-click delete (backups.md rule 4).
                        Button {
                            vm.openImmediateDelete(snapshotId: snapshot.id)
                        } label: {
                            Image(systemName: "bolt.trianglebadge.exclamationmark")
                                .foregroundStyle(.red)
                        }
                        .buttonStyle(.borderless)
                        .accessibilityIdentifier(Ids.snapshotImmediateDeleteButton)
                        .automationActivate(Ids.snapshotImmediateDeleteButton) {
                            vm.openImmediateDelete(snapshotId: snapshot.id)
                        }
                        // Live in every row state; held only by the single-flight gate.
                        .faunaPossible(vm.immediateDeletePossibility(id: snapshot.id))
                        // Arms the confirm — it does NOT delete (this leg's
                        // change; see `pendingDelete`).
                        Button {
                            pendingDelete = snapshot
                        } label: {
                            Image(systemName: "trash")
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.borderless)
                        .accessibilityIdentifier(Ids.snapshotDeleteButton)
                        .automationActivate(Ids.snapshotDeleteButton) {
                            pendingDelete = snapshot
                        }
                        // Only an active row soft-deletes (a pending or soft-deleted one
                        // would have the nest schedule a second pending action).
                        .faunaPossible(vm.deletePossibility(id: snapshot.id))
                        // Undelete — presence IS the state (§ Snapshot-list
                        // shape → *Soft-deleted rows*): the shared answer is
                        // absent off a SoftDeleted row and held there by the
                        // single-flight gate (`undelete_possibility`).
                        Button {
                            Task { await vm.undeleteSnapshot(id: snapshot.id) }
                        } label: {
                            Image(systemName: "arrow.uturn.backward")
                        }
                        .buttonStyle(.borderless)
                        .accessibilityIdentifier(Ids.snapshotUndeleteButton)
                        .automationActivate(Ids.snapshotUndeleteButton) {
                            Task { await vm.undeleteSnapshot(id: snapshot.id) }
                        }
                        .faunaPossible(vm.undeletePossibility(id: snapshot.id))
                    }
                    .contentShape(Rectangle())
                    .padding(.vertical, 8)
                    .background(highlightsOpen && vm.openSnapshotId == snapshot.id
                                ? Color.accentColor.opacity(0.15) : Color.clear)
                    // Whole-row tap opens detail (not a wrapping `Button`,
                    // so the trailing icon buttons keep working — mirrors
                    // `FeedListView`'s `post-card`).
                    .faunaActsOnClick()
                    .onTapGesture { Task { await vm.openSnapshot(id: snapshot.id) } }
                    .accessibilityIdentifier(Ids.snapshotItem)
                    .automationActivate(Ids.snapshotItem,
                                        text: { SnapshotRowText.line(snapshot) },
                                        value: { String(snapshot.id) }) {
                        Task { await vm.openSnapshot(id: snapshot.id) }
                    }
                    // Scoped container (goal-doc rule 5): supports future
                    // per-row singleton children under
                    // `scope="snapshot-item[N]/..."`.
                    .automationScope(Ids.snapshotItem, index: offset)
                    if offset < vm.rows.count - 1 {
                        Divider()
                    }
                }
            }
            .padding(.horizontal)
        }
        .accessibilityIdentifier(Ids.snapshotList)
        // Read-only anchor for `is_visible("snapshot-list")` (the
        // ScrollView itself). Mirrors macOS MacSnapshotTimelineView.
        .automationValue(Ids.snapshotList, text: { "" })
    }

    @ViewBuilder
    private var emptyState: some View {
        if vm.rows.isEmpty {
            ContentUnavailableView(L.backups.noSnapshots, systemImage: "clock.arrow.circlepath",
                                   description: Text(L.backups.noSnapshotsDesc))
        }
    }

    /// Owner-only immediate-delete modal (inline reveal, shared FaunaKit
    /// view), shown when a row's immediate-delete button opened it.
    @ViewBuilder
    private var immediateDeleteModal: some View {
        if vm.immediateDeleteSnapshotId != nil {
            SnapshotImmediateDeleteModal(vm: vm)
                .padding(.horizontal)
        }
    }

    /// See `BackupsMachineVM.selectFolder` — the equality guard inside it is
    /// what stops the picker's set-binding from dispatching a selection for the
    /// value the machine just handed back.
    private func selectFolder(_ name: String) {
        Task { await vm.selectFolder(name) }
    }
}

/// `Identifiable` wrapper so `.navigationDestination(item:)` can key on the
/// machine's open-detail id (an `Int64` is not `Identifiable`).
private struct OpenSnapshot: Identifiable, Hashable {
    let id: Int64
}
