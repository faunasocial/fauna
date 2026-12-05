import SwiftUI
import FaunaKit

/// The shared `ProfileView` as macOS hosts it, with the app's own jumps wired
/// in one place (iOS's twin is `ProfilePane`). Two hosts: the sidebar's
/// `profile` destination (`ContentView`) and the Contacts page's detail column
/// (`ContactSplitView`) — contacts.md § Relationship to Profile makes the
/// Profile the detail half of the Contacts list → detail pair
/// (`docs/goal/ui/README.md` § Navigation model → *Page shape per class*).
struct MacProfilePane: View {
    @Environment(MacAppState.self) private var appState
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
                // Conversations (mirrors linux start_dm + on_open_conversations).
                conversationsVM.startDirectMessage(actorIdHex: actorIdHex)
                appState.selectedSidebar = .conversations
            },
            postCardAppState: appState,
            onOpenFeed: { appState.selectedSidebar = .feed },
            onNavigateToPersonalization: {
                appState.selectedSidebar = .settings
                appState.selectedSettingsPage = .personalization
            }
        )
    }
}
