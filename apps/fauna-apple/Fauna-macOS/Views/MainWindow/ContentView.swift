import SwiftUI
import SwiftData
import FaunaKit

struct ContentView: View {
    @Environment(MacAppState.self) private var appState
    let onboardingVM: OnboardingVM
    let onRetryLaunch: (() -> Void)?
    /// Surviving-device recovery entry on the retry surface: the launch-time box
    /// read (`RecoverableBoxes.load`, which falls back to the device's own store
    /// when the saved nest is dead) and the click that drops into `nest_recovery`.
    let loadLaunchRecoverableBoxes: (() async -> [String])?
    let onRecoverFromLaunch: (([String]) -> Void)?
    /// `launch-retire-button`: open `nest_retire` over the retry surface.
    let onRetireFromLaunch: (() -> Void)?
    /// The retire page was left after retiring this session's own nest from
    /// `admin-nest`: drop the session (keeping credentials) and re-enter launch.
    let onRetireDroppedSession: (() -> Void)?
    let onUseDifferentNest: (() -> Void)?
    let onRetrySignIn: (() -> Void)?
    let onTrustNestIdentity: (() -> Void)?
    let onAccountIndexStartOver: (() -> Void)?
    let onAccountIndexConfirmStartOver: (() -> Void)?

    init(
        onboardingVM: OnboardingVM,
        onRetryLaunch: (() -> Void)? = nil,
        loadLaunchRecoverableBoxes: (() async -> [String])? = nil,
        onRecoverFromLaunch: (([String]) -> Void)? = nil,
        onRetireFromLaunch: (() -> Void)? = nil,
        onRetireDroppedSession: (() -> Void)? = nil,
        onUseDifferentNest: (() -> Void)? = nil,
        onRetrySignIn: (() -> Void)? = nil,
        onTrustNestIdentity: (() -> Void)? = nil,
        onAccountIndexStartOver: (() -> Void)? = nil,
        onAccountIndexConfirmStartOver: (() -> Void)? = nil
    ) {
        self.onboardingVM = onboardingVM
        self.onRetryLaunch = onRetryLaunch
        self.loadLaunchRecoverableBoxes = loadLaunchRecoverableBoxes
        self.onRecoverFromLaunch = onRecoverFromLaunch
        self.onRetireFromLaunch = onRetireFromLaunch
        self.onRetireDroppedSession = onRetireDroppedSession
        self.onUseDifferentNest = onUseDifferentNest
        self.onRetrySignIn = onRetrySignIn
        self.onTrustNestIdentity = onTrustNestIdentity
        self.onAccountIndexStartOver = onAccountIndexStartOver
        self.onAccountIndexConfirmStartOver = onAccountIndexConfirmStartOver
    }

    var body: some View {
        if appState.retiring != nil, let retireVM = appState.retireVM {
            // `nest_retire` takes the window over in place — over the retry surface
            // or a live admin session — exactly as the wizard host does.
            NestRetireView(vm: retireVM) { sessionDropped in
                appState.retiring = nil
                if sessionDropped { onRetireDroppedSession?() }
            }
            .padding(40)
        } else {
            launchContent
        }
    }

    @ViewBuilder
    private var launchContent: some View {
        switch appState.launchGate {
        case .launching:
            // Shared FaunaKit view, also used by iOS while its launch verdict
            // is pending (priority #2).
            LaunchProgressView()
        case .retrying(let error):
            // Shared FaunaKit view, also used by iOS for its gating case
            // (priority #2).
            LaunchRetryView(
                error: error,
                onRetry: { onRetryLaunch?() },
                onUseDifferentNest: { onUseDifferentNest?() },
                loadRecoverableBoxes: loadLaunchRecoverableBoxes,
                onRecover: { onRecoverFromLaunch?($0) },
                onRetire: { onRetireFromLaunch?() },
                onSwitchAccount: { try await appState.onSwitchAccount?($0, $1) })
        case .needsUpdate(let message):
            // Non-retry "update required" surface — shared FaunaKit view, also
            // used by iOS (priority #2). version-compatibility.md Dim 4.
            LaunchNeedsUpdateView(message: message, onUseDifferentNest: { onUseDifferentNest?() })
        case .signInRefused(let message):
            // `launch_sign_in_refused` — the one terminal surface WITH Retry
            // (`onboarding.md` § App-launch routing, the previously-signed-in
            // row). Shared FaunaKit view, also used by iOS (priority #2).
            LaunchSignInRefusedView(
                message: message,
                onRetry: { onRetrySignIn?() },
                onUseDifferentNest: { onUseDifferentNest?() }
            )
        case .identityChanged(let pinnedHex, let seenHex, let isFork):
            // BLOCKING nest-identity-changed surface — shared FaunaKit view, also used
            // by iOS (priority #2). security.md § Transport trust. Note it
            // takes NO retry callback: a retry cannot change the verdict.
            LaunchIdentityChangedView(
                pinnedHex: pinnedHex,
                seenHex: seenHex,
                isFork: isFork,
                onTrust: { onTrustNestIdentity?() },
                onUseDifferentNest: { onUseDifferentNest?() }
            )
        case .accountLocked:
            // `launch_account_locked` and its `identity_stolen_entry` step —
            // shared FaunaKit view, also used by iOS (priority #2). NO retry, NO
            // fallthrough (ui/sessions.md § The locked surface).
            if let model = appState.lockedLaunch {
                LaunchAccountLockedView(model: model) { successor in
                    try? await appState.onSwitchAccount?(successor, false)
                }
            }
        case .accountIndexUnreadable(let refusal, let confirming, let error):
            // The saved account index is present and unreadable — shared
            // FaunaKit view, also used by iOS (priority #2). NO retry, NO
            // fallthrough: version-compatibility.md § 5 item 9.
            LaunchAccountIndexUnreadableView(
                refusal: refusal,
                confirming: confirming,
                error: error,
                onStartOver: { onAccountIndexStartOver?() },
                onConfirmStartOver: { onAccountIndexConfirmStartOver?() }
            )
        case .ready:
            if appState.isOnboarded {
                MainWindowView()
            } else {
                OnboardingContainerView(vm: onboardingVM)
            }
        }
    }
}

extension ContentView {
    /// The launch surface `body` shows for `appState`, by the name
    /// `fauna_e2e_agent::ROOT_SURFACE_KEY`'s journal carries: the
    /// `fauna_e2e_contract::ROOT_SURFACE_*` names, or the surface's ui.yaml page
    /// (iOS's `ContentView.rootSurfaceName`, android's `rootSurfaceName`, tui's
    /// `LaunchSurface::root_surface_name`). The append wizard's sheet covers the
    /// window, so it reads as the wizard. Kept beside `body` and in its order:
    /// a new branch there is named here.
    @MainActor
    static func rootSurfaceName(_ appState: MacAppState) -> String {
        if appState.isAddingAccount { return "wizard" }
        if appState.retiring != nil, appState.retireVM != nil { return "nest_retire" }
        switch appState.launchGate {
        case .launching: return "launch_progress"
        case .retrying: return "launch_retry"
        case .needsUpdate: return "launch_needs_update"
        case .signInRefused: return "launch_sign_in_refused"
        case .identityChanged: return "launch_identity_changed"
        case .accountLocked: return "launch_account_locked"
        case .accountIndexUnreadable: return "launch_account_index_unreadable"
        case .ready: return appState.isOnboarded ? "app" : "wizard"
        }
    }
}

struct MainWindowView: View {
    @Environment(MacAppState.self) private var appState
    @Environment(FaunaClient.self) private var client: FaunaClient?
    @Environment(ConversationsVM.self) private var conversationsVM
    @Environment(SyncAgentHealthModel.self) private var syncAgentHealth: SyncAgentHealthModel?
    @Environment(CriticalAlertsHost.self) private var criticalAlertsHost: CriticalAlertsHost?
    @Environment(\.modelContext) private var modelContext
    @State private var searchVM = SearchVM()
    /// The window's layout class — FaunaKit's one observer
    /// (`faunaLayoutObserver()` on this window's root).
    @Environment(FaunaLayout.self) private var layout
    // Pin the sidebar column visible **only under the in-process e2e driver** so
    // its `*-tab` rows lay out + `.onAppear` (→ register in the AutomationRegistry).
    // Headless, SwiftUI's adaptive `.balanced` split collapses the sidebar column
    // and its `mainList` rows never appear, so the whole sidebar nav reads as
    // absent in-process (even `admin-tab`, which already carries its automation
    // modifier — the detail column still registers, which is why only sidebar ids
    // were missing). Production keeps `.automatic` (unchanged collapse behavior) —
    // apple-e2e-automation.md § sidebar registration.
    @State private var columnVisibility: NavigationSplitViewVisibility =
        FaunaE2E.isActive ? .all : .automatic

    var body: some View {
        // The conditional global banners (critical alerts, the custody warning,
        // the rules notice, the supervised indicator, the report host) are one
        // full-width strip in REAL layout above the split, never a safe-area
        // inset over it: on macOS an inset applied outside a `NavigationSplitView`
        // never reaches its columns, which then laid out underneath the strip and
        // were covered by it. Each banner is empty (zero height) in the ordinary
        // case. The split view and its whole modifier chain below are this
        // stack's second child, so the screen-time lock overlay covers the split
        // only and the strip stays clickable.
        VStack(spacing: 0) {
        bannerStrip

        Group {
            if layout.layoutClass == .compact {
                compactShell
            } else {
                splitShell
            }
        }
        // The ward's full-screen screen-time lock (family-safety.md § Screen
        // time) — covers the split view only, so the banner strip above it
        // (below) — the supervised-indicator included — stays clickable.
        // Never mounted on the Family page itself: a locked ward must always
        // be able to read who supervises them and what the policy is.
        .overlay {
            if let message = appState.screenTime.lockMessage, appState.selectedSidebar != .family {
                ScreenTimeLockOverlay(message: message)
            }
        }
        // The search field itself is the sidebar column's `SidebarSearchField`
        // (above); its submit is caught here, an ancestor of it.
        .onSubmit(of: .search) {
            Task { await searchVM.search() }
        }
        // Choosing a page leaves Search. The detail pane shows the search
        // results over EVERY page while `hasSearched` (above), so without this a
        // sidebar pick, or a nav to the page already under the overlay, changed
        // nothing on screen. It is the dismissal `SearchResultsView.openResult`
        // already does before it switches pages.
        .onChange(of: appState.selectedSidebar) { dismissSearchForPageChange() }
        .onChange(of: appState.pageNavRequest) { dismissSearchForPageChange() }
        // A `dm-message-withheld-badge` tap opens the Moderation page; the queue
        // reads itself and opens the appeal draft (`PendingAppealStore`).
        .onReceive(NotificationCenter.default.publisher(for: .faunaOpenModerationAppeal)) { _ in
            appState.selectedSidebar = .moderation
        }
        #if DEBUG
        // The e2e `sidebar_set_visible` seam (FaunaMacApp's test-command
        // handler): collapse or restore the sidebar column, so the
        // status-chrome test can witness the indicators' collapsed placement.
        // Compiled out of release (testing.md convention 15).
        .onReceive(NotificationCenter.default.publisher(for: .faunaE2ESidebarVisibility)) { note in
            guard let visible = note.object as? Bool else { return }
            columnVisibility = visible ? .all : .detailOnly
        }
        #endif
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    appState.showSearchBar.toggle()
                } label: {
                    Image(systemName: appState.showSearchBar ? "magnifyingglass.circle.fill" : "magnifyingglass")
                }
                .accessibilityIdentifier(Ids.searchToggleButton)
                .automationActivate(
                    Ids.searchToggleButton,
                    attributes: { ["state": appState.showSearchBar ? "on" : "off"] }
                ) {
                    appState.showSearchBar.toggle()
                }
            }
            // The search bar's toolbar items (submit, type filter, clear) follow
            // `search-toggle-button`. Each `ToolbarItem` stays unconditional —
            // a changing item count crashes NSToolbar (the note above the clear
            // item) — and only its CONTENT swaps to a zero-size placeholder, so
            // a collapsed bar publishes no record for them.
            ToolbarItem(placement: .primaryAction) {
                if appState.showSearchBar {
                    Button {
                        Task { await searchVM.search() }
                    } label: {
                        Image(systemName: "magnifyingglass")
                    }
                    .accessibilityIdentifier(Ids.searchSubmitButton)
                    .automationActivate(Ids.searchSubmitButton) {
                        Task { await searchVM.search() }
                    }
                    // The shared `query_possibility` (`search.md` § Errors & edge
                    // cases): a blank query is disabled with its reason on the
                    // tooltip; `search()` asks it again on Enter.
                    .faunaPossible(searchVM.queryPossibility)
                } else {
                    Color.clear.frame(width: 0, height: 0)
                }
            }
            // `search-type-filter` — one shared mapping applies the token to
            // BOTH search backends (search.md § State & data shape); re-fires
            // the LIVE buffer under the new token; over an empty buffer the shared
            // manager holds the token for the next search instead, so the
            // picker keeps showing what was chosen (search.md § User actions).
            ToolbarItem(placement: .primaryAction) {
                if appState.showSearchBar {
                Picker("", selection: Binding(
                    get: { searchVM.typeFilter },
                    set: { token in Task { await searchVM.search(newTypeFilter: token) } }
                )) {
                    ForEach(FaunaFFISwift.searchTypeFilterOptions(), id: \.self) { token in
                        Text(renderLocalizedText(FaunaFFISwift.searchTypeFilterLabel(token: token))).tag(token)
                    }
                }
                .pickerStyle(.menu)
                .accessibilityIdentifier(Ids.searchTypeFilter)
                .automationSelect(
                    Ids.searchTypeFilter,
                    value: { searchVM.typeFilter }
                ) { token in Task { await searchVM.search(newTypeFilter: token) } }
                } else {
                    Color.clear.frame(width: 0, height: 0)
                }
            }
            // Always include these toolbar items to avoid NSToolbar crash
            // (conditional ToolbarItem count changes during layout cause
            // EXC_BREAKPOINT in -[NSToolbar _insertNewItemWithItemIdentifier:]).
            // Hide them with .opacity + .disabled instead.
            ToolbarItem(placement: .primaryAction) {
                if appState.showSearchBar {
                    Button {
                        searchVM.clear()
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                    }
                    .accessibilityIdentifier(Ids.searchClearButton)
                    .opacity(searchVM.query.isEmpty ? 0 : 1)
                    .disabled(searchVM.query.isEmpty)
                    .automationActivate(
                        Ids.searchClearButton,
                        isEnabled: { !searchVM.query.isEmpty }
                    ) {
                        searchVM.clear()
                    }
                } else {
                    Color.clear.frame(width: 0, height: 0)
                }
            }
            ToolbarItem(placement: .primaryAction) {
                Button {
                    searchVM.cancel()
                } label: {
                    Text(L.common.cancel)
                }
                .accessibilityIdentifier(Ids.searchCancelButton)
                .opacity(searchVM.showsResults ? 1 : 0)
                .disabled(!searchVM.showsResults)
                .automationActivate(
                    Ids.searchCancelButton,
                    isEnabled: { searchVM.showsResults }
                ) {
                    searchVM.cancel()
                }
            }
        }
        // Keyed on the client INSTANCE (`SessionKey`), not `client != nil` (row
        // 384 — uniformity with the iOS fix for the identical race, priority #1).
        // A bare boolean is still right for "the authenticated client can be nil
        // at first appear" (the original reason for this key — a fresh
        // in-process login wires it afterwards, so a bare one-shot `.task` would
        // probe `am-i-admin` against a nil client, fail-closed, and never retry)
        // but it ALSO only flips across a switch's momentary nil phase — a switch
        // whose incoming client lands in the same view-update pass as the
        // outgoing one's teardown never re-fires this task, since `true == true`
        // either side of it. Today macOS is *not observed* hitting this: per the
        // `searchVM.reset()` comment below, `tearDownSessionForSwitch` flips
        // `isOnboarded = false` synchronously with `client = nil`, which unmounts
        // this whole `MainWindowView` and rebuilds it fresh — a remount always
        // re-runs `.task(id:)` regardless of key semantics, incidentally masking
        // the race. That masking is a property of the CURRENT teardown shape, not
        // a guarantee this key relies on, and iOS's identical `client != nil` key
        // was measured losing the race live (its shell stays mounted across a
        // switch) — see `Fauna-iOS/App/ContentView.swift`. `SessionKey` (already
        // the fix for the same bug class on `ConversationsListView`/`ProfileView`)
        // re-fires on ANY client-instance change, nil phase included, so it closes
        // the race without depending on remount-by-accident.
        .task(id: SessionKey(client)) {
            // Restore the persisted last-known supervision snapshot AHEAD of
            // the three live refreshes below (family-safety.md § Content
            // policy, clause 2). Firing at every
            // `client` transition (including the nil teardown phase, e.g. an
            // account switch) is what keeps a departing account's floor from
            // bleeding into the next one's first paint.
            seedSupervisionSnapshot(
                api: client?.api, familyStatus: appState.familyStatus,
                contentPolicy: appState.contentPolicy, screenTime: appState.screenTime)
            if let client {
                await searchVM.configure(api: client.api)
            } else {
                // The nil-client phase of a switch / sign-out: drop the departing
                // account's search (manager, results, typed query) beside its
                // supervision snapshot above. On macOS this is belt-and-braces —
                // `tearDownSessionForSwitch` flips `isOnboarded = false` in the same
                // synchronous run as `client = nil`, which unmounts this whole
                // `MainWindowView` (`.ready && isOnboarded`, above) and the `@State`
                // VM with it — but an in-memory drop that rides a shell teardown is
                // correct only while that teardown is guaranteed
                // (`account-scoping.md` § The scoping taxonomy, the in-memory
                // corollary), and iOS keeps its shell mounted, so both targets carry
                // the same identity-keyed reset.
                searchVM.reset()
            }
            await refreshAdminStatus()
            await appState.familyStatus.refresh(api: client?.api)
            await appState.contentPolicy.refresh(api: client?.api)
            await appState.region.refresh(api: client?.api)
            await appState.screenTime.refresh(api: client?.api)
            await refreshUnreadNotificationCount()
        }
        // Re-pull the admin gate on WS-RPC reconnect so the `admin-tab` row
        // tracks `am-i-admin` after a session re-establishes (mirrors the
        // snapshot re-hydrate other macOS surfaces do). The family gate rides the
        // same trigger, so `family-tab` + `supervised-indicator` also re-resolve
        // after a reconnect — and after a graduation drops the relationship (web
        // re-reads on every connection-state change for exactly this). Also
        // retries the search local-index attach — the first attempt (inside
        // `configure`) can race the login-time `conversationsSession` build, so
        // a reconnect is the natural, already-wired second chance.
        //
        // The reporter-side hide list is a render source on every page, not one
        // page's data, so it re-reads on every store-change notice wherever the
        // user is: another device of this account may have reported or shown
        // something again (tui's `AccountStoreChanged` arm, the same shape).
        .onStoreChange {
            await appState.contentPolicy.resyncReported()
        }
        .onReconnect {
            await refreshAdminStatus(keepingLastAnswer: true)
            await appState.familyStatus.refresh(api: client?.api)
            await appState.contentPolicy.refresh(api: client?.api)
            await appState.region.refresh(api: client?.api)
            await appState.screenTime.refresh(api: client?.api)
            await searchVM.attachLocalIndexIfNeeded()
            await refreshUnreadNotificationCount()
        }
        // The app-global unread count follows every `fauna.notification` push
        // wherever the user is, not only while Notifications is mounted
        // (`notifications.md` § Architectural rules, rule 4).
        .onPushNotification { await refreshUnreadNotificationCount() }
        }
        // No shell that paints by class is on screen once the main window's
        // content leaves (sign-out to onboarding): `layout_class` reads the
        // decided class again.
        .onDisappear { FaunaLayout.shared.painted(nil) }
    }

    /// A compact window (`docs/goal/ui/README.md` § Navigation model): one
    /// pane, a push stack — the status indicators, the search field while the
    /// bar is shown, the page header with its back affordance, the page, and
    /// the bottom bar Conversations / Feed / Contacts / More. No sidebar column
    /// is painted, so each `{page}-tab` is the bar's or the hub's alone.
    private var compactShell: some View {
        @Bindable var searchVM = searchVM
        return VStack(spacing: 0) {
            // The chrome above and below the page keeps its own height: a page
            // whose content asks for more than the window has squeezes itself,
            // never the status indicators to zero area (the walk's
            // painted-text-has-area invariant, measured on Backups 2026-11-21).
            VStack(spacing: 0) {
                statusIndicators
                if appState.showSearchBar {
                    CompactSearchField(query: $searchVM.query) {
                        Task { await searchVM.search() }
                    }
                }
                CompactPageHeader()
            }
            .fixedSize(horizontal: false, vertical: true)
            ZStack {
                switch CompactPage.of(appState) {
                case .hub:
                    MoreHubList(items: MoreHubItem.catalogue()) { openFromHub($0) }
                case .shellRoot(.admin):
                    AdminNavRail()
                case .shellRoot:
                    SettingsNavRail(carriesGatedEntries: true)
                default:
                    pageContent
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .focusRegionAnchor("page")
            Divider()
            // The bar is a compact window's navigation region — `switch_pane`'s
            // `sidebar`, as tui's one-row bar is its sidebar zone in compact.
            CompactTabBar()
                .fixedSize(horizontal: false, vertical: true)
                .focusRegionAnchor("sidebar")
        }
        // The state protocol's `layout_class` names the class once its shell
        // is on screen (`FaunaLayout.painted`), so a driver that waits for the
        // class never drives the shell it replaced.
        .onAppear { FaunaLayout.shared.painted(.compact) }
    }

    /// Open a hub row: its page, pushed over the hub (`more-back-button`
    /// returns). Settings opens on its rail, even when it was the page the hub
    /// covered.
    private func openFromHub(_ item: MoreHubItem) {
        guard let destination = SidebarItem(rawValue: item.id) else { return }
        if destination == .profile { appState.clearProfileTarget("profile-tab") }
        appState.moreHubShown = false
        appState.compactShellAtRoot = true
        appState.selectedSidebar = destination
    }

    /// The sidebar column paints the primary destinations as icons alone.
    private var sidebarIsRail: Bool {
        layout.layoutClass == .medium
            && appState.selectedSidebar != .settings && appState.selectedSidebar != .admin
    }

    /// The selected page — the split view's detail column, or a compact
    /// window's one pane.
    private var pageContent: some View {
        Group {
        if searchVM.showsResults {
            SearchResultsView(vm: searchVM)
        } else {
            switch appState.selectedSidebar {
            case .conversations:
                MacConversationsView()
            case .contacts:
                ContactSplitView()
            case .events:
                EventSplitView()
            case .feed:
                FeedSplitView()
            case .profile:
                MacProfilePane(actorId: appState.profileActorId,
                               homeNestUrl: appState.profileHome)
            case .media:
                MediaSplitView()
            case .backups:
                BackupSplitView()
            case .bridges:
                BridgesSettingsView()
            case .notifications:
                MacNotificationsView()
            case .moderation:
                // The standalone Moderation queue (shared FaunaKit) over
                // `fauna.moderation.actions` — the user's flagged/actioned
                // content + per-row training corrections (moderation.md
                // § Goal). Spam *preferences* stay on Settings → Privacy
                // (`PrivacySettingsView`); the queue consumes them, not hosts.
                ModerationQueueView()
                    .pageTitle(L.settings.moderationPage.title)
            case .settings:
                SettingsShellView()
            case .admin:
                AdminShellView()
            case .family:
                // The shared FaunaKit Family surface (iOS reuses the same
                // view) — family-safety.md § App surface. `navGeneration`
                // makes a RE-navigation to the same page refetch, which the
                // e2e's `reload()`-then-poll loop depends on.
                FamilyView(reloadToken: appState.navGeneration)
                    .pageTitle(L.family.title)
            }
        }
        }
        // The page's overflow (ui/README.md § Offer only what is possible →
        // The three containers), mounted once at the end of every page
        // body; paints nothing while no element is placed one step back.
        .faunaPageOverflow()
        // Recreate the detail view on sidebar change AND on profile-actor
        // change (profile→another's-profile keeps selectedSidebar == .profile,
        // so include the actor id to force a fresh ProfileView + re-fetch).
        .id("\(appState.selectedSidebar.rawValue)|\(appState.profileActorId ?? "")|\(appState.profileHome ?? "")")
        .accessibilityElement(children: .contain)
    }

    /// Every class wider than compact: the sidebar (a narrow icon rail in
    /// medium — `SidebarView`) beside the page.
    private var splitShell: some View {
        @Bindable var state = appState
        @Bindable var searchVM = searchVM
        return NavigationSplitView(columnVisibility: $columnVisibility) {
            // `.focusRegionAnchor("sidebar")` sits on this OUTER ZStack, not
            // directly on `SidebarView`: `SidebarView.body` itself swaps its
            // entire content (`mainList`/`SettingsNavRail`/`AdminNavRail`,
            // `SidebarView.swift`'s own "sidebar-swap" comment) on every
            // selection change, and — measured (2026-08-17, same
            // `test_ui_walk_sweep.py` run that found the `page` race above) —
            // that internal swap raced the walk into Settings the identical
            // way: "no `sidebar` region is mounted" on the FIRST transition
            // that reached it. Same fix, same reason: a ZStack wrapper has no
            // identity of its own tied to `selection`, so the marker riding
            // its `.background()` survives the inner swap untouched.
            //
            // The two always-present status indicators head the sidebar column
            // (`sync-agent.md` § Local agent health — the top of the sidebar, as
            // linux, windows and tui place them), in real layout above the list.
            // They sit in this wrapper, OUTSIDE `SidebarView`, so its wholesale
            // swap to the Settings / Admin rails never takes them away.
            VStack(spacing: 0) {
                if columnVisibility != .detailOnly {
                    statusIndicators
                }
                ZStack {
                    SidebarView(selection: $state.selectedSidebar)
                }
                // `search-query-field` — mounted only while the search bar is
                // shown (`search-toggle-button`, `AppState.showSearchBar`), so
                // the toggle really collapses it, record included. On this inner
                // ZStack, never on the outer column VStack: the branch swap
                // rebuilds only the list, and the `sidebar` focus-region marker
                // riding the VStack survives it (the race described above).
                .modifier(SidebarSearchField(
                    shown: appState.showSearchBar, query: $searchVM.query))
            }
            .focusRegionAnchor("sidebar")
            // A medium window's primary nav is a narrow icon rail
            // (ui/README.md § Navigation model); the shells' rails keep their
            // labels, a list of sub-pages being unreadable as glyphs.
            .navigationSplitViewColumnWidth(
                min: sidebarIsRail ? 52 : 180,
                ideal: sidebarIsRail ? 60 : 220,
                max: sidebarIsRail ? 72 : 320)
        } detail: {
            VStack(spacing: 0) {
            // With the sidebar column collapsed the indicators move here, to the
            // detail column's top, in real layout: `connection-status` is always
            // visible (transport.md § Connection-status indicator), never nowhere.
            if columnVisibility == .detailOnly {
                statusIndicators
            }
            // `.focusRegionAnchor("page")` sits on this OUTER ZStack, not on the
            // `.id()`-reset Group below: `switch_pane`'s marker must survive a
            // sidebar-selection change, but the Group's `.id()` deliberately
            // tears the whole subtree down and rebuilds it on every switch (see
            // its own comment) — measured (2026-08-17, first real
            // `test_ui_walk_sweep.py --walk-sweep --app macos` run) to race the
            // walk: the first post-login navigation hit `switch_pane` before
            // the freshly-recreated marker had re-registered, "no `page` region
            // is mounted". A ZStack wrapper has no `.id()` of its own, so its
            // identity — and the marker riding its `.background()` — survives
            // the inner reset untouched, while the reconciliation crash fix
            // below is unaffected (still applies to the same Group).
            ZStack {
            // Force SwiftUI to recreate the detail view (and its toolbar items)
            // on every sidebar selection change. Without .id(), AppKit tries to
            // reconcile toolbar items across different detail views during the
            // transition, which crashes in -[NSToolbar _insertNewItemWithItemIdentifier:].
            pageContent
            }
            .focusRegionAnchor("page")
            }
        }
        .navigationSplitViewStyle(.balanced)
        // The split shell paints every class above compact; it names the one
        // on screen when it appears and on each move between those classes
        // (`FaunaLayout.painted`; the compact shell names its own).
        .onAppear { FaunaLayout.shared.painted(layout.layoutClass) }
        .onChange(of: layout.layoutClass) { _, now in
            if now != .compact { FaunaLayout.shared.painted(now) }
        }
    }

    /// The two always-present status indicators, one block: the nest link
    /// (`connection-status`) over the local agent's health (`sync-agent-status`,
    /// `sync-agent.md` § Local agent health). Mounted at the top of the sidebar
    /// column, or of the detail column while the sidebar is collapsed — exactly
    /// one of the two at a time, so neither id is ever duplicated.
    private var statusIndicators: some View {
        VStack(spacing: 0) {
            ConnectionStatusBar(client: client, alignment: .leading)
            SyncAgentStatusBar(model: syncAgentHealth)
        }
    }

    /// The conditional global banners, top to bottom by severity; every one is
    /// absent (zero height) in the ordinary case.
    @ViewBuilder
    private var bannerStrip: some View {
        VStack(spacing: 0) {
            // Highest-severity global chrome — deliberately above every
            // other banner (critical-alerts.md § Severity bar).
            CriticalAlertsBanner(host: criticalAlertsHost)
            // The off-box-recovery custody warning — shown only when the launch glue
            // couldn't confirm custody; tap-to-dismiss.
            RecoveryCustodyBanner(session: appState.session)
            // A post-claim serving-enablement step the nest refused for good,
            // said on the page the person is on (onboarding.md § 3b); tap-to-
            // dismiss.
            ServingEnablementRefusalBanner(session: appState.session)
            // The one-line changed-rules notice (nest-rules.md § Acceptance
            // at joining, and a change of rules): names the nest; a tap opens
            // Settings → Status, whose rules surface clears it.
            NestRulesChangedNotice(nestRules: appState.region.nestRules) {
                appState.selectedSidebar = .settings
                appState.selectedSettingsPage = .status
            }
            // The global `supervised-indicator` (family-safety.md § Client
            // surface — permanent, non-dismissable chrome on EVERY page for a
            // supervised account). It lives here, above the split, and NOT in
            // the sidebar: the Settings and Admin shells swap the sidebar out
            // in place, so a sidebar-hosted indicator would vanish on exactly
            // the pages a supervised user is most likely to visit. (Linux uses
            // its header bar for the same reason.)
            SupervisedIndicatorBar(store: appState.familyStatus) {
                appState.selectedSidebar = .family
            }
            // The shared report sheet + its acknowledgement
            // (moderation.md § User-initiated reporting): ONE host over
            // every page, because the three verbs (feed ⋯, message ⋯, an
            // OTHER profile) live on different pages and a report filed from
            // a card the reporter-side hide then replaces must still
            // paint its `report-status` somewhere that survives it.
            ReportHost()
        }
    }

    /// `keepingLastAnswer` is the reconnect re-read: a failed read moves nothing.
    /// The login/identity read starts from "not admin".
    private func refreshAdminStatus(keepingLastAnswer: Bool = false) async {
        appState.isAdmin = await FaunaClient.refreshAdminStatus(
            client: client, lastAnswer: keepingLastAnswer && appState.isAdmin)
    }

    /// `search-cancel-button`'s own act, taken when the user chooses a page.
    private func dismissSearchForPageChange() {
        if searchVM.showsResults { searchVM.cancel() }
    }

    /// The in-flight clause: a read still suspended when the session changes
    /// returns for the OUTGOING client and must not land on the incoming one.
    private func refreshUnreadNotificationCount() async {
        let asked = client
        guard let count = await FaunaClient.fetchUnreadNotificationCount(client: asked),
              !Task.isCancelled, asked === client else { return }
        appState.notificationsUnreadCount = count
    }
}

/// `search-query-field` on macOS: the sidebar `.searchable`, attached only while
/// the search bar is shown (`search-toggle-button`, ui.yaml `search-bar`), so a
/// collapsed bar paints no field and publishes no record.
///
/// `.searchable(placement: .toolbar)` crashes on macOS 26 during page
/// transitions — AppKit's NSToolbar throws EXC_BREAKPOINT in
/// `_insertNewItemWithItemIdentifier` when the detail view changes — so the
/// field stays `.sidebar`, embedded in the sidebar column, never the NSToolbar.
/// `.searchable(isPresented:)` would not do here: on macOS it moves focus, it
/// never removes the field.
private struct SidebarSearchField: ViewModifier {
    let shown: Bool
    @Binding var query: String

    func body(content: Content) -> some View {
        if shown {
            content
                .searchable(text: $query, placement: .sidebar,
                            prompt: L.searchPage.searchMessages)
                .accessibilityIdentifier(Ids.searchQueryField)
                .automationField(Ids.searchQueryField, text: $query)
        } else {
            content
        }
    }
}
