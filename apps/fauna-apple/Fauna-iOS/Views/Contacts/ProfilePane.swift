import SwiftUI
import FaunaKit

/// The shared `ProfileView` as iOS hosts it, with the app's own jumps wired in
/// one place. Two hosts: the More hub's `profile` destination (`ContentView`)
/// and the Contacts page's detail column on an iPad window — contacts.md
/// § Relationship to Profile makes the Profile the detail half of the
/// Contacts list → detail pair, so medium and wider paint it beside the roster
/// (`docs/goal/ui/README.md` § Navigation model → *Page shape per class*).
struct ProfilePane: View {
    @Environment(AppState.self) private var appState
    @Environment(ConversationsVM.self) private var conversationsVM
    let actorId: String?
    let homeNestUrl: String?

    var body: some View {
        ProfileView(
            session: appState.session,
            actorId: actorId,
            homeNestUrl: homeNestUrl,
            onStartDm: { actorIdHex in
                // Seed the new-thread composer (shared FaunaKit) then switch to
                // the Conversations tab (mirrors linux start_dm).
                conversationsVM.startDirectMessage(actorIdHex: actorIdHex)
                appState.selectedTab = "conversations"
            },
            postCardAppState: appState,
            onOpenFeed: { appState.selectedTab = "feed" },
            onNavigateToPersonalization: {
                // Settings lives under the "more" tab on iOS (the feed
                // card's own jump, `FeedListView`). The Fauna Kids build has
                // no personalization page — and no Posts tab to jump from.
                #if !FAUNA_KIDS
                appState.selectedSettingsPage = .personalization
                appState.moreSelectedView = "settings"
                appState.selectedTab = "more"
                #endif
            }
        )
    }
}
