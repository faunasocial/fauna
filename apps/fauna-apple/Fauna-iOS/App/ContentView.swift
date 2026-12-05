import SwiftUI
import FaunaKit

struct ContentView: View {
    @Environment(AppState.self) private var appState
    let onboardingVM: OnboardingVM

    /// Whether the Fauna Kids gate replaces the shell: anything but eligible
    /// (ineligible shows the refusal, unknown the bare frame); always `false`
    /// outside the kids target, so the other builds never reach the gate.
    private var kidsIneligible: Bool {
        #if FAUNA_KIDS
        appState.familyStatus.kidsEligibility != .eligible
        #else
        false
        #endif
    }

    /// Whether a `nest_retire` entry is in flight — always `false` in the Fauna
    /// Kids build, which compiles the retire surface (and `RetireEntry`) out with
    /// the rest of nest setup.
    private var retiring: Bool {
        #if FAUNA_KIDS
        false
        #else
        appState.retiring != nil
        #endif
    }

    /// `launch-retire-button`'s act — `nil` in the Fauna Kids build, which hides
    /// the button with the rest of nest setup.
    private var retireFromLaunch: (() -> Void)? {
        #if FAUNA_KIDS
        nil
        #else
        { appState.onRetireFromLaunch?() }
        #endif
    }

    @ViewBuilder
    private var retirePage: some View {
        #if !FAUNA_KIDS
        if let vm = appState.retireVM {
            NestRetireView(vm: vm) { sessionDropped in
                appState.retiring = nil
                if sessionDropped { appState.onRetireDroppedSession?() }
            }
        }
        #endif
    }

    var body: some View {
        if let changed = appState.identityChanged {
            // BLOCKING: the nest's pinned deployment identity changed, or a pinned nest
            // can no longer prove any identity (the shared machine's
            // `LaunchPhase::IdentityChanged`; security.md § Transport trust —
            // the SSH `known_hosts` model). Checked FIRST, ahead of every other surface:
            // this is a possible-MITM signal, so nothing else may render over it. No retry
            // CTA — a retry cannot change the verdict and must never silently re-pin. The
            // session was already torn down (`leaveAuthenticatedSession`), so there is no
            // authenticated UI behind this to leak through.
            //
            // Shared FaunaKit view, also used by macOS (priority #2).
            LaunchIdentityChangedView(
                pinnedHex: changed.pinnedHex,
                seenHex: changed.seenHex,
                isFork: changed.isFork,
                onTrust: { appState.onTrustNestIdentity?() },
                onUseDifferentNest: { appState.onUseDifferentNest?() }
            )
        } else if let refusal = appState.accountIndexRefusal {
            // The saved account index is present and unreadable (the machine's
            // terminal `Offline{transient:false}` carrying
            // `account_index_refusal`). Checked at the SAME tier as
            // `identityChanged` above — both are terminal, blocking,
            // retry-less verdicts with no cached-session fallback (the
            // optimistic entry, if any, was already torn down by
            // `leaveAuthenticatedSession()`). NO retry, NO fallthrough:
            // version-compatibility.md § 5 item 9. Shared FaunaKit view, also
            // used by macOS (priority #2).
            LaunchAccountIndexUnreadableView(
                refusal: refusal,
                confirming: appState.accountIndexConfirming,
                onStartOver: { appState.onAccountIndexStartOver?() },
                onConfirmStartOver: { appState.onAccountIndexConfirmStartOver?() }
            )
        } else if let model = appState.accountLocked {
            // The account is locked (the machine's terminal `Offline{transient:false}`
            // carrying `locked_until_secs`): `launch_account_locked` and its
            // `identity_stolen_entry` step. NO retry, NO fallthrough
            // (ui/sessions.md § The locked surface). Ahead of the generic
            // needs-update surface, which would paint a dead end over it.
            // Shared FaunaKit view, also used by macOS (priority #2).
            LaunchAccountLockedView(model: model) { successor in
                try? await appState.onSwitchAccount?(successor, false)
            }
        } else if let message = appState.signInRefusedMessage {
            // The saved nest no longer signs this identity in (the machine's
            // terminal `Offline{transient:false}` carrying `sign_in_refused`):
            // `launch_sign_in_refused`, the one terminal surface WITH Retry.
            // Checked ahead of the generic needs-update surface, whose "update
            // your nest" framing misstates the problem. Shared FaunaKit view,
            // also used by macOS (priority #2).
            LaunchSignInRefusedView(
                message: message,
                onRetry: { appState.onRetrySignIn?() },
                onUseDifferentNest: { appState.onUseDifferentNest?() }
            )
        } else if let message = appState.needsUpdateMessage {
            // The nest authoritatively reported it is outdated, the secret is invalid, or
            // the account is locked (the machine's terminal `Offline{transient:false}`).
            // Non-retry "update required" surface — version-compatibility.md Dim 4 /
            // onboarding.md § App-launch routing. iOS enters optimistically, so this
            // overlays the main UI rather than gating before it (no launch gate).
            LaunchNeedsUpdateView(
                message: message,
                onUseDifferentNest: { appState.onUseDifferentNest?() }
            )
        } else if appState.launchPending {
            // The launch verdict is still out and the optimistic entry did not
            // enter (`AppState.launchPending`): neither the wizard's default
            // `identity_choice` nor the tabs are known to be right yet. The
            // shared FaunaKit `launch_progress` spinner, as macOS (priority #2).
            LaunchProgressView()
        } else if retiring {
            // `nest_retire` takes the shell over in place, as the wizard host does
            // (`nest-retirement.md` § Layout & flow) — over `launch_retry` (no
            // session, so ahead of the wizard below) or the live admin session.
            retirePage
        } else if let error = appState.launchRetryError {
            // `launch_retry`: a transient verdict on a launch that entered no
            // session, or an entered one left because its nest may be lost
            // (`AppState.launchRetryError`). Without it the wizard's default
            // `identity_choice` paints over the identity the store holds. Shared
            // FaunaKit view, also used by macOS (priority #2).
            LaunchRetryView(
                error: error,
                onRetry: { appState.onRetryLaunch?() },
                onUseDifferentNest: { appState.onUseDifferentNest?() },
                loadRecoverableBoxes: { await RecoverableBoxes.loadForServedAccount() },
                onRecover: { appState.onRecoverFromLaunch?($0) },
                onRetire: retireFromLaunch,
                onSwitchAccount: { try await appState.onSwitchAccount?($0, $1) })
        } else if appState.isOnboarding {
            WelcomeView(vm: onboardingVM)
        } else if kidsIneligible {
            // The Fauna Kids build refuses an account that is not supervised
            // (`account-age-band.md` § The account age band, kids-app bullet,
            // item (3)): one explanatory surface with a sign-out replaces the
            // whole shell unless the shared three-way `kidsAppEligibility` says
            // eligible (unknown shows the frame without the message), re-read
            // with every family status read (`MainTabView`'s refreshes), so a
            // graduated account lands here at its next read. Android twin:
            // `KidsIneligibleScreen`.
            #if FAUNA_KIDS
            KidsIneligibleGate()
            #endif
        } else if appState.inAdmin {
            // Admin is a top-level nav peer, not nested under Settings: the shell
            // shows in place of the main TabView and `admin-nav-back` exits to the
            // primary view (admin.md § Navigation model, the 2026-06-07 correction).
            // ⚠ Because it REPLACES the tab shell, the global chrome has to be
            // applied here too — see `GlobalChrome`.
            AdminShellView().modifier(GlobalChrome())
        } else {
            MainTabView().modifier(GlobalChrome())
        }
    }
}

extension ContentView {
    /// The launch surface `body` shows for `appState`, by the name
    /// `fauna_e2e_agent::ROOT_SURFACE_KEY`'s journal carries: the
    /// `fauna_e2e_contract::ROOT_SURFACE_*` names, or the surface's ui.yaml page
    /// (macOS's `ContentView.rootSurfaceName`, android's `rootSurfaceName`, tui's
    /// `LaunchSurface::root_surface_name`). The append wizard's sheet covers the
    /// shell, so it reads as the wizard. Kept beside `body` and in its order: a
    /// new branch there is named here.
    @MainActor
    static func rootSurfaceName(_ appState: AppState) -> String {
        if appState.isAddingAccount { return "wizard" }
        if appState.identityChanged != nil { return "launch_identity_changed" }
        if appState.accountIndexRefusal != nil { return "launch_account_index_unreadable" }
        if appState.accountLocked != nil { return "launch_account_locked" }
        if appState.signInRefusedMessage != nil { return "launch_sign_in_refused" }
        if appState.needsUpdateMessage != nil { return "launch_needs_update" }
        if appState.launchPending { return "launch_progress" }
        #if !FAUNA_KIDS
        if appState.retiring != nil { return "nest_retire" }
        #endif
        if appState.launchRetryError != nil { return "launch_retry" }
        if appState.isOnboarding { return "wizard" }
        #if FAUNA_KIDS
        if appState.familyStatus.kidsEligibility != .eligible { return "kids_ineligible" }
        #endif
        return "app"
    }
}

#if FAUNA_KIDS
/// Mounts FaunaKit's `KidsIneligibleView` with the iOS sign-out re-root, the
/// same one Settings → Account runs (`SettingsView`'s `onAccountReset`).
private struct KidsIneligibleGate: View {
    @Environment(AppState.self) private var appState
    @Environment(FaunaClient.self) private var client: FaunaClient?
    @State private var watchManager = IOSWatchConnectivityManager()

    var body: some View {
        KidsIneligibleView(
            session: appState.session,
            showMessage: appState.familyStatus.kidsEligibility == .ineligible,
            readFailed: appState.familyStatus.kidsReadFailedWhileUnknown
        ) {
            appState.onSignOut?()
            watchManager.sendSignOut()
            appState.isOnboarding = true
            // The gate replaced `MainTabView`, whose refresh would have dropped the
            // departing account's verdict: clear it here so the next sign-in starts
            // from "no read yet", not a stale refusal.
            Task { @MainActor in await appState.familyStatus.refresh(api: nil) }
        }
        .task { watchManager.activate() }
        // `MainTabView`'s own seed and family read are NOT mounted while this gate
        // stands, so the gate drives the answer it is waiting on: seed from the
        // account's persisted snapshot, then read — an unknown answer would
        // otherwise never resolve. Once eligible, `MainTabView` takes over.
        .task(id: SessionKey(client)) {
            seedSupervisionSnapshot(
                api: client?.api, familyStatus: appState.familyStatus,
                contentPolicy: appState.contentPolicy, screenTime: appState.screenTime)
            await appState.familyStatus.refresh(api: client?.api)
        }
        .onReconnect { await appState.familyStatus.refresh(api: client?.api) }
    }
}
#endif

/// The global chrome `ui.yaml`'s `global` section mandates on **every
/// authenticated page** — `critical-alerts`, `connection-status` and
/// `supervised-indicator` (ui.yaml § global: *"Every element listed here MUST be
/// present on every authenticated page in all 7 apps"*; `transport.md`
/// § Connection-status indicator; `family-safety.md` § App surface).
///
/// **Why this is a modifier rather than an inset inside `MainTabView`.** It used
/// to hang off `MainTabView`'s `TabView` — its comment even claimed it was
/// "pinned to the app root", which it was not. iOS renders `AdminShellView()`
/// *in place of* the tab shell (unlike macOS, where admin is a sidebar
/// selection inside the same window shell and the chrome survives by
/// construction), so entering admin silently dropped all of it: no connection
/// indicator, no critical-alert banner, and no supervised indicator for a
/// supervised account. `test_offline_gate.py::test_the_admin_plane_desensitizes_with_no_nest`
/// skipped on iOS for exactly this reason while passing on macOS — the skip was
/// the only symptom, which is why this survived so long.
///
/// Applied to every authenticated branch, so a future shell that also replaces
/// the tab view inherits the chrome by taking this modifier.
private struct GlobalChrome: ViewModifier {
    @Environment(AppState.self) private var appState
    @Environment(FaunaClient.self) private var client: FaunaClient?
    #if !FAUNA_KIDS
    @Environment(CriticalAlertsHost.self) private var criticalAlertsHost: CriticalAlertsHost?
    #endif

    func body(content: Content) -> some View {
        // The chrome is laid out FOR REAL above the content — a
        // `VStack { strip; content }` — never a `.safeAreaInset(edge: .top)`:
        // an inset on the shell never reaches the tab stacks' navigation
        // bars, whose inline titles then drew under `connection-status`
        // (`test_apple_chrome_occlusion.py` measured the strip over
        // `page-heading`). Laid out this way, a banner appearing later
        // resizes the content's frame, so every stack re-lays out against it.
        VStack(spacing: 0) {
            chromeStrip
            content
            // The ward's full-screen screen-time lock (family-safety.md §
            // Screen time) — covers the content only, never the strip above,
            // so the supervised-indicator there stays tappable. Never mounted
            // on the Family page itself (the only route apple's More-stack Family page has): a locked
            // ward must always be able to read who supervises them and what
            // the policy is. Lives at this GlobalChrome level (not
            // `MainTabView` alone) for the same reason the banners above do —
            // it must survive the admin shell replacing the tab view too.
            .overlay {
                if let message = appState.screenTime.lockMessage,
                    appState.moreSelectedView != "family"
                {
                    ScreenTimeLockOverlay(message: message)
                }
            }
        }
    }

    @ViewBuilder
    private var chromeStrip: some View {
        VStack(spacing: 0) {
            // Highest-severity global chrome — deliberately above every
            // other banner (critical-alerts.md § Severity bar).
            #if !FAUNA_KIDS
            CriticalAlertsBanner(host: criticalAlertsHost)
            #endif
            // The off-box-recovery custody warning rides just above the connection bar —
            // shown only when the launch glue couldn't confirm custody;
            // tap-to-dismiss.
            RecoveryCustodyBanner(session: appState.session)
            // A post-claim serving-enablement step the nest refused for good,
            // said on the page the person is on (onboarding.md § 3b); tap-to-
            // dismiss.
            ServingEnablementRefusalBanner(session: appState.session)
            ConnectionStatusBar(client: client)
            // The one-line changed-rules notice (nest-rules.md § Acceptance
            // at joining, and a change of rules): names the nest; a tap opens
            // Settings → Status, whose rules surface clears it.
            NestRulesChangedNotice(nestRules: appState.region.nestRules) {
                appState.inAdmin = false
                appState.selectedTab = "more"
                appState.moreSelectedView = "settings"
                appState.selectedSettingsPage = .status
            }
            // The global `supervised-indicator` (family-safety.md § App
            // surface — permanent, non-dismissable chrome on every page for
            // a supervised account). Tapping it opens the Family page in the
            // More stack, the same destination the gated in-Settings
            // `family-tab` entry reaches. Mirrors the macOS placement.
            SupervisedIndicatorBar(store: appState.familyStatus) {
                // Leaving admin is part of the navigation: the Family page
                // lives in the More stack, which the admin shell replaces,
                // so without this the tap would appear to do nothing.
                // A no-op when the tab shell is already showing.
                appState.inAdmin = false
                appState.selectedTab = "more"
                appState.moreSelectedView = "family"
            }
            // The shared report sheet + its acknowledgement
            // (moderation.md § User-initiated reporting): ONE host over
            // every page — and over the admin shell too, since this chrome
            // survives it — so a report filed from a card the
            // reporter-side hide then replaces still paints `report-status`.
            ReportHost()
        }
    }
}

struct MainTabView: View {
    @Environment(AppState.self) private var appState
    @Environment(FaunaClient.self) private var client: FaunaClient?
    /// FaunaKit's one observer of the window (`FaunaLayout`): the class picks
    /// the navigation shape (docs/goal/ui/README.md § Navigation model) — an
    /// iPhone answers compact, an iPad window medium and wider.
    @Environment(FaunaLayout.self) private var layout
    // No `CriticalAlertsHost` here — the critical-alerts banner moved out with
    // the rest of the global chrome (see `GlobalChrome`).
    #if !FAUNA_KIDS
    @State private var searchVM = SearchVM()
    @FocusState private var searchFieldFocused: Bool
    #endif

    /// Every destination of a wider class's rail or sidebar: the bar's
    /// primaries, then the More hub's catalogue — the same shared FaunaKit
    /// lists compact paints, so a selection keeps its destination across a
    /// class change.
    #if FAUNA_KIDS
    private static let wideItems = MoreHubItem.primary(includeFeed: false)
        + MoreHubItem.catalogue(includeBridges: false)
    #else
    private static let wideItems = MoreHubItem.primary() + MoreHubItem.catalogue()
    #endif

    var body: some View {
        navigationShell
        .accessibilityIdentifier(Ids.mainTabView)
        // Widening a window that shows the hub's root list lands on the
        // primary view: wider classes carry the hub's destinations in the
        // sidebar and have no hub (tui's widening rule, the same one).
        .onChange(of: layout.layoutClass, initial: true) { _, newClass in
            leaveHubRootIfWide(newClass)
        }
        .onChange(of: appState.moreSelectedView) { _, _ in
            leaveHubRootIfWide(layout.layoutClass)
        }
        // A `dm-message-withheld-badge` tap opens the Moderation page (a More entry);
        // the queue reads itself and opens the appeal draft (`PendingAppealStore`).
        .onReceive(NotificationCenter.default.publisher(for: .faunaOpenModerationAppeal)) { _ in
            appState.inAdmin = false
            appState.selectedTab = "more"
            appState.moreSelectedView = "moderation"
        }
        // Presence marker: the authenticated-root container many tests assert via
        // is_visible("main-tab-view") to confirm "logged in / on the main UI"
        // (iOS-only; desktop checks feed visibility instead).
        .automationValue(Ids.mainTabView, text: { "" })
        // Each tab's NavigationStack lays out its large title against the safe
        // area present when it FIRST appears; MainTabView appears before the
        // authed-launch task can set `recoveryCustodyWarning`, so the banner
        // appears in `GlobalChrome`'s strip asynchronously (found + screenshot-
        // verified 2026-07-20, when the strip was still a top safeAreaInset and
        // the already-laid-out large titles never re-measured against it). The
        // strip is real layout now, so the shell's frame shrinks with it; the
        // re-key on the banner's presence is kept so every tab's NavigationStack
        // also redoes its initial layout pass on that (rare, typically
        // once-per-session) transition.
        .id(appState.session.recoveryCustodyWarning != nil)
        #if !FAUNA_KIDS
        .safeAreaInset(edge: .top) {
            if appState.showSearchBar {
                HStack(spacing: 8) {
                    HStack(spacing: 6) {
                        Image(systemName: "magnifyingglass")
                            .foregroundStyle(.secondary)
                        TextField(L.searchPage.searchMessages, text: $searchVM.query)
                            .textFieldStyle(.plain)
                            .autocorrectionDisabled()
                            .textInputAutocapitalization(.never)
                            .focused($searchFieldFocused)
                            .accessibilityIdentifier(Ids.searchQueryField)
                            .automationField(Ids.searchQueryField, text: $searchVM.query)
                            .onSubmit {
                                Task { await searchVM.search() }
                            }
                        if !searchVM.query.isEmpty {
                            Button {
                                searchVM.clear()
                            } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier(Ids.searchClearButton)
                            .automationActivate(Ids.searchClearButton) { searchVM.clear() }
                        }
                    }
                    .padding(8)
                    .background(.bar)
                    .clipShape(RoundedRectangle(cornerRadius: 10))

                    Button(L.common.search) {
                        Task { await searchVM.search() }
                    }
                    .accessibilityIdentifier(Ids.searchSubmitButton)
                    .automationActivate(Ids.searchSubmitButton) { Task { await searchVM.search() } }
                    // The shared `query_possibility` (`search.md` § Errors &
                    // edge cases): a blank query is disabled with its reason as
                    // the hint; `search()` asks it again on the keyboard submit.
                    .faunaPossible(searchVM.queryPossibility)

                    Button(L.common.cancel) { cancelSearch() }
                    .accessibilityIdentifier(Ids.searchCancelButton)
                    .automationActivate(Ids.searchCancelButton) { cancelSearch() }
                }
                .padding(.horizontal)
                .padding(.vertical, 8)
                .background(.bar)
                .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        // The global chrome (connection-status, critical-alerts,
        // supervised-indicator) is NOT applied here: it hangs off every
        // authenticated shell branch via `GlobalChrome`, so the admin shell —
        // which replaces this tab view outright — keeps it too.
        .toolbar {
            ToolbarItem(placement: .navigationBarTrailing) {
                Button {
                    toggleSearchBar()
                } label: {
                    Image(systemName: "magnifyingglass")
                }
                .accessibilityIdentifier(Ids.searchToggleButton)
                .automationActivate(Ids.searchToggleButton) { toggleSearchBar() }
            }
        }
        .overlay {
            if searchVM.showsResults {
                SearchResultsView(vm: searchVM)
                    .background(.background)
            }
        }
        #endif
        // Keyed on the client INSTANCE (`SessionKey`), not `client != nil`: a bare
        // boolean is still right for "the authenticated client can be nil at first
        // appear" (the original reason for this key — a fresh in-process login
        // wires it afterwards, so a bare one-shot `.task` would probe
        // `fauna.family.status`/`am-i-admin` against a nil client, fail closed, and
        // never retry) but it ALSO only flips across a switch's momentary nil
        // phase — a switch whose incoming client lands in the same view-update
        // pass as the outgoing one's teardown never re-fires this task, since
        // `true == true` either side of it. Measured live: the
        // [admin-gate] log showed the SECOND `FaunaClient` build right after an
        // in-session switch with no matching `am_i_admin=` line ever following
        // it, so `appState.isAdmin` (and the family/content-policy/screen-time
        // refreshes below) silently kept serving the OUTGOING account's verdict.
        // iOS is exposed to this because `tearDownSessionForSwitch` leaves
        // `MainTabView` mounted across a switch — no remount to force a fresh
        // task — see the `searchVM.reset()` comment below. `SessionKey` (already
        // the fix for the identical class of bug on `ConversationsListView`/
        // `ProfileView`) re-fires on ANY client-instance change, nil phase
        // included, so it closes the race without relying on view-identity churn.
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
            #if !FAUNA_KIDS
            if let client {
                await searchVM.configure(api: client.api)
            } else {
                // The nil-client phase of a switch / sign-out: drop the departing
                // account's search (manager, results, typed query) beside its
                // supervision snapshot above. This is the drop that actually runs on
                // iOS: `tearDownSessionForSwitch` leaves `MainTabView` — and this
                // `@State` VM — mounted (no launch gate; `isOnboarding = false` stays
                // on the same root branch), so without it the previous account's
                // results stay on screen through the gap and, if the next account's
                // first manager build throws, permanently (`account-scoping.md`
                // § The scoping taxonomy, the "reused shell" case). macOS carries the
                // same reset for uniformity.
                searchVM.reset()
            }
            #endif
            await refreshAdminStatus()
            await appState.familyStatus.refresh(api: client?.api)
            await appState.contentPolicy.refresh(api: client?.api)
            await appState.region.refresh(api: client?.api)
            await appState.screenTime.refresh(api: client?.api)
            await refreshUnreadNotificationCount()
        }
        // Re-resolve the family gates on WS-RPC reconnect — and so the surfaces
        // drop after a graduation ends the relationship. Also retries the search
        // local-index attach (mirrors macOS — the first attempt inside `configure`
        // can race the login-time `conversationsSession` build).
        //
        // The reporter-side hide list re-reads on every store-change notice
        // wherever the user is (mirrors macOS and tui's `AccountStoreChanged`
        // arm): another device of this account may have reported or shown
        // something again.
        .onStoreChange {
            await appState.contentPolicy.resyncReported()
        }
        .onReconnect {
            await refreshAdminStatus(keepingLastAnswer: true)
            await appState.familyStatus.refresh(api: client?.api)
            await appState.contentPolicy.refresh(api: client?.api)
            await appState.region.refresh(api: client?.api)
            await appState.screenTime.refresh(api: client?.api)
            #if !FAUNA_KIDS
            await searchVM.attachLocalIndexIfNeeded()
            #endif
            await refreshUnreadNotificationCount()
        }
        // The app-global unread count follows every `fauna.notification` push
        // wherever the user is, not only while Notifications is mounted
        // (`notifications.md` § Architectural rules, rule 4) — the macOS shape.
        .onPushNotification { await refreshUnreadNotificationCount() }
    }

    /// The navigation shape by class (docs/goal/ui/README.md § Navigation
    /// model → *Navigation shape per class*): compact paints the bottom bar
    /// Conversations / Feed / Contacts / More and the More hub; medium a
    /// narrow icon rail, expanded and large the labelled sidebar, each carrying
    /// every destination beside the page. Both read and write the same
    /// `selectedTab` / `moreSelectedView`, so the selection survives an iPad
    /// split-screen resize that crosses a class.
    @ViewBuilder
    private var navigationShell: some View {
        if layout.layoutClass == .compact {
            tabShell
        } else {
            sidebarShell
        }
    }

    private var tabShell: some View {
        @Bindable var appState = appState
        return TabView(selection: $appState.selectedTab) {
            // Unified conversations tab — 1:1 chats, MLS group threads, and
            // email-shaped threads all live here (no separate Groups tab).
            ConversationsListView(reloadToken: appState.navGeneration)
                .faunaPageOverflow()
                .compactBarHidden(layout.hidesCompactBar)
                .tabItem { Label(L.conversations.list.title, systemImage: "bubble.left.and.bubble.right") }
                .tag("conversations")
            #if !FAUNA_KIDS
            FeedListView()
                .faunaPageOverflow()
                .compactBarHidden(layout.hidesCompactBar)
                .tabItem { Label(L.common.feed, systemImage: "antenna.radiowaves.left.and.right") }
                .tag("feed")
            #endif
            ContactsView()
                .faunaPageOverflow()
                .compactBarHidden(layout.hidesCompactBar)
                .tabItem { Label(L.common.contacts, systemImage: "person.2") }
                .tag("contacts")
            MoreView()
                .faunaPageOverflow()
                .compactBarHidden(layout.hidesCompactBar)
                .tabItem { Label(L.common.more, systemImage: "ellipsis") }
                .tag("more")
        }
        // The tab-bar items, `{page}-tab` as on every other app's page nav (the
        // macOS sidebar rows included): registered here on the tab view, which is
        // on screen whenever the bar is, so a registry walk sees all four whichever
        // tab is showing. Each performs the selection a tap on the bar performs.
        // Each publishes `state` on for the tab in force (off for the rest), the
        // one-of-N current-choice signal every app's page nav carries: re-choosing
        // the tab in force changes nothing by design and reads as such.
        // Tests may still jump straight to a page via the state protocol
        // (applyNavPatch); these serve a journey that walks the page nav. The
        // wider classes register the same `{page}-tab` ids on their sidebar rows
        // (`FaunaNavSidebar`), and have no `more-tab`.
        .automationActivate(
            Ids.conversationsTab,
            attributes: { ["state": appState.selectedTab == "conversations" ? "on" : "off"] }
        ) { appState.selectedTab = "conversations" }
        #if !FAUNA_KIDS
        .automationActivate(
            Ids.feedTab,
            attributes: { ["state": appState.selectedTab == "feed" ? "on" : "off"] }
        ) { appState.selectedTab = "feed" }
        #endif
        .automationActivate(
            Ids.contactsTab,
            attributes: { ["state": appState.selectedTab == "contacts" ? "on" : "off"] }
        ) { appState.selectedTab = "contacts" }
        .automationActivate(
            Ids.moreTab,
            attributes: { ["state": appState.selectedTab == "more" ? "on" : "off"] }
        ) { appState.selectedTab = "more" }
    }

    /// Medium and wider: the shared FaunaKit rail or sidebar beside the page.
    private var sidebarShell: some View {
        HStack(spacing: 0) {
            FaunaNavSidebar(
                items: Self.wideItems,
                selection: appState.selectedTab == "more" ? appState.moreSelectedView : appState.selectedTab,
                rail: layout.layoutClass == .medium
            ) { openWide($0) }
            Divider()
            widePage
                .faunaPageOverflow()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private var widePage: some View {
        switch appState.selectedTab {
        case "conversations":
            ConversationsListView(reloadToken: appState.navGeneration)
        #if !FAUNA_KIDS
        case "feed":
            FeedListView()
        #endif
        case "contacts":
            ContactsView()
        default:
            MoreView()
        }
    }

    /// A sidebar row: a primary selects its tab; any other destination is the
    /// More stack's, opened the way the hub's row opens it.
    private func openWide(_ item: MoreHubItem) {
        if MoreHubItem.primary().contains(where: { $0.id == item.id }) {
            appState.selectedTab = item.id
        } else {
            MoreView.open(item, in: appState)
            appState.selectedTab = "more"
        }
    }

    /// The hub's root list is compact's alone: a wider window showing it
    /// shows the primary view instead.
    private func leaveHubRootIfWide(_ layoutClass: LayoutClass) {
        guard layoutClass != .compact, appState.selectedTab == "more",
              appState.moreSelectedView == nil else { return }
        #if FAUNA_KIDS
        appState.selectedTab = "conversations"
        #else
        appState.selectedTab = "feed"
        #endif
    }

    /// The in-flight clause: a read still suspended when the session changes
    /// returns for the OUTGOING client and must not land on the incoming one.
    private func refreshUnreadNotificationCount() async {
        let asked = client
        guard let count = await FaunaClient.fetchUnreadNotificationCount(client: asked),
              !Task.isCancelled, asked === client else { return }
        appState.notificationsUnreadCount = count
    }

    /// The `am-i-admin` nav gate, resolved at the APP ROOT — the macOS
    /// `ContentView.refreshAdminStatus` shape (priorities #1/#3/#4). It used to live
    /// in `SettingsView`, the one placement that races the surface it mutates: the
    /// probe's auto-default writes `require_confirm_to_activate` into the account
    /// registry, and firing it from inside Settings means that write can land while
    /// the Account page is already rendering the pre-write row. Rooting it also
    /// makes `appState.isAdmin` resolve on every launch instead of only for a user
    /// who happens to open Settings.
    /// `keepingLastAnswer` is the reconnect re-read: a failed read moves nothing.
    /// The login/identity read starts from "not admin".
    private func refreshAdminStatus(keepingLastAnswer: Bool = false) async {
        appState.isAdmin = await FaunaClient.refreshAdminStatus(
            client: client, lastAnswer: keepingLastAnswer && appState.isAdmin)
    }

    #if !FAUNA_KIDS
    /// Real search-bar toggle, referenced by both the toolbar `Button` and its
    /// `automationActivate` so the two never diverge (apple-e2e-automation.md
    /// § Resolved design point). Pure view affordance — no search semantics
    /// (`search.md` § User actions: "Client glue, no search semantics"),
    /// mirroring macOS's toggle, which never touches the manager either.
    private func toggleSearchBar() {
        withAnimation {
            appState.showSearchBar.toggle()
            if appState.showSearchBar {
                searchFieldFocused = true
            }
        }
    }

    /// Real cancel action (full reset + hide), shared by the cancel `Button`
    /// and its `automationActivate`.
    private func cancelSearch() {
        searchVM.cancel()
        appState.showSearchBar = false
    }
    #endif
}

/// Hub for features beyond the main 4 tabs.
/// Shows the selected sub-view directly based on appState.moreSelectedView.
/// Falls back to a menu list when no sub-view is selected.
struct MoreView: View {
    @Environment(AppState.self) private var appState
    @Environment(FaunaLayout.self) private var layout
    @Environment(ConversationsVM.self) private var conversationsVM

    // The More hub's catalogue and its root list are shared FaunaKit
    // (`MoreHubItem.catalogue` / `MoreHubList`), the same ones macos paints in a
    // compact window (docs/goal/ui/README.md § Navigation model). `devices` and
    // `files` are Settings sub-pages (settings.md § Navigation model — Mobile).
    // The Bridges row is not in the Fauna Kids build: every bridge is excised
    // (account-age-band.md § The account age band, the kids-app bullet, D-K5),
    // and its destination already is — the row alone would open nothing.
    #if FAUNA_KIDS
    private static let items = MoreHubItem.catalogue(includeBridges: false)
    #else
    private static let items = MoreHubItem.catalogue()
    #endif

    /// The stack's path while Settings is its content — derived from
    /// `selectedSettingsPage`: empty on the Settings root (the page list),
    /// `[page]` on a sub-page. A computed binding (not `@State`) keeps
    /// `selectedSettingsPage` the single source of truth — a human tapping a
    /// `NavigationLink(value:)` appends to the path (→ `selectedSettingsPage`
    /// set); the system back pops it (→ `nil`); a jump setting
    /// `selectedSettingsPage` (the e2e state protocol, the feed card's "New
    /// trained topic…") makes the getter return `[page]` so the stack pushes
    /// it. Mirrors `AdminShellView.path`.
    ///
    /// ONE stack: `SettingsView` is this stack's root, not a stack of its own.
    /// It used to nest its own `NavigationStack` in this one, and a jump that
    /// brought it on screen and named a sub-page in one transaction — the More
    /// tab re-selected, or More's content swapped to Settings — was pushed and
    /// then written back to `[]`, landing on the Settings root (witnessed
    /// 2026-10-28: `devices → nil` before `DevicesView` built its machine; the
    /// Personalization jump on a re-visit). The path still reads empty until a
    /// swapped-in Settings root has mounted, so the sub-page is pushed a beat
    /// later, through the destination that root declares.
    ///
    /// A write that drops the selected page before it has settled on screen
    /// — it never appeared, or appeared inside the push transition
    /// (`settingsPushSettle`) — is the stack refusing the push, not a human's
    /// back: nobody can pop a page that is not yet on screen. It is not taken;
    /// the push is issued again a beat later, a bounded number of times
    /// (`settingsReseedsLeft`). Traced 2026-10-28: right after a swapped-in
    /// root mounts, the stack fires the page's `onAppear` and then writes `[]`
    /// back 10–30 ms later (3 jumps in ~60 under load); each re-push landed.
    private var settingsPath: Binding<[SettingsPage]> {
        Binding(
            get: {
                guard appState.moreSelectedView == "settings", appState.settingsRootMounted else { return [] }
                return appState.selectedSettingsPage.map { [$0] } ?? []
            },
            set: { newPath in
                guard appState.moreSelectedView == "settings", appState.settingsRootMounted else { return }
                if let page = appState.selectedSettingsPage, newPath.last != page,
                   page != appearedSettingsPage || !settingsPageSettled, settingsReseedsLeft > 0 {
                    settingsReseedsLeft -= 1
                    appState.settingsReseedGeneration += 1
                    appState.settingsRootMounted = false
                    Task { appState.settingsRootMounted = true }
                    return
                }
                if newPath.isEmpty {
                    appearedSettingsPage = nil
                    appearedSettingsPageAt = nil
                    settingsReseedsLeft = Self.settingsReseeds
                }
                appState.selectedSettingsPage = newPath.last
            }
        )
    }

    /// The Settings sub-page last seen on screen, and when (`settingsPath`).
    @State private var appearedSettingsPage: SettingsPage?
    @State private var appearedSettingsPageAt: ContinuousClock.Instant?
    /// How long a pushed page stays unpoppable by a human: UIKit ignores
    /// touches while the push transition (~0.35 s) runs, so a pop inside
    /// this window is the stack's own write-back.
    private static let settingsPushSettle: Duration = .milliseconds(600)
    private var settingsPageSettled: Bool {
        guard let at = appearedSettingsPageAt else { return false }
        return ContinuousClock.now - at >= Self.settingsPushSettle
    }
    /// Re-pushes left for a refused push; refilled by a fresh root or a taken pop.
    @State private var settingsReseedsLeft = Self.settingsReseeds
    private static let settingsReseeds = 3

    /// A Settings root has mounted as this stack's content: release the path
    /// (`AppState.settingsRootMounted`, which every assignment away from
    /// Settings clears) and forget the old root's pages.
    private func settingsRootDidMount() {
        appearedSettingsPage = nil
        appearedSettingsPageAt = nil
        settingsReseedsLeft = Self.settingsReseeds
        appState.settingsRootMounted = true
    }

    private func settingsPageAppeared(_ page: SettingsPage) {
        appearedSettingsPage = page
        appearedSettingsPageAt = .now
    }

    var body: some View {
        NavigationStack(path: settingsPath) {
            if let selected = appState.moreSelectedView {
                moreDestination(selected)
                    .toolbar {
                        // The back to the hub is compact's: a wider class has
                        // no hub, its sidebar carries every destination.
                        if layout.layoutClass == .compact {
                            ToolbarItem(placement: .navigationBarLeading) {
                                MoreBackButton { exitMoreSubview() }
                            }
                        }
                    }
            } else {
                MoreHubList(items: Self.items) { open($0) }
                    .navigationTitle(L.common.more)
                    .faunaShortWindowHeader()
            }
        }
    }

    /// Open a More-list row (shared by its `Button` and its `automationActivate`).
    private func open(_ item: MoreHubItem) {
        Self.open(item, in: appState)
    }

    /// Open a More destination — from the hub's row, or from a wider class's
    /// sidebar row (`MainTabView.openWide`), the one meaning for both.
    static func open(_ item: MoreHubItem, in appState: AppState) {
        // Entering Settings starts at the root list, not a stale
        // sub-page from a previous visit.
        if item.id == "settings" { appState.selectedSettingsPage = nil }
        // The More-list profile row opens the viewer's OWN profile
        // (a contact-row tap sets profileActorId for another's).
        if item.id == "profile" {
            appState.profileActorId = nil
            appState.profileHome = nil
        }
        appState.moreSelectedView = item.id
    }

    /// Real "leave the More sub-view" action (drop the sub-view and any stale
    /// Settings sub-page), shared by the back `Button` and its `automationActivate`.
    private func exitMoreSubview() {
        appState.moreSelectedView = nil
        // Leaving the sub-view drops any Settings sub-page so re-entering Settings
        // starts at the root list.
        appState.selectedSettingsPage = nil
    }

    @ViewBuilder
    private func moreDestination(_ viewId: String) -> some View {
        switch viewId {
        case "profile": ProfilePane(actorId: appState.profileActorId,
                                    homeNestUrl: appState.profileHome)
        // `reloadToken` (the Media/Devices idiom): a nav patch targeting events
        // must show the events PAGE — the token bump pops any pushed event
        // detail, which no other signal reaches (the page's `NavigationStack`
        // pops off it; a same-value `moreSelectedView` re-set changes nothing).
        case "events": CalendarListView(reloadToken: appState.navGeneration)
        // Media content plane — the unified cross-set, Windows-Explorer-style
        // browser (media-view-toggle / -sort-select / -folder-filter / media-item)
        // off the shared `MediaMachine`, replacing the interim per-set file browser
        // (2026-06-28 sync/folder UI unification § Apple photo-backup reframe). The
        // photo-backup controls moved to Settings → Folders (media.md).
        case "media": MediaView(reloadToken: appState.navGeneration)
        case "backups": SnapshotListView()
        #if !FAUNA_KIDS
        case "bridges": BridgesView()
        #endif
        case "notifications": NotificationsView()
        // Shared FaunaKit Moderation queue — same view, same IDs as macOS.
        case "moderation": ModerationQueueView().pageTitle(L.settings.moderationPage.title)
        // Shared FaunaKit Family surface — same view, same IDs as macOS
        // (family-safety.md § App surface). Reached from the gated in-Settings
        // `family-tab` entry and from the global `supervised-indicator`; it is not
        // a More-list row (ui.yaml gated_tabs places it in Settings on mobile),
        // but it lives in the More stack so the cross-app `{"view":"family"}`
        // nav lands it. `navGeneration` makes a re-navigation refetch.
        case "family": FamilyView(reloadToken: appState.navGeneration).pageTitle(L.family.title)
        case "settings": SettingsView(rootMounted: settingsRootDidMount,
                                      pageAppeared: settingsPageAppeared)
        default: Text("Unknown: \(viewId)")
        }
    }
}

private extension View {
    /// The short-window rule for the compact bottom bar (docs/goal/ui/README.md
    /// § Navigation model → *Floors — width and height*): hidden while a text
    /// input holds the focus in a short window (`FaunaLayout.hidesCompactBar`).
    /// `.tabBar` is unavailable on macOS, where the release store-safe check
    /// compiles this target as a host library: there the modifier is inert.
    @ViewBuilder
    func compactBarHidden(_ hidden: Bool) -> some View {
        #if os(iOS)
        toolbar(hidden ? .hidden : .automatic, for: .tabBar)
        #else
        self
        #endif
    }
}
