import SwiftUI
import FaunaKit

struct CalendarListView: View {
    /// Bumped on every nav patch (`appState.navGeneration` — the Media/Devices
    /// reloadToken idiom). A patch targeting events must show the events PAGE:
    /// the change pops any pushed event detail (below), the one navigation this
    /// page's own `NavigationStack` otherwise makes unreachable from outside — a
    /// same-value `moreSelectedView` re-set fires no SwiftUI change at all,
    /// which left a stale detail covering the page across e2e navigations.
    var reloadToken: Int = 0
    @Environment(AppState.self) private var appState
    @Environment(FaunaClient.self) private var client: FaunaClient?
    /// App-scene-level (`FaunaApp`), so the half-written event outlives the page.
    @Environment(EventsVM.self) private var vm
    /// The view mode lives on `EventsVM` in the shared `FfiCalendarViewMode`
    /// vocabulary, not in a per-target `@State` behind a per-target enum —
    /// macOS's `MacEventListView` reads the same one
    /// (`FaunaKit/Utilities/CalendarViewModeApple.swift`).
    private var viewMode: FfiCalendarViewMode { vm.viewMode }

    // New calendar form
    @State private var newCalendarName = ""

    var body: some View {
        // Read here, in body, so a change of either re-renders it and hands the
        // stack's detail push and the compose sheet their new bindings (below):
        // a `Binding(get:set:)` nobody read in body would never be re-asked.
        let compact = isPushStack
        let compactDetail = compact ? vm.selectedEvent : nil
        let compactCompose = compact && vm.showNewEvent
        NavigationStack {
            panes
            .pageTitle(L.events.title)
            // State-driven detail push, compact only: `selectEvent` (from an
            // event-card tap OR the in-process driver OR a month-grid select)
            // populates `vm.selectedEvent`, and this presents `EventDetailView` —
            // which reads `vm.selectedEvent` directly, exactly like macOS'
            // `MacEventDetailView`. Back-navigation (or `deleteEvent` clearing
            // `selectedEvent`) pops it. Wider, the selection paints the detail
            // pane instead (`panes`), so the binding reads nil there and ignores
            // the stack's own write-back: a window narrowed with an event
            // selected gets the detail pushed with back, widened gets it beside
            // the list (ui/README.md § Navigation model → *The selection
            // survives a class change*) — the selection is the shared VM's.
            .navigationDestination(item: Binding(
                get: { compactDetail },
                set: { if isPushStack { vm.selectedEvent = $0 } }
            )) { _ in
                EventDetailView(vm: vm)
            }
            // A nav patch (reloadToken bump) shows the events PAGE: pop any
            // pushed detail — the cross-app semantics of navigating to
            // events (linux/web land on the list), and the only external path
            // to this page-private push state. Wider, the same clear closes
            // the detail pane.
            .onChange(of: reloadToken) {
                vm.selectedEvent = nil
            }
            // The test agent's `nav_back` (the back gesture): pop the pushed
            // detail, exactly as the nav-bar back does; wider, close the third
            // pane, as its back control does.
            .onChange(of: appState.navBackGeneration) {
                guard appState.selectedTab == "more", appState.moreSelectedView == "events" else { return }
                if isPushStack {
                    vm.selectedEvent = nil
                } else {
                    closeThirdPane()
                }
            }
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    HStack(spacing: 12) {
                        // Painted from the shared write predicate (events.md
                        // § The other calendar writes); an open form can
                        // always be closed.
                        Button { vm.toggleNewCalendar() } label: {
                            Image(systemName: "calendar.badge.plus")
                        }
                        .accessibilityIdentifier(Ids.newCalendarBtn)
                        .automationActivate(Ids.newCalendarBtn) { vm.toggleNewCalendar() }
                        .faunaPossible(vm.showNewCalendar ? .possible : vm.calendarWriteGate)

                        // Shown without a prior calendar select — createEvent falls
                        // back to the first loaded calendar — but painted from the
                        // shared create predicate (ruling 3): disabled with the
                        // reason while no calendar can hold an event.
                        Button { vm.toggleNewEvent() } label: {
                            Image(systemName: "plus")
                        }
                        .accessibilityIdentifier(Ids.newEventBtn)
                        .automationActivate(Ids.newEventBtn) { vm.toggleNewEvent() }
                        .faunaPossible(vm.showNewEvent ? .possible : vm.createPossibility)
                    }
                }
            }
            // The new-event compose is a sheet in compact only; wider it is the
            // third pane (`panes`), as on macOS. Same write-back rule as the
            // detail push: a sheet torn down by a widening leaves the compose
            // open, in its pane.
            .sheet(isPresented: Binding(
                get: { compactCompose },
                set: { if isPushStack { vm.showNewEvent = $0 } }
            )) {
                NavigationStack {
                    EventFormView(vm: vm)
                }
            }
            .refreshable {
                async let c: () = vm.loadCalendars()
                async let i: () = vm.loadInvitedEvents()
                _ = await (c, i)
                appState.lastEvents = vm.events
            }
            // Keyed on the session's client, not one-shot: More → Events is not
            // unmounted by the switch teardown, so before this the page never
            // re-loaded at a switch at all — the outgoing account's calendars stayed
            // on screen, `pollWhileVisible()` below kept polling as that account, and
            // the events drafts rail stayed ITS rail, so the app delegate's
            // leave-flush would have written the incoming account's typed draft into
            // it (`EventsVM.reset()` spells this out). Re-keying also cancels the poll
            // task itself, which is corollary 2's second rule met: the loops that
            // WRITE the state are retired by the same drop. `account-scoping.md`
            // § The scoping taxonomy, the "reused shell" case.
            //
            // `reloadToken` stays on its own `.onChange` above (it pops a pushed
            // event detail) — it is a nav signal, not an identity one.
            // A refusal that lands while the page is open paints with no
            // re-entry (events.md § Refused scheduling changes).
            .onStoreChange { await vm.loadRefusedChanges() }
            .task(id: SessionKey(client)) {
                guard let client else {
                    vm.reset()
                    return
                }
                vm.configure(api: client.api)
                // Reachable from the app delegate's leave-flush
                // (`reserved-folders.md` § The leave-flush promise) —
                // mirrors macOS `appState.eventsVM`.
                appState.eventsVM = vm
                // Once per session, not per appearance (`hasEventDraftsRail`).
                if !vm.hasEventDraftsRail {
                    let drafts = try? await client.api.eventDrafts()
                    vm.attachEventDrafts(drafts)
                }
                async let c: () = vm.loadCalendars()
                async let i: () = vm.loadInvitedEvents()
                _ = await (c, i)
                appState.lastEvents = vm.events
                // A search Event-arm target staged before the page mounted.
                await vm.openPendingEvent()
                // Runs until this view disappears (task cancellation) — surfaces
                // an externally-written CalDAV calendar/event while the user
                // stays on the page (events.md § Implementation status,
                // quick-appearance poll).
                await vm.pollWhileVisible()
            }
            // Re-pull on a fauna.calendar.changed push — cuts the poll's
            // latency down to push latency; the poll above stays as backstop.
            // A search Event-arm target staged while the page is already mounted.
            .task(id: vm.pendingEventOpen) { await vm.openPendingEvent() }
            .onCalendarChanged { await vm.refreshFromPush() }
            // A dropped push (offline, or the socket flapped) is recovered on
            // the next reconnect — the same diff-before-swap refresh the push
            // arm uses, mirroring Contacts/Feed/Media's own `.onReconnect`
            // (transport.md § Which surfaces a push invalidates — `events` is
            // part of the full reconnect sweep).
            .onReconnect { await vm.refreshFromPush() }
            // The VM outlives the page, so the form must not (`EventsVM.pageLeft`).
            .onDisappear { vm.pageLeft() }
        }
    }

    // MARK: - Page shape

    /// One pane, the iPhone's push stack (`PageShape.pushStack`).
    private var isPushStack: Bool {
        PageShape.of(FaunaLayout.shared.layoutClass, hasThirdPane: true) == .pushStack
    }

    /// The detail / compose pane has something to show — macOS's
    /// `EventSplitView.hasThirdPane`.
    private var hasThirdPane: Bool { vm.showNewEvent || vm.selectedEvent != nil }

    /// The page's shape follows the window's layout class
    /// (`docs/goal/ui/README.md` § Navigation model → *Page shape per class*),
    /// the three regions macOS's `EventSplitView` paints (events.md § Layout &
    /// flow): compact is the iPhone page exactly as it always was — one
    /// column, the calendars inside the agenda, the detail pushed and the
    /// compose a sheet (`body`); medium and expanded paint the calendar pane
    /// beside the events pane, the detail / compose pushed over the events
    /// pane with a back control; large paints all three side by side while
    /// there is a third pane. One `HStack` for every wider shape, so the events
    /// pane keeps its identity (and scroll) as the third pane comes and goes:
    /// iOS has no `HSplitView`, and a three-column `NavigationSplitView` would
    /// bring a column-visibility model (a collapsible sidebar, its own back)
    /// that macOS's fixed panes do not have. Widths keep every pane over the
    /// 320-point floor at its class's narrowest window beside the app's
    /// sidebar or rail (`FaunaNavSidebar`: 72 pt rail in medium, 240 pt
    /// sidebar wider).
    @ViewBuilder
    private var panes: some View {
        let layoutClass = FaunaLayout.shared.layoutClass
        let shape = PageShape.of(layoutClass, hasThirdPane: hasThirdPane)
        if shape == .pushStack {
            eventsPane(includesCalendars: true)
        } else {
            HStack(spacing: 0) {
                calendarPane
                    .frame(width: layoutClass == .large ? 240 : 200)
                    .frame(maxHeight: .infinity)
                Divider()
                if shape == .threePanes || !hasThirdPane {
                    eventsPane(includesCalendars: false)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                if hasThirdPane {
                    if shape == .threePanes {
                        // Beside the grid, no back of its own: a side-by-side
                        // pane has no navigation to reverse — the detail closes
                        // by selecting a calendar, the compose through
                        // `new-event-btn` or `event-form-discard`, as on macOS
                        // (events.md § Element IDs, the 2026-08-14 ruling).
                        Divider()
                        thirdPane
                            .frame(width: 340)
                            .frame(maxHeight: .infinity)
                    } else {
                        // Pushed over the events pane: `PushedPane`'s back is
                        // its one back affordance (the iOS detail paints no
                        // `event-detail-back`).
                        PushedPane(onBack: closeThirdPane) { thirdPane }
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
            }
        }
    }

    /// The calendar list in the wider shapes — macOS's `calendarPane`. Carries
    /// the page's `error-message` and refused-change list, which compact keeps
    /// at the top of its agenda, so they show in every view mode beside the
    /// grid. While the detail shows, the page's banner gives way to the
    /// detail's own (both read `vm.errorMessage`; two would be a duplicate id).
    private var calendarPane: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if vm.selectedEvent == nil || vm.showNewEvent, let error = vm.errorMessage {
                    ErrorBanner(message: error)
                }
                RefusedChangeList(vm: vm)
                calendarsSection
            }
            .padding()
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    /// The detail / compose pane. Compose wins over a selected event: the user
    /// just asked for it (macOS's `EventSplitView.thirdPane`).
    @ViewBuilder
    private var thirdPane: some View {
        if vm.showNewEvent {
            // A pane, not a sheet: a successful create closes it through
            // `showNewEvent`, never through `dismiss`.
            EventFormView(vm: vm, dismissesOnCreate: false)
        } else if vm.selectedEvent != nil {
            EventDetailView(vm: vm)
        }
    }

    /// The third pane's back (and the back gesture's, wider): compose first,
    /// as it paints first — macOS's `EventSplitView.closeThirdPane`.
    private func closeThirdPane() {
        if vm.showNewEvent {
            vm.showNewEvent = false
        } else {
            vm.selectedEvent = nil
        }
    }

    // MARK: - Panes

    /// The date-nav header, the view-mode toggle and the grid / agenda. In
    /// compact this is the whole page and its agenda carries the calendars
    /// (`includesCalendars`); wider, the calendars are their own pane.
    private func eventsPane(includesCalendars: Bool) -> some View {
        VStack(spacing: 0) {
            // Persistent date-nav header: prev/next period + the current
            // date/range label, shown on ALL view modes (agenda included) to
            // mirror macOS' always-present toolbar (`MacEventListView`).
            // `calendar-date-label` is a shared required element of the
            // `calendar-view-controls` component (ui.yaml), not grid-only —
            // so the default agenda view carries it too (priority #1 parity).
            HStack {
                Button { vm.previousPeriod() } label: { Image(systemName: "chevron.left") }
                    .accessibilityIdentifier(Ids.eventsPrevMonth)
                    .automationActivate(Ids.eventsPrevMonth) { vm.previousPeriod() }
                    .faunaPossible(vm.panPossibility)
                Spacer()
                automationText(Ids.calendarDateLabel, vm.currentDateLabel)
                Spacer()
                Button { vm.nextPeriod() } label: { Image(systemName: "chevron.right") }
                    .accessibilityIdentifier(Ids.eventsNextMonth)
                    .automationActivate(Ids.eventsNextMonth) { vm.nextPeriod() }
                    .faunaPossible(vm.panPossibility)
            }
            .padding(.horizontal)

            Group {
                if viewMode == .month {
                    MonthGridView(
                        month: vm.currentDate,
                        events: vm.events,
                        onSelectDay: { date in
                            // Mode before date: `selectDay` repaints
                            // `calendar-date-label` for whatever mode is
                            // current, so flipping after it would leave the
                            // month label standing over a day grid.
                            vm.viewMode = .day
                            vm.selectDay(date)
                        },
                        onNewEventOnDay: { date in vm.beginCompose(onDay: date) },
                        onSelectEvent: { event in Task { await vm.selectEvent(event) } }
                    )
                } else if viewMode == .week {
                    WeekView(vm: vm)
                } else if viewMode == .day {
                    DayTimelineView(vm: vm)
                } else {
                    // Eager `ScrollView { VStack }`, NOT a lazy `List { Section }`
                    // (rule 6 — apple-e2e-automation.md § Registration rules): an
                    // iOS `List` lazily realizes AND POOLS its rows, so a removed
                    // event-card's hosting view lingers ON-SCREEN (x=32) and its
                    // `_AutomationLifecycle.deinit` fires only when the pool slot
                    // is reused. The in-process registry (geometry-FIRST) counts
                    // that pooled-on-screen card as live — the delete-zombie
                    // (`test_event_create_and_delete`) AND the rsvp/reminder
                    // union-card leak (a prior test's event, shown in the union
                    // view at `navigate()`, survives `select_calendar` into a
                    // fresh empty calendar's `initial_count`, so the new event's
                    // count never grows past it). A non-lazy ScrollView renders
                    // every row eagerly and tears a removed one down at once
                    // (deinit → unregister), so `count` stays accurate — no
                    // `.id()`-teardown band-aid needed. Mirrors `MacCalendarListView`
                    // + every `Admin*View`. Cost: rows lose `.insetGrouped` inset
                    // styling — the accepted rule-6 production-UI tradeoff.
                    ScrollView {
                        VStack(alignment: .leading, spacing: 16) {
                            if includesCalendars {
                                // `error-message` per ui.yaml's events page + e2e
                                // convention 2. `EventsVM` assigns `errorMessage`
                                // on every failing path (create/select/delete/rsvp/
                                // reminder), but only the detail surface rendered
                                // it, so a failure here was invisible to the user
                                // and read back as `count=0` to the harness —
                                // indistinguishable from "no error happened".
                                // Wider, the calendar pane carries it.
                                if let error = vm.errorMessage {
                                    ErrorBanner(message: error)
                                }
                                RefusedChangeList(vm: vm)
                                calendarsSection

                                Divider()
                            }

                            // Events — the selected calendar's, or the union of
                            // every owned calendar's when none is selected
                            // (EventsVM.queryEventItems; matches macOS'
                            // unconditional agenda list — priority #4).
                            VStack(alignment: .leading, spacing: 8) {
                                Text(L.events.title)
                                    .font(.headline)
                                if vm.isLoading {
                                    ProgressView()
                                } else if vm.events.isEmpty {
                                    Text(L.events.noEventsInCalendar)
                                        .foregroundStyle(.secondary)
                                } else {
                                    ForEach(vm.events) { ev in
                                        // A tap-driven `NavigationLink` push does NOT fire in-process
                                        // (the driver's `automationActivate` runs the closure but never
                                        // performs SwiftUI's tap-push), so the detail never mounted and
                                        // `event-detail-summary` stayed count=0. Drive the push off
                                        // `vm.selectedEvent` instead (the `.navigationDestination` in
                                        // `body`, or the detail pane wider), set by `selectEvent` — a
                                        // state-driven reveal that mounts the detail regardless of tap,
                                        // matching macOS' inline split-view.
                                        EventCardRow(
                                            event: ev,
                                            onSelect: { Task { await vm.selectEvent(ev) } },
                                            onRsvp: { response in Task { await vm.rsvp(eventId: ev.id, response: response) } }
                                        )
                                    }
                                }
                            }

                            // Invited events
                            if !vm.invitedEvents.isEmpty {
                                Divider()
                                VStack(alignment: .leading, spacing: 8) {
                                    Text(L.events.invitedEvents)
                                        .font(.headline)
                                    ForEach(vm.invitedEvents) { ev in
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(ev.summary).fontWeight(.semibold)
                                            Text("\(ev.dtstart) – \(ev.dtend)")
                                                .font(.caption).foregroundStyle(.secondary)
                                        }
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    }
                                }
                            }
                        }
                        .padding()
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
        // The view-mode toggle sits at the top of the page, never in the
        // navigation bar: there, beside the two trailing buttons, it left the
        // principal `page-heading` no width on a phone (convention 17's
        // painted-text-has-area read 'Events' laid out 0x42 pt in the
        // 393-pt bar), so the page showed no title. Wider it heads the events
        // pane, as macOS's toolbar heads its grid.
        .safeAreaInset(edge: .top) {
            HStack(spacing: 2) {
                // Toggle order comes from the shared
                // `calendarViewModes()`, not a local `allCases`.
                ForEach(calendarViewModes(), id: \.self) { mode in
                    Button(mode.displayLabel) {
                        vm.viewMode = mode
                    }
                    .buttonStyle(.bordered)
                    .tint(viewMode == mode ? .accentColor : .secondary)
                    .controlSize(.small)
                    .accessibilityIdentifier(mode.accessibilityId)
                    // The driver clicks the per-mode id (calendar-view-*),
                    // not the segmented control's own id, to switch views.
                    .automationActivate(
                        mode.accessibilityId,
                        attributes: { ["state": vm.viewMode == mode ? "on" : "off"] }
                    ) { vm.viewMode = mode }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(Ids.eventsViewToggle)
            .automationSelect(
                Ids.eventsViewToggle,
                // The shared lowercase wire word, not a capitalized
                // Swift `rawValue` — apple was the only app publishing
                // the latter.
                value: { viewMode.wire },
                set: { wire in
                    if let match = calendarViewModes().first(where: { $0.wire == wire }) {
                        vm.viewMode = match
                    }
                }
            )
            .padding(.horizontal)
            .padding(.vertical, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(.bar)
        }
    }

    /// The calendars: the new-calendar form, the empty state, one row per
    /// calendar with its visibility toggle, and the `.ics` controls — inside
    /// the agenda in compact, the calendar pane wider.
    private var calendarsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(L.events.calendars)
                .font(.headline)
            if vm.showNewCalendar {
                VStack(spacing: 8) {
                    TextField(L.events.calendarName, text: $newCalendarName)
                        .textFieldStyle(.roundedBorder)
                        .accessibilityIdentifier(Ids.calendarName)
                        .automationField(Ids.calendarName, text: $newCalendarName)
                    HStack {
                        Button(L.common.create) {
                            submitCreateCalendar()
                        }
                        .accessibilityIdentifier(Ids.createCalendar)
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(newCalendarName.trimmingCharacters(in: .whitespaces).isEmpty
                                  || vm.creatingCalendar)
                        .automationActivate(
                            Ids.createCalendar,
                            isEnabled: { !(newCalendarName.trimmingCharacters(in: .whitespaces).isEmpty
                                           || vm.creatingCalendar) }
                        ) { submitCreateCalendar() }
                        // `new-calendar-btn` above only
                        // reveals this form (arming is
                        // local); Create is the commit,
                        // and Cancel beside it is local.
                        .faunaGate("fauna.bridges.provision_calendar")
                        .faunaPossible(vm.calendarWriteGate)
                        Button(L.common.cancel) { vm.showNewCalendar = false }
                            .controlSize(.small)
                    }
                }
            }

            CalendarListEmptyState(vm: vm)

            ForEach(vm.calendars) { cal in
                HStack {
                    Button {
                        Task { await vm.selectCalendar(cal) }
                    } label: {
                        Text(cal.name)
                            .fontWeight(vm.selectedCalendar?.id == cal.id ? .bold : .regular)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .tint(.primary)
                    .accessibilityIdentifier(Ids.calendarItem)
                    .automationActivate(Ids.calendarItem, value: { cal.name }) {
                        Task { await vm.selectCalendar(cal) }
                    }
                    Spacer()
                    Toggle("", isOn: Binding(
                        get: { vm.visibleCalendarIds.contains(cal.id) },
                        set: { _ in vm.toggleCalendarVisibility(calendarId: cal.id) }
                    ))
                    .labelsHidden()
                    .accessibilityIdentifier(Ids.calendarVisibility)
                    .automationActivate(
                        Ids.calendarVisibility,
                        value: { vm.visibleCalendarIds.contains(cal.id) ? "on" : "off" }
                    ) {
                        vm.toggleCalendarVisibility(calendarId: cal.id)
                    }
                }
                .padding(.vertical, 2)
            }

            // `.ics` import / export of the selected calendar —
            // the shared FaunaKit view both apple apps embed
            // (present only while a calendar is selected).
            CalendarFileControls(vm: vm)
        }
    }

    /// The create-calendar button's action, factored out so the automation
    /// sibling drives the exact same code path the Button does.
    private func submitCreateCalendar() {
        Task {
            await vm.createCalendar(name: newCalendarName)
            newCalendarName = ""
        }
    }
}
