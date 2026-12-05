import SwiftUI
import FaunaKit

struct EventSplitView: View {
    @Environment(MacAppState.self) private var appState
    @Environment(FaunaClient.self) private var client: FaunaClient?
    /// App-scene-level (`FaunaMacApp`), so the half-written event outlives the page.
    @Environment(EventsVM.self) private var vm

    var body: some View {
        // Three regions, Microsoft Outlook's arrangement (events.md § Layout &
        // flow — the calendar list and controls are the sidebar / top, the grid
        // is the MAIN AREA): a narrow calendar pane, the toolbar + grid taking
        // every point of width left, and a trailing detail / compose pane that
        // exists only while there is something to show. Until 2026-11-16 the
        // toolbar AND the grid sat in the calendar pane, capped at 400pt, beside
        // a placeholder filling the rest of the window.
        panes
        .accessibilityElement(children: .contain)
        .onExitCommand { closeThirdPane() }
        .pageTitle(L.events.title)
        // The calendar `.ics` import / export controls used to be two toolbar buttons
        // here; they now sit beside the calendar list (`MacCalendarListView`) in the
        // shared `CalendarFileControls`, with the ids and the outcome line the toolbar
        // pair never had (`ui/events.md` § Import / Export).
        // The drop below is REDUNDANT on macOS and carried for uniformity, as
        // `SearchVM`'s is: `tearDownSessionForSwitch()` sets `isOnboarded = false`,
        // which unmounts `MainWindowView` wholesale, so this view dies with the
        // window. That unmount IS the guarantee here (`account-scoping.md` § The
        // scoping taxonomy, the in-memory corollary: an app whose drop rides a shell
        // teardown must say where the guarantee comes from) — which iOS does not
        // have . The key also moves from `client != nil`
        // to the client INSTANCE: the boolean cannot see a swap that keeps it true.
        .task(id: SessionKey(client)) {
            guard let client else {
                vm.reset()
                return
            }
            vm.configure(api: client.api)
            // Reachable from `AppDelegate.applicationShouldTerminate` for the
            // leave-flush (`reserved-folders.md` § The leave-flush promise) —
            // mirrors `appState.pushManager`'s own reachability precedent.
            appState.eventsVM = vm
            // Once per session, not per appearance (`hasEventDraftsRail`).
            if !vm.hasEventDraftsRail {
                let drafts = try? await client.api.eventDrafts()
                vm.attachEventDrafts(drafts)
            }
            await vm.loadCalendars()
            await vm.loadInvitedEvents()
            appState.lastEvents = vm.events
            // A search Event-arm target staged before the page mounted.
            await vm.openPendingEvent()
            // Runs until this view disappears (task cancellation) — surfaces an
            // externally-written CalDAV calendar/event while the user stays on
            // the page (events.md § Implementation status, quick-appearance poll).
            await vm.pollWhileVisible()
        }
        // A search Event-arm target staged while the page is already mounted.
        .task(id: vm.pendingEventOpen) { await vm.openPendingEvent() }
        // Re-pull on a fauna.calendar.changed push — cuts the poll's latency
        // down to push latency; the poll above stays as backstop.
        .onCalendarChanged { await vm.refreshFromPush() }
        // A refusal that lands while the page is open paints with no re-entry
        // (events.md § Refused scheduling changes).
        .onStoreChange { await vm.loadRefusedChanges() }
        // A dropped push (offline, or the socket flapped) is recovered on the
        // next reconnect — the same diff-before-swap refresh the push arm uses,
        // mirroring Contacts/Feed/Media's own `.onReconnect` (transport.md
        // § Which surfaces a push invalidates — `events` is part of the full
        // reconnect sweep).
        .onReconnect { await vm.refreshFromPush() }
        // The VM outlives the page, so the form must not (`EventsVM.pageLeft`).
        .onDisappear { vm.pageLeft() }
    }

    /// The page's shape follows the window's layout class
    /// (`docs/goal/ui/README.md` § Navigation model → *Page shape per class*),
    /// read from shared Rust's `paneShape` — three panes, the calendars and
    /// the grid its two-pane root, the detail / compose pane opened from a
    /// selection: large paints all three regions; medium and expanded paint
    /// the calendar pane beside the grid, the detail / compose pane pushed
    /// over the grid; compact paints one column — the calendar pane above the
    /// grid, the detail / compose pane pushed over both. No pane asks for more
    /// than the 320-point floor below large.
    @ViewBuilder
    private var panes: some View {
        let shape = paneShape(layoutClass: FaunaLayout.shared.layoutClass,
                              panes: 3, rootPanes: 2, depth: hasThirdPane ? 2 : 1)
        // Every pane side by side is the large shape, whose panes take their
        // wider frames.
        let wide = shape.shown.allSatisfy { $0 }
        if shape.sideBySide {
            HSplitView {
                if shape.shown[0] {
                    calendarPane
                        .frame(minWidth: wide ? 240 : 200, idealWidth: wide ? 260 : 240,
                               maxWidth: wide ? 320 : 300)
                }
                if shape.shown[1] {
                    MacEventListView(vm: vm)
                        .frame(minWidth: wide ? 420 : 280, maxWidth: .infinity, maxHeight: .infinity)
                }
                // On demand. Compose wins over a selected event: the user just
                // asked for it. Beside the grid both close without any id of
                // their own — compose through `new-event-btn` (its Cancel face)
                // or `event-form-discard`, the detail by selecting a calendar or
                // Esc. macOS paints no `event-detail-back` beside the grid: a
                // split-view panel has no navigation to reverse (the 2026-08-14
                // ruling, events.md § Element IDs).
                if shape.shown[2] && hasThirdPane {
                    if shape.back {
                        PushedPane(onBack: closeThirdPane) { thirdPane }
                            .frame(minWidth: 280, maxWidth: .infinity, maxHeight: .infinity)
                    } else {
                        thirdPane
                            .frame(minWidth: 300, idealWidth: 360, maxWidth: 440)
                    }
                }
            }
        } else if shape.shown[2] {
            PushedPane(onBack: closeThirdPane) { thirdPane }
        } else {
            VStack(spacing: 0) {
                calendarPane
                    .frame(maxHeight: 220)
                Divider()
                MacEventListView(vm: vm)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private var calendarPane: some View {
        VStack(spacing: 0) {
            RefusedChangeList(vm: vm)
            MacCalendarListView(vm: vm)
        }
    }

    private var hasThirdPane: Bool { vm.showNewEvent || vm.selectedEvent != nil }

    @ViewBuilder
    private var thirdPane: some View {
        if vm.showNewEvent {
            ScrollView {
                MacEventFormView(vm: vm)
                    .padding(.horizontal)
            }
        } else if vm.selectedEvent != nil {
            MacEventDetailView(vm: vm)
        }
    }

    private func closeThirdPane() {
        if vm.showNewEvent {
            vm.showNewEvent = false
        } else {
            vm.selectedEvent = nil
        }
    }
}
