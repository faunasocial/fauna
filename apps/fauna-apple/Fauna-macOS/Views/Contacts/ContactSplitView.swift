import SwiftUI
import FaunaKit

struct ContactSplitView: View {
    @Environment(MacAppState.self) private var appState
    @Environment(FaunaClient.self) private var client: FaunaClient?
    @State private var vm = ContactsVM()
    @State private var selectedPeerId: String?
    /// Bumped by every row activation: the detail pane is keyed on the peer AND
    /// this count, so re-opening the selected contact loads their Profile afresh
    /// (its follow and contact state re-read) rather than keeping a stale one.
    @State private var profileOpens = 0
    /// The `contacts-view-segment` selection — the CardDAV Address Book is a
    /// separate store from the social contact graph below (contacts.md §
    /// Address Book segment).
    @State private var showAddressBook = false

    var body: some View {
        VStack(spacing: 0) {
            ContactsViewSegment(showAddressBook: $showAddressBook)
                .padding([.horizontal, .top], 12)

            // The page's own error — a refused knock action (a ward's dismiss of a
            // held knock, `family-safety.md` § Reach), a failed accept/confirm —
            // rendered at page level so it shows with no contact selected.

            if !showAddressBook, let error = vm.errorMessage {
                ErrorBanner(message: error)
                    .padding(.horizontal, 12)
            }

            if showAddressBook {
                AddressBookView(
                    pendingUidHash: appState.pendingContactUidHash,
                    onLocated: { appState.pendingContactUidHash = nil }
                )
            } else {
                // One pane in compact — the list the root, a selected contact
                // pushed over it — list + detail wider (`ByClassSplit`).
                ByClassSplit(showsDetail: selectedPeerId != nil,
                             onBack: { selectedPeerId = nil }) {
                    MacContactListView(vm: vm, selectedPeerId: $selectedPeerId,
                                       profileOpens: $profileOpens)
                } detail: {
                    // The detail column is the selected contact's Profile — the
                    // detail half of the Contacts pair (contacts.md
                    // § Relationship to Profile), as iOS paints it on an iPad
                    // window. A selected knock row opens its sender's Profile.
                    // Keyed on the peer and the open count, so a new selection
                    // — or the same row activated again — loads afresh.
                    Group {
                        if let peerId = selectedPeerId, opensProfile(peerId) {
                            MacProfilePane(actorId: peerId,
                                           homeNestUrl: vm.contacts.first { $0.peerId == peerId }?.homeNestUrl)
                                .id("\(peerId)#\(profileOpens)")
                        } else {
                            ContentUnavailableView(L.common.contacts,
                                systemImage: "person.crop.circle",
                                description: Text(L.contacts.noContactSelected))
                        }
                    }
                    .accessibilityElement(children: .contain)
                }
            }
        }
        .pageTitle(L.contacts.title)
        .accessibilityIdentifier(Ids.contactsView)
        // Presence anchor for `is_visible("contacts-view")`. Env-gated no-op.
        .automationValue(Ids.contactsView, text: { "" })
        // The drop below is REDUNDANT on macOS and carried for uniformity, as
        // `SearchVM`'s is: `tearDownSessionForSwitch()` sets `isOnboarded = false`,
        // which unmounts `MainWindowView` wholesale, so this view dies with the window
        // and its view model with it. That unmount IS the guarantee here
        // (`account-scoping.md` § The scoping taxonomy, the in-memory corollary: an app
        // whose drop rides a shell teardown must say where the guarantee comes from) —
        // which is exactly what iOS does not have, and why the seam lives on the view
        // model rather than at either site .
        // The key also moves from `client != nil` to the client INSTANCE: the boolean
        // cannot see a swap that keeps it true, which is the shape a re-login has.
        .task(id: SessionKey(client)) {
            guard let client, let actorId = appState.session.actorId else {
                vm.reset()
                return
            }
            vm.configure(api: client.api, actorId: actorId, familyStatus: appState.familyStatus,
                archiveLinks: client.archiveLinks)
            await vm.refresh()
            appState.lastContacts = vm.contacts
            appState.lastKnocks = vm.knocks
        }
        // Keep the state-protocol roster mirror on the page's own roster: an
        // accept, a confirm or a block re-reads `vm.contacts` without passing the
        // hooks here, and a stale `data.contacts` hides which home a row carried
        // when its tap opened the profile (e2e convention 6).
        .onChange(of: vm.contacts.map { "\($0.peerId)|\($0.status)|\($0.homeNestUrl ?? "")" }) {
            appState.lastContacts = vm.contacts
            appState.lastKnocks = vm.knocks
        }
        // Re-pull knocks + contacts on WS-RPC reconnect (mirrors linux).
        .onReconnect {
            await vm.refresh()
            appState.lastContacts = vm.contacts
            appState.lastKnocks = vm.knocks
        }
        // Re-pull on an inbound `fauna.knock` push, so a contact request arriving while
        // this screen is mounted appears live with no navigation (mirrors windows/android).
        .onKnockReceived {
            await vm.refresh()
            appState.lastContacts = vm.contacts
            appState.lastKnocks = vm.knocks
        }
        // A `search-result-item` Contact-arm deep link switches to the
        // Address Book segment (`AddressBookView` above does the actual
        // locate, once mounted) — `showAddressBook` is this view's own local
        // state, unreachable from Search directly.
        .task(id: appState.pendingContactUidHash) {
            if appState.pendingContactUidHash != nil { showAddressBook = true }
        }
        // A `notification-item` Knock-arm deep link goes the other way: the
        // pending knocks render on the PEOPLE segment, and the segment is
        // sticky, so a user last left on the Address Book would land on a page
        // with no `knock-request-item` on it (`behavior/notifications.md`
        // § Deep-link destinations). Mirrors iOS `ContactsView`.
        .task(id: appState.pendingKnockSenderId) {
            guard appState.pendingKnockSenderId != nil else { return }
            showAddressBook = false
            appState.pendingKnockSenderId = nil
        }
    }

    /// Whether a selected row shows the person's Profile. Always, except in the
    /// Fauna Kids build, where only a CONFIRMED contact's does: D-K5 excises
    /// profiles of non-contacts (account-age-band.md § The account age band) —
    /// iOS `ContactsView.opensProfile`, android's `ContactsScreen.kt`.
    private func opensProfile(_ peerId: String) -> Bool {
        #if FAUNA_KIDS
        vm.contacts.first { $0.peerId == peerId }?.status == "confirmed"
        #else
        true
        #endif
    }
}
