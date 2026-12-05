import SwiftUI
import FaunaKit

struct SettingsView: View {
    @Environment(AppState.self) private var appState
    @Environment(FaunaClient.self) private var client: FaunaClient?
    @State private var statusVM = StatusVM()
    // The Status MLS leg's channel count is the conversations manager's own
    // (`secureChannelCount()`); iOS has no local sync agent, so its Sync leg
    // stays `nil` and the Sync section is never painted (`ui/status.md`).
    @Environment(ConversationsVM.self) private var conversationsVM
    @State private var showDeleteConfirm = false
    @State private var watchManager = IOSWatchConnectivityManager()

    /// Told once this Settings root is on screen as More's content; `MoreView`
    /// releases the Settings path only then (`MoreView.settingsPath`).
    var rootMounted: () -> Void = {}
    /// Told each time a pushed sub-page appears (`MoreView.settingsPath`).
    var pageAppeared: (SettingsPage) -> Void = { _ in }

    /// The Settings ROOT — the page list. It has no `NavigationStack` of its
    /// own: it is `MoreView`'s stack's root content, and that stack's path is
    /// the Settings path (`MoreView.settingsPath`), pushed through the
    /// `navigationDestination(for: SettingsPage.self)` declared here.
    var body: some View {
        Group {
            // Eager `ScrollView { VStack }`, NOT `List` (`apple-e2e-
            // automation.md` rule 6: an iOS `List` realizes rows lazily, so a row
            // far enough down the page never `.onAppear`-registers. `admin-tab` sat
            // behind ~25 nav rows and could never be proven present OR absent — a
            // negative `is_absent(ADMIN_TAB)` pre-check stayed green under a
            // gate-bypass mutant that reddened the same check on macOS, because the
            // row simply never registered for anyone, gate correct or broken
            // (e2e-conventions.md convention 6's mutation-duty rider). Every other
            // `Admin*View` already uses this shape, including `AdminDashboardView`'s
            // own page-switcher `NavigationLink` list — the direct
            // precedent this mirrors. Rows lose `List`'s `.insetGrouped` inset/
            // divider/chevron chrome; `Divider()` between rows is the accepted
            // rule-6 tradeoff (same as `SnapshotListView`/`AdminDashboardView`).
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    // Settings search, first on the Settings landing
                    // (`settings.md` § Layout & flow item 0) — an inline field,
                    // not `.searchable`: the root is an eager `ScrollView`
                    // (rule 6, below), and the field must register under
                    // `settings-search-input` like every other app's. It offers
                    // the sub-pages the rows below show, by their own answer.
                    SettingsSearchView(
                        offeredNavs: SettingsPage.offeredNavs { SettingsPage.railAnswer($0, client: client) }
                    ) { page in
                        appState.selectedSettingsPage = page
                    }

                    // `settings-handle-label` is the identity cell's, on the Status
                    // sub-page beside the actor id (`StatusDetailView`;
                    // `settings.md` § Layout & flow item 1), not the root.

                    // Inbox-mode lives on the shared Privacy sub-page (the canonical
                    // `inbox-mode-<id>` radios in `PrivacySettingsView`, matching linux
                    // `settings/privacy.rs` + web), NOT a duplicate inline section on
                    // the Settings root — the old root section here drove a second copy
                    // of the same ids off `appState.inboxMode` directly, drift (#1/#4)
                    // removed 2026-06-14. The privacy sub-page now writes the picked
                    // mode back into `appState.inboxMode` via the `onInboxModeChanged`
                    // closure (below), so the e2e snapshot still round-trips.

                    // Settings sub-pages are pushed by value (SettingsPage) so the
                    // cross-app two-element nav `{"view":"settings"},{"view":"settings",
                    // "id":"<navId>"}` can drive them programmatically via the path
                    // binding — see `navigationDestination(for: SettingsPage.self)`.
                    // Bridges is NOT a settings sub-page (its own surface), so it stays
                    // a closure-based push.
                    VStack(alignment: .leading, spacing: 0) {
                        navRow {
                            NavigationLink(value: SettingsPage.account) {
                                Label(L.common.account, systemImage: "person.circle")
                            }
                            .settingsNavRow(.account, appState)
                        }
                        // The permanent unattested-member review backlog (row
                        // 308) — reachable at all times, directly after Account
                        // per tui's ratified rail placement. Keyed
                        // `settings-nav-row[member_review]` like every rail row.
                        navRow {
                            NavigationLink(value: SettingsPage.memberReview) {
                                Label(L.settings.memberReviewPage.title, systemImage: "person.crop.circle.badge.questionmark")
                            }
                            .settingsNavRow(.memberReview, appState)
                        }
                        #if !FAUNA_KIDS
                        navRow {
                            NavigationLink {
                                BridgesView()
                            } label: {
                                Label(L.bridges.title, systemImage: "network")
                            }
                        }
                        // Nostr is its own page (like Mail), not a bridge under Bridges
                        // (nostr.md § Page structure / bridges.md § Scope, 2026-06-13).
                        navRow {
                            NavigationLink(value: SettingsPage.nostr) {
                                Label(L.nostr.title, systemImage: "antenna.radiowaves.left.and.right")
                            }
                            .settingsNavRow(.nostr, appState)
                        }
                        // Bluesky is likewise its own dedicated page (the integration-
                        // depth selector), not a bridge under Bridges (ui/atproto.md).
                        navRow {
                            NavigationLink(value: SettingsPage.atproto) {
                                Label(L.atprotoSettings.title, systemImage: "at")
                            }
                            .settingsNavRow(.atproto, appState)
                        }
                        navRow {
                            VStack(alignment: .leading, spacing: 2) {
                                NavigationLink(value: SettingsPage.mail) {
                                    Label(L.mailSettings.title, systemImage: "envelope")
                                }
                                .settingsNavRow(.mail, appState)
                                // Mail & Calendar is the one step that unblocks
                                // the mail sub-pages below: their reason reads here.
                                FaunaPossibilityReason(mailUsableAnswer(for: .mailAliases))
                            }
                        }
                        mailSubpageRow(.mailAliases, L.mailAliases.title, systemImage: "at")
                        mailSubpageRow(.mailLists, L.mailLists.title, systemImage: "list.bullet.rectangle")
                        mailSubpageRow(.mailListMembers, L.mailLists.membersTitle, systemImage: "person.2")
                        mailSubpageRow(.mailExport, L.mailExport.title, systemImage: "square.and.arrow.up")
                        mailSubpageRow(.mailImport, L.mailImport.title, systemImage: "square.and.arrow.down")
                        navRow {
                            NavigationLink(value: SettingsPage.archiveImport) {
                                Label(L.archiveImport.title, systemImage: "tray.and.arrow.down")
                            }
                            .settingsNavRow(.archiveImport, appState)
                        }
                        mailSubpageRow(.mailSpam, L.mailSpam.title, systemImage: "xmark.bin")
                        navRow {
                            NavigationLink(value: SettingsPage.web) {
                                Label(L.webSettings.title, systemImage: "globe")
                            }
                            .settingsNavRow(.web, appState)
                        }
                        #endif
                        // Consumer-side subscriptions ("my subscriptions across all
                        // creators"), a Settings sub-page sibling of mail/web
                        // (monetization.md § Pillar 1). Monetization is excised from
                        // the kids build (account-age-band.md, D-K5).
                        #if !FAUNA_KIDS
                        navRow {
                            NavigationLink(value: SettingsPage.subscriptions) {
                                Label(L.subscriptions.title, systemImage: "star")
                            }
                            .settingsNavRow(.subscriptions, appState)
                        }
                        #endif
                        navRow {
                            NavigationLink(value: SettingsPage.linkedNests) {
                                Label(L.linkedNests.title, systemImage: "link")
                            }
                            .settingsNavRow(.linkedNests, appState)
                        }
                        // The cross-participant runner + assignment surface
                        // (participants.md § Task delegation), rail-placed right
                        // after Nests per its ratified placement.
                        navRow {
                            NavigationLink(value: SettingsPage.taskDelegation) {
                                Label(L.taskDelegation.title, systemImage: "gearshape.2")
                            }
                            .settingsNavRow(.taskDelegation, appState)
                        }
                        // The one roster over every third-party principal
                        // (connected-apps.md), rail-placed right after Task
                        // delegation per settings.md § Navigation model.
                        #if !FAUNA_KIDS
                        navRow {
                            NavigationLink(value: SettingsPage.connectedApps) {
                                Label(L.connectedApps.title, systemImage: SettingsPage.connectedApps.systemImage)
                            }
                            .settingsNavRow(.connectedApps, appState)
                        }
                        #endif
                        navRow {
                            NavigationLink(value: SettingsPage.privacy) {
                                Label(L.settings.privacy, systemImage: "lock.shield")
                            }
                            .settingsNavRow(.privacy, appState)
                        }
                        // Per-keyword conversation-collapse filter (shared
                        // FaunaKit; content-moderation-and-ranking.md § Q3),
                        // sibling of Privacy per settings.md's ratified rail order.
                        navRow {
                            NavigationLink(value: SettingsPage.mutedWords) {
                                Label(L.mutedWords.title, systemImage: "speaker.slash")
                            }
                            .settingsNavRow(.mutedWords, appState)
                        }
                        // Feeds / Muted-words / Community-labelers hub (shared
                        // FaunaKit; content-moderation-and-ranking.md § Tier-3
                        // community models), right after Muted words per its
                        // ratified placement.
                        #if !FAUNA_KIDS
                        navRow {
                            NavigationLink(value: SettingsPage.personalization) {
                                Label(L.personalization.title, systemImage: "sparkles")
                            }
                            .settingsNavRow(.personalization, appState)
                        }
                        navRow {
                            NavigationLink(value: SettingsPage.labelerCatalog) {
                                Label(L.labelerCatalog.title, systemImage: "shield.checkerboard")
                            }
                            .settingsNavRow(.labelerCatalog, appState)
                        }
                        #endif
                        navRow {
                            NavigationLink(value: SettingsPage.encryption) {
                                Label(L.settings.encryptionPage.title, systemImage: "key")
                            }
                            .settingsNavRow(.encryption, appState)
                        }
                        // Devices (roster) + Folders (control plane) replaced the
                        // former single "Sync" sub-page (2026-06-28 unification). Reached
                        // inside Settings, not the top-level "More" menu (settings.md
                        // § Navigation model — Mobile).
                        navRow {
                            NavigationLink(value: SettingsPage.devices) {
                                Label(L.devices.title, systemImage: "desktopcomputer")
                            }
                            .settingsNavRow(.devices, appState)
                        }
                        // Sessions — the sign-ins live now, directly after Devices
                        // (ui/sessions.md § The ruling, item 1).
                        navRow {
                            NavigationLink(value: SettingsPage.sessions) {
                                Label(L.sessions.title, systemImage: "person.badge.key")
                            }
                            .settingsNavRow(.sessions, appState)
                        }
                        navRow {
                            NavigationLink(value: SettingsPage.folders) {
                                Label(L.folders.title, systemImage: "folder")
                            }
                            .settingsNavRow(.folders, appState)
                        }
                        navRow {
                            NavigationLink(value: SettingsPage.general) {
                                // Canonical rail label is "General" (settings.md § Navigation
                                // model, ratified — "Status · Account · Privacy · General · …";
                                // = macOS SettingsPage.general.label + linux settings::GENERAL).
                                // iOS's old "Notifications" was the lone divergence (#4).
                                Label(L.settings.general, systemImage: "bell.badge")
                            }
                            .settingsNavRow(.general, appState)
                        }
                        // The client's durable log record — pushed by value (like the
                        // other sub-pages) so the cross-app {"view":"settings",
                        // "id":"logs"} nav routes it via settingsDestination(.logs).
                        navRow(last: true) {
                            NavigationLink(value: SettingsPage.logs) {
                                Label(L.logs.title, systemImage: "doc.text.magnifyingglass")
                            }
                            .settingsNavRow(.logs, appState)
                        }
                    }

                    Divider()

                    VStack(alignment: .leading, spacing: 0) {
                        navRow {
                            // Backups is not a Settings sub-page (no `SettingsPage`; it is
                            // not on settings.md's rail): it is the More hub's own
                            // `backups` view, and this row opens that view — the same
                            // page `{"view":"backups"}` lands on, as android's Settings
                            // row navigates to its top-level `backups` route. The tap and
                            // the driver share `openBackups()`. A second push of the list
                            // through `navigationDestination(isPresented:)` beside the
                            // stack's typed `SettingsPage` path changed nothing when the
                            // driver pressed it from a clean Settings frame.
                            Button {
                                openBackups()
                            } label: {
                                Label(L.backups.title, systemImage: "clock.arrow.circlepath")
                            }
                            .tint(.primary)
                            .accessibilityIdentifier("\(Ids.settingsNavRow)[backups]")
                            .automationActivate("\(Ids.settingsNavRow)[backups]") { openBackups() }
                        }
                        navRow(last: true) {
                            NavigationLink(value: SettingsPage.status) {
                                Label(L.common.status, systemImage: "info.circle")
                            }
                            .settingsNavRow(.status, appState)
                        }
                    }

                    Divider()

                    // About: the build version (`faunaFfiBuildVersion()`, the shared
                    // face — `product-version.md`) and the terms link, the same two
                    // ids macOS' General page and android's Settings-root About
                    // section carry. An eager VStack like the rows above (rule 6).
                    VStack(alignment: .leading, spacing: 8) {
                        Text(L.settings.about)
                            .font(.headline)
                        HStack {
                            Text(L.settings.generalPage.version)
                            Spacer()
                            automationText(Ids.settingsAppVersion, faunaFfiBuildVersion())
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                        }
                        TermsLinkButton(id: Ids.settingsTermsLink)
                            .settingsSearchTarget(Ids.settingsTermsLink)
                    }
                    .padding(.vertical, 10)

                    // The gated admin entry (admin.md § Navigation model step 1):
                    // shown only when the shared `am-i-admin` gate passes
                    // (`appState.isAdmin`) so non-admins do not see it (admin.md:19),
                    // fail-closed and refreshed in `.task`/`.onReconnect` below.
                    // Mirrors web's `{#if userIsAdmin}` admin-tab + the macOS gated
                    // sidebar row. Opens the admin shell as a top-level peer, not a
                    // NavigationLink nested under Settings, so `admin-nav-back` exits
                    // to the primary view (Conversations), not back through Settings.
                    if appState.adminEntry.isShown {
                        Divider()
                        navRow(last: true) {
                            Button {
                                enterAdmin()
                            } label: {
                                Label(L.settings.nestAdmin, systemImage: "shield.lefthalf.filled")
                            }
                            .tint(.primary)
                            .accessibilityIdentifier(Ids.adminTab)
                            // Genuine tappable Button (sets `inAdmin`); fires the same
                            // `enterAdmin()` the Button action does, and the registration
                            // gives the in-process driver the presence it needs for
                            // `is_visible` (test_admin_tab_visible_for_admin — the gated
                            // entry only appears for an admin actor).
                            .automationActivate(Ids.adminTab) { enterAdmin() }
                        }
                    }

                    // The gated family entry (family-safety.md § App surface;
                    // ui.yaml navigation.gated_tabs — "mobile: in-Settings entry",
                    // the same placement `admin-tab` takes above). Shown only when
                    // `fauna.family.status` returned a relationship (guardian OR
                    // supervised); fail-closed, refreshed at the app root.
                    if appState.familyStatus.hasRelationship {
                        Divider()
                        navRow(last: true) {
                            Button {
                                enterFamily()
                            } label: {
                                Label(L.family.title, systemImage: "figure.2.and.child.holdinghands")
                            }
                            .tint(.primary)
                            .accessibilityIdentifier(Ids.familyTab)
                            .automationActivate(Ids.familyTab) { enterFamily() }
                        }
                    }
                }
                .padding()
            }
            .navigationDestination(for: SettingsPage.self) { page in
                settingsDestination(page)
                    // The sub-page's Settings-entry container (ui/README.md
                    // § Offer only what is possible → The three containers):
                    // empty on every sub-page today.
                    .safeAreaInset(edge: .bottom, spacing: 0) {
                        FaunaSettingsEntry(surface: page.placementPageKey)
                    }
                    .faunaPageOverflow()
                    .onAppear { pageAppeared(page) }
            }
            .pageTitle(L.common.settings)
            // Watch connectivity is install-scoped, not account-scoped: it stays on
            // its own one-shot task so the session-keyed one below can re-fire freely.
            .task { watchManager.activate() }
            #if !FAUNA_KIDS
            // Read the mail machine before a mail sub-page row is reached: the
            // six rows paint the session's shared mail-usable answer
            // (`MailUsableGate`; mail-settings.md § Errors & edge cases).
            .task(id: SessionKey(client)) {
                guard let client else { return }
                await client.mailUsable.refresh(api: client.api)
            }
            #endif
            // Keyed on the session's client, not one-shot: this is the Settings
            // **root**, and the switch teardown clears `selectedSettingsPage` (popping
            // the value-based sub-pages) while `moreSelectedView` stays `"settings"` —
            // so the root itself is never unmounted and the outgoing account's quota
            // and feature limits would stay rendered under the incoming one.
            // `account-scoping.md` § The scoping taxonomy, the "reused shell" case.
            .task(id: SessionKey(client)) {
                if let client {
                    statusVM.configure(api: client.api)
                    if let actorId = appState.session.actorId {
                        // A failed fetch leaves `inboxMode` at whatever it
                        // already was (`nil` on a fresh mount) — never a
                        // guessed default (settings.md § Privacy sub-page
                        // item 6).
                        if let mode = try? await client.api.getInboxMode(actorId: actorId) {
                            appState.inboxMode = mode
                        }
                    }
                } else {
                    statusVM.reset()
                    return
                }
                await statusVM.refreshQuotaAndLimits()
                await loadStatusLegs()
            }
            // NOTE: the `am-i-admin` gate is NOT probed here. It lives at the app
            // root (`ContentView.refreshAdminStatus`), matching macOS — probing it
            // from inside Settings raced the Account page it mutates, because the
            // auto-default's registry write could land while that page was already
            // rendering the pre-write row. `appState.isAdmin` is therefore already
            // resolved by the time this view mounts.
            // Re-pull account quota + feature limits on WS-RPC reconnect (mirrors linux).
            .onReconnect {
                await statusVM.refreshQuotaAndLimits()
                await loadStatusLegs()
            }
        }
        // Releases More's Settings path once this root is on screen
        // (`MoreView.settingsPath`); leaving Settings holds it again
        // (`AppState.moreSelectedView`).
        .task { rootMounted() }
    }

    /// The Status snapshot's node and MLS legs — one nest read each per visit /
    /// reconnect (`ui/status.md` § State & data shape).
    private func loadStatusLegs() async {
        let manager = conversationsVM.manager
        await statusVM.fetchStatusLegs(
            actorId: appState.session.actorId,
            secureChannelCount: { manager.secureChannelCount() })
    }

    #if !FAUNA_KIDS
    /// The session's shared mail-usable answer for one page (`MailUsableGate`;
    /// mail-settings.md § Errors & edge cases, the mail-usable gate).
    private func mailUsableAnswer(for page: SettingsPage) -> Possibility {
        SettingsPage.railAnswer(page, client: client)
    }

    /// One of the six mail sub-page rows: absent where this box can never serve
    /// mail, disabled with the reason while mail is off or still being read.
    @ViewBuilder
    private func mailSubpageRow(_ page: SettingsPage, _ title: String, systemImage: String) -> some View {
        let answer = mailUsableAnswer(for: page)
        if answer.isShown {
            navRow {
                NavigationLink(value: page) {
                    Label(title, systemImage: systemImage)
                }
                .settingsNavRow(page, appState)
                .faunaPossible(answer)
            }
        }
    }
    #endif

    /// Uniform row chrome for the eager `ScrollView { VStack }` layout above (row
    /// 384) — a touch-target-sized vertical pad plus a trailing `Divider()`,
    /// replacing the row/divider chrome a `List` gave for free. `last: true` skips
    /// the divider for a group's final row (its own group already gets a trailing
    /// `Divider()`/gap from the caller).
    @ViewBuilder
    private func navRow<Content: View>(last: Bool = false, @ViewBuilder _ content: () -> Content) -> some View {
        content()
            .padding(.vertical, 10)
        if !last {
            Divider()
        }
    }

    /// Open the admin shell as a top-level peer (admin.md § Navigation model
    /// step 1). Shared by the `admin-tab` Button action and its `automationActivate`
    /// closure so the human-tap and the in-process driver exercise the same path.
    private func enterAdmin() {
        appState.selectedAdminPage = .dashboard
        appState.inAdmin = true
    }

    /// Open the shared Family page. Settings is itself a "More" sub-view, so
    /// retargeting `moreSelectedView` swaps the More stack's content to the
    /// Family page — the same destination `{"view":"family"}` and the global
    /// `supervised-indicator` reach. Shared by the `family-tab` Button action and
    /// its `automationActivate` closure so a human tap and the in-process driver
    /// exercise one path.
    private func enterFamily() {
        appState.selectedSettingsPage = nil
        appState.moreSelectedView = "family"
    }

    /// Open the More hub's Backups view from the Settings row — the same
    /// retarget `enterFamily()` makes, landing where `{"view":"backups"}` and
    /// the More list's `backups-tab` land. Shared by the row's Button action
    /// and its `automationActivate` closure.
    private func openBackups() {
        appState.selectedSettingsPage = nil
        appState.moreSelectedView = "backups"
    }

    /// Render the iOS destination for a settings sub-page pushed by value. The
    /// page *set* is the shared cross-app `SettingsPage` contract; iOS renders
    /// the 17 sub-pages it has surfaces for (the shared FaunaKit `Mail*`/`Web`/
    /// `Subscriptions`/`LinkedNests`/`TaskDelegation`/`Logs` views + the iOS
    /// `*SettingsView` panes).
    /// `subscription-settings` renders the shared FaunaKit `SubscriptionSettingsView`
    /// (the consumer "my subscriptions" page — monetization.md § Pillar 1). `nests`
    /// renders the shared FaunaKit `LinkedNestsView` (same view macOS uses; only
    /// the nav idiom differs — a `NavigationLink` sub-page here, an inline rail
    /// pane on macOS), reached from the `linked-nests-link` settings row.
    /// `task-delegation` renders the shared FaunaKit `TaskDelegationView` (the
    /// cross-participant runner + assignment surface, participants.md § Task
    /// delegation), reload-on-every-visit via `appState.navGeneration` since the
    /// runner column is live advisory-lease state. `logs` renders the shared
    /// FaunaKit `LogsView` (observability.md § Surfaces).
    /// `nostr` renders the shared FaunaKit `NostrSettingsView` (its own dedicated
    /// page, not folded into Bridges — nostr.md § Page structure). `member-review`
    /// renders the shared FaunaKit `MemberReviewView` (the permanent
    /// unattested-member review backlog, reachable at all times). (There is no
    /// `p2p` case at all: neither Apple app has a p2p page surface per
    /// `p2p.md` § Implementation status + `ui.yaml`'s p2p page notes — the
    /// macOS-only `PeerContactsView` cluster was deleted 2026-07-13. `photo-backup`
    /// has no iOS *settings* surface either — iOS surfaces the shared
    /// `PhotoBackupControlsView` on the Media tab; the rail sub-page is macOS-only.)
    @ViewBuilder
    private func settingsDestination(_ page: SettingsPage) -> some View {
        switch page {
        case .status: StatusDetailView(vm: statusVM)
        case .memberReview:
            // The permanent unattested-member review backlog (shared
            // FaunaKit; row 308, succession-aftermath.md § Propagation
            // item (iv)) — reachable at all times, not just after a
            // succession.
            MemberReviewView()
        case .account:
            AccountSettingsView(
                session: appState.session,
                flushDraftRails: { await appState.flushDraftRails() },
                onAccountReset: {
                    appState.onSignOut?()
                    watchManager.sendSignOut()
                    appState.isOnboarding = true
                },
                onSwitchAccount: { try await appState.onSwitchAccount?($0, $1) },
                onAddAccount: { appState.onAddAccount?() }
            )
        case .privacy: PrivacySettingsView(onInboxModeChanged: { appState.inboxMode = $0 })
        case .mutedWords: MutedWordsView()
        #if !FAUNA_KIDS
        case .personalization:
            PersonalizationView(
                onNavigateFeed: {
                    appState.selectedSettingsPage = nil
                    appState.selectedTab = "feed"
                },
                onNavigateMutedWords: { appState.selectedSettingsPage = .mutedWords },
                onNavigateCatalog: { appState.selectedSettingsPage = .labelerCatalog }
            )
        case .labelerCatalog: LabelerCatalogView()
        #endif
        case .general: NotificationSettingsView()
        case .encryption: EncryptionSettingsView()
        case .devices: DevicesView(reloadToken: appState.navGeneration)  // roster (DevicesContent)
        case .sessions:
            SessionsView(reloadToken: appState.navGeneration,
                         onLocked: { appState.onAccountLocked?() })
        case .folders: FoldersView(reloadToken: appState.navGeneration)  // control plane (FoldersContent)
        #if !FAUNA_KIDS
        case .mail: MailSettingsView()
        // The six mail sub-pages open behind the shared mail-usable gate
        // (`MailSubpageGate`; mail-settings.md § Errors & edge cases).
        case .mailAliases: MailSubpageGate(.mailAliases) { MailAliasesView() }
        case .mailSpam: MailSubpageGate(.mailSpam) { MailSpamView() }
        case .mailExport: MailSubpageGate(.mailExport) { MailExportView() }
        case .mailImport:
            // The foreign-mailbox migration wizard (shared FaunaKit;
            // mailbox-migration.md). Its two Done deep-links go to Conversations,
            // where mail lives — the tui lead app's own resolution, since no
            // "view inbox" / "skip log" RPC exists.
            MailSubpageGate(.mailImport) {
                MailImportView(onNavigateToConversations: {
                    appState.selectedSettingsPage = nil
                    appState.selectedTab = "conversations"
                })
            }
        case .archiveImport:
            // Import from other services (shared FaunaKit; archive-import.md
            // § The wizard and its machine). View imported opens the feed; the
            // folder link opens Folders.
            ArchiveImportView(
                session: appState.session,
                onNavigateToFeed: {
                    appState.selectedSettingsPage = nil
                    appState.selectedTab = "feed"
                },
                onNavigateToFolders: { appState.selectedSettingsPage = .folders }
            )
        case .mailLists:
            MailSubpageGate(.mailLists) {
                MailListsView(onNavigateToMembers: { listIdHex, friendlyName in
                    appState.selectedMailListId = listIdHex
                    appState.selectedMailListName = friendlyName
                    appState.selectedSettingsPage = .mailListMembers
                })
            }
        case .mailListMembers:
            MailSubpageGate(.mailListMembers) {
                if let listIdHex = appState.selectedMailListId, let name = appState.selectedMailListName {
                    MailListMembersView(listIdHex: listIdHex, listName: name)
                } else {
                    MailListMembersView()
                }
            }
        case .web: WebSettingsView(webPublish: appState.webPublish, reloadToken: appState.navGeneration)
        case .subscriptions: SubscriptionSettingsView()  // consumer "my subscriptions" page (shared FaunaKit)
        #endif
        case .linkedNests: LinkedNestsView(reloadToken: appState.navGeneration)
        case .taskDelegation: TaskDelegationView(reloadToken: appState.navGeneration)
        #if !FAUNA_KIDS
        case .connectedApps: ConnectedAppsRoute(reloadToken: appState.navGeneration)  // shared FaunaKit roster (connected-apps.md)
        #endif
        case .logs: LogsView(source: .clientRing, headingId: Ids.pageHeading)
        #if !FAUNA_KIDS
        case .nostr: NostrSettingsView()  // shared FaunaKit standalone Nostr page
        case .atproto: AtprotoSettingsView()  // shared FaunaKit standalone AT Protocol page (ui/atproto.md)
        #endif
        }
    }
}

/// Inline status view used within Settings (replaces the old tab)
struct StatusDetailView: View {
    let vm: StatusVM
    @Environment(AppState.self) private var appState
    @State private var watchManager = IOSWatchConnectivityManager()

    var body: some View {
        // Eager `ScrollView { VStack { GroupBox } }`, NOT `List`/`Form`
        // (`apps/apple-e2e-automation.md` rule 6 — an iOS `List` is lazy, so
        // an off-screen section/row never `.onAppear`-registers; mirrors
        // `MacStatusView` and every `Admin*View`). Converted 2026-08-25 (row
        // 122) when the feature-limits section, appended after Quota, pushed
        // p2p-share's row off-screen and the driver 404'd on it under a List.
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                GroupBox(L.common.identity) {
                    VStack(alignment: .leading, spacing: 8) {
                        if let actorId = appState.session.actorId {
                            HStack {
                                Text(L.common.actorId)
                                Spacer()
                                // Live-data placement: the Status sub-page carries
                                // `account-actor-id` (settings.md:20) so a plain Settings
                                // `navigate()` (lands here) keeps `test_actor_id_visible`
                                // green — mirrors macOS `MacStatusView`. Leaf id only;
                                // `automationValue` exposes the full actorId regardless
                                // of the shortened visual display.
                                Text(shortId(hex: actorId))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .accessibilityIdentifier(Ids.accountActorId)
                                    .automationValue(Ids.accountActorId, text: { actorId })
                                CopyButton(Ids.statusActorIdCopyBtn, text: actorId)
                            }
                        }
                        // The identity cell (`settings.md` § Layout & flow item 1),
                        // beside the actor id, off the registry's server-data cache
                        // — never the session handle or the quota reply; the bare
                        // values carry the ids, the shared `common.*` labels sit
                        // beside them (mirrors macOS `MacStatusView`). Absent while
                        // the cache holds no handle.
                        if let cell = appState.session.identityCell {
                            HStack {
                                Text(L.common.handle)
                                Spacer()
                                automationText(Ids.settingsHandleLabel, cell.handle)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            if let tier = cell.tier {
                                HStack {
                                    Text(L.common.tier)
                                    Spacer()
                                    automationText(Ids.settingsTierLabel, tier)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                        if let nodeUrl = appState.session.nodeUrl {
                            HStack {
                                Text(L.status.node.title)
                                Spacer()
                                Text(nodeUrl)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                CopyButton(Ids.statusNodeUrlCopyBtn, text: nodeUrl)
                            }
                        }
                        if let deviceId = appState.session.deviceId {
                            HStack {
                                Text(L.common.deviceId)
                                Spacer()
                                Text(shortId(hex: deviceId))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    .padding(8)
                }

                if let quota = vm.quota {
                    GroupBox(L.common.storage) {
                        VStack(alignment: .leading, spacing: 8) {
                            QuotaBar(label: L.common.storage, used: quota.storage.usedBytes, max: quota.storage.maxBytes)
                                .accessibilityIdentifier(Ids.quotaStorage)
                                // Read-only quota rows; re-read live `quota.*` so the
                                // in-process driver's /element/text reflects current usage.
                                // Mirrors MacStatusView's per-row automationValue reads.
                                .automationValue(Ids.quotaStorage,
                                                 text: { QuotaBar.usageText(used: quota.storage.usedBytes, max: quota.storage.maxBytes) })
                            QuotaBar(label: L.common.inbox, used: quota.inbox.usedBytes, max: quota.inbox.maxBytes)
                                .accessibilityIdentifier(Ids.quotaInbox)
                                .automationValue(Ids.quotaInbox,
                                                 text: { QuotaBar.usageText(used: quota.inbox.usedBytes, max: quota.inbox.maxBytes) })
                            HStack {
                                Text(L.common.devices)
                                Spacer()
                                Text("\(quota.devices.used) / \(quota.devices.max)")
                                    .foregroundStyle(.secondary)
                            }
                            .accessibilityIdentifier(Ids.quotaDevices)
                            .automationValue(Ids.quotaDevices,
                                             text: { "\(quota.devices.used) / \(quota.devices.max)" })
                        }
                        .padding(8)
                    }
                    .accessibilityIdentifier(Ids.quotaSection)
                    // `.contain` keeps the per-row child ids queryable alongside the
                    // container id; the read exposes the tier (mirrors MacStatusView).
                    .accessibilityElement(children: .contain)
                    .automationValue(Ids.quotaSection, text: { quota.tier })
                }

                // Feature limits — placed directly after Quota as its sibling
                // "what bounds me" surface (settings.md § Layout & flow item
                // 2b, dynamic-features.md § Transparency & auditability).
                // `.contain` mirrors the quota-section container-clobber rule.
                if let featureRows = vm.featureRows {
                    GroupBox(L.features.sectionTitle) {
                        FeatureLimitsSection(rows: featureRows, host: vm.selfAuthoring)
                            .padding(8)
                    }
                    .accessibilityIdentifier(Ids.featureLimitsSection)
                    .accessibilityElement(children: .contain)
                    .automationValue(Ids.featureLimitsSection, text: { L.features.sectionTitle })
                }

                // Region — the region content plane's transparency surface
                // (region-blocking.md § The blocked render and the transparency
                // surface), after feature limits as on macOS, linux and web.
                GroupBox(L.region.sectionTitle) {
                    RegionSettingsSection(region: appState.region)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(8)
                }
                .accessibilityIdentifier(Ids.settingsRegionSection)
                .accessibilityElement(children: .contain)
                .automationValue(Ids.settingsRegionSection, text: { L.region.sectionTitle })

                // Nest rules — the rules in force for this session's nest
                // (nest-rules.md § Acceptance at joining, and a change of
                // rules → *The rules surface*), beside the region section.
                // Absent while the nest has published none.
                NestRulesSettingsSection(nestRules: appState.region.nestRules)

                // Node, Encryption and Build — the shared snapshot's legs
                // (`ui/status.md` § Layout & flow sections 5–8), the same shared
                // view `MacStatusView` paints; iOS carries no Sync leg.
                StatusLegSections(text: vm.sectionText())

                // The "Backup status" entry retired with the B2 engine cutover. It was an
                // iOS-only, unspecced page (no ui.yaml IDs, no peer on any other app)
                // that listed SwiftData `SyncAnchor` rows — the per-set cursor the deleted
                // Swift engine wrote. iOS binds no folders, so post-cutover it would list
                // nothing at all. Per-file sync state now surfaces where it belongs: on the
                // Media page's `sync-state-badge` (file-sync.md § Per-file sync-status
                // display). Photo-backup configuration lives in Settings → Folders.

                GroupBox(L.common.actions) {
                    VStack(alignment: .leading, spacing: 8) {
                        Button(L.status.actions.clearCache) {
                            vm.clearCache()
                        }
                    }
                    .padding(8)
                }

                if watchManager.isPaired {
                    GroupBox("Apple Watch") {
                        VStack(alignment: .leading, spacing: 8) {
                            if watchManager.isWatchAppInstalled {
                                Button("Send Credentials to Watch") {
                                    if let secret = appState.session.secretHex,
                                       let nodeUrl = appState.session.nodeUrl {
                                        let handle = "" // TODO: get from session
                                        watchManager.sendCredentials(
                                            secret: secret,
                                            nodeUrl: nodeUrl,
                                            handle: handle
                                        )
                                    }
                                }
                            } else {
                                Text("Fauna Watch app not installed")
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .padding(8)
                    }
                }
            }
            .padding()
        }
        .navigationTitle(L.common.status)
        .faunaShortWindowHeader()
        .task { watchManager.activate() }
        // One quota read per visit, as macOS' `MacStatusView` makes on each
        // remount: the Settings root that configured the VM stays mounted
        // under this push, so without it the page kept the usage it read at
        // the session's start (a 3 MiB import never moved it).
        .task { await vm.refreshQuotaAndLimits() }
    }
}

private extension View {
    /// Tag a Settings root row with its rail-row id (`settings-nav-row[<key>]`, ui.yaml
    /// `navigation.sub_page_nav_rows`; `SettingsPage.navRowId`) and register it with the
    /// in-process driver, which drives the same push the tap performs. A SwiftUI element
    /// carries one identifier, so this replaces the row's older `*-settings-link` id.
    func settingsNavRow(_ page: SettingsPage, _ appState: AppState) -> some View {
        settingsNavRow(page, isSelected: { appState.selectedSettingsPage == page }) {
            appState.selectedSettingsPage = page
        }
    }
}

#if !FAUNA_KIDS
/// The Connected apps page with its plugin rows' settings link: the link pushes
/// the Bridges page, where the plugin's settings card sits.
private struct ConnectedAppsRoute: View {
    let reloadToken: Int
    @State private var showBridges = false

    var body: some View {
        ConnectedAppsView(reloadToken: reloadToken, onOpenBridges: { showBridges = true })
            .navigationDestination(isPresented: $showBridges) { BridgesView() }
    }
}
#endif
