import SwiftUI
import FaunaKit

/// The pieces of the main window while its layout class is compact
/// (`docs/goal/ui/README.md` § Navigation model): the bottom bar Conversations /
/// Feed / Contacts / More, and the one-line header carrying the push stack's
/// back affordance. `MainWindowView` paints them in place of the split view's
/// sidebar column, so no `{page}-tab` is ever registered twice.

/// The bar's four entries, `{page}-tab` as on every other app's page nav.
struct CompactTabBar: View {
    @Environment(MacAppState.self) private var appState

    private static let barItems: [SidebarItem] = [.conversations, .feed, .contacts]

    /// The bar entry in force: a page on the bar, else More (the hub, or a
    /// destination opened from it).
    private var current: String {
        if !appState.moreHubShown, Self.barItems.contains(appState.selectedSidebar) {
            return appState.selectedSidebar.rawValue
        }
        return "more"
    }

    var body: some View {
        HStack(spacing: 0) {
            ForEach(Self.barItems) { item in
                entry(id: "\(item.rawValue)-tab", label: item.label,
                      systemImage: item.systemImage, isOn: current == item.rawValue) {
                    appState.clearProfileTarget("\(item.rawValue)-tab")
                    appState.moreHubShown = false
                    appState.selectedSidebar = item
                }
            }
            entry(id: Ids.moreTab, label: L.common.more, systemImage: "ellipsis",
                  isOn: current == "more") {
                appState.moreHubShown = true
            }
        }
        .padding(.vertical, 4)
        .background(.bar)
    }

    private func entry(id: String, label: String, systemImage: String, isOn: Bool,
                       action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 2) {
                Image(systemName: systemImage)
                Text(label).font(.caption2).lineLimit(1)
            }
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(isOn ? Color.accentColor : Color.secondary)
        .accessibilityIdentifier(id)
        // `state` on for the entry in force, off for the rest — the one-of-N
        // current-choice signal every app's page nav carries (ios's tab bar).
        .automationActivate(id, attributes: { ["state": isOn ? "on" : "off"] }) { action() }
    }
}

/// What the compact window's page area shows, decided once so the header and
/// the content never disagree.
enum CompactPage: Equatable {
    /// The More hub's root list.
    case hub
    /// A page on the bar: no back affordance.
    case barPage
    /// The Settings / Admin rail, the root of the shell's push stack.
    case shellRoot(SidebarItem)
    /// A Settings / Admin sub-page pushed over its rail.
    case shellPage(SidebarItem)
    /// A destination opened from the hub.
    case hubPage

    @MainActor
    static func of(_ appState: MacAppState) -> CompactPage {
        if appState.moreHubShown { return .hub }
        switch appState.selectedSidebar {
        case .conversations, .feed, .contacts:
            return .barPage
        case .settings, .admin:
            return appState.compactShellAtRoot
                ? .shellRoot(appState.selectedSidebar) : .shellPage(appState.selectedSidebar)
        default:
            return .hubPage
        }
    }
}

/// The compact page's header: the push stack's back affordance, or nothing on
/// a bar page and on the hub.
///
/// - a hub destination and the Settings root: `more-back-button`, back to the
///   hub (the Admin root needs none: its rail carries `admin-nav-back`);
/// - a Settings / Admin sub-page: `settings-nav-back` / `admin-nav-back`, back
///   to the shell's rail — the rail itself is not painted while a sub-page is,
///   so each id is mounted once.
struct CompactPageHeader: View {
    @Environment(MacAppState.self) private var appState

    var body: some View {
        switch CompactPage.of(appState) {
        case .hub, .barPage, .shellRoot(.admin):
            EmptyView()
        case .hubPage, .shellRoot:
            bar { MoreBackButton { appState.moreHubShown = true } }
        case .shellPage(let shell):
            bar { railBack(shell) }
        }
    }

    private func bar(@ViewBuilder _ content: () -> some View) -> some View {
        HStack {
            content().buttonStyle(.plain)
            Spacer()
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
    }

    @ViewBuilder
    private func railBack(_ shell: SidebarItem) -> some View {
        if shell == .admin {
            Button { appState.compactShellAtRoot = true } label: {
                Label(L.common.back, systemImage: "chevron.left")
            }
            .accessibilityIdentifier(Ids.adminNavBack)
            .automationActivate(Ids.adminNavBack) { appState.compactShellAtRoot = true }
        } else {
            Button { appState.compactShellAtRoot = true } label: {
                Label(L.common.back, systemImage: "chevron.left")
            }
            .accessibilityIdentifier(Ids.settingsNavBack)
            .automationActivate(Ids.settingsNavBack) { appState.compactShellAtRoot = true }
        }
    }
}

/// `search-query-field` in a compact window, which has no sidebar column for
/// `SidebarSearchField`'s `.searchable(placement: .sidebar)`: a plain field in
/// real layout above the page, mounted only while the search bar is shown.
struct CompactSearchField: View {
    @Binding var query: String
    let onSubmit: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField(L.searchPage.searchMessages, text: $query)
                .textFieldStyle(.plain)
                .onSubmit(onSubmit)
                .accessibilityIdentifier(Ids.searchQueryField)
                .automationField(Ids.searchQueryField, text: $query)
        }
        .padding(8)
        .background(.bar)
    }
}
