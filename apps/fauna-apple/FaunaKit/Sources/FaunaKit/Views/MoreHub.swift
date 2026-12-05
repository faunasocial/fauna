import SwiftUI

/// One destination of the compact More hub (`docs/goal/ui/README.md`
/// § Navigation model → *Navigation shape per class*, compact): the canonical
/// view name the state protocol uses, its label and its glyph.
public struct MoreHubItem: Identifiable, Hashable, Sendable {
    /// The canonical view name (`{id}-tab` is the row's element id).
    public let id: String
    public let label: String
    public let systemImage: String

    public init(id: String, label: String, systemImage: String) {
        self.id = id
        self.label = label
        self.systemImage = systemImage
    }

    /// The bottom bar's primary destinations (Conversations / Feed / Contacts),
    /// the head of every wider class's rail or sidebar
    /// (`docs/goal/ui/README.md` § Navigation model → *Navigation shape per
    /// class*). `includeFeed` is false only in the Fauna Kids build, which has
    /// no Feed.
    public static func primary(includeFeed: Bool = true) -> [MoreHubItem] {
        var items: [MoreHubItem] = [
            .init(id: "conversations", label: L.conversations.list.title,
                  systemImage: "bubble.left.and.bubble.right"),
        ]
        if includeFeed {
            items.append(.init(id: "feed", label: L.common.feed,
                               systemImage: "antenna.radiowaves.left.and.right"))
        }
        items.append(.init(id: "contacts", label: L.common.contacts, systemImage: "person.2"))
        return items
    }

    /// Every destination a compact window keeps off its bottom bar
    /// (Conversations / Feed / Contacts / More), in ui.yaml's
    /// `navigation.layouts.mobile.more` order — the ONE catalogue macos and
    /// ios paint (priority #1). `devices` and `files` are Settings sub-pages
    /// since the 2026-06-28 unification, so they are not rows here; the gated
    /// `admin-tab` / `family-tab` sit on the Settings root (ui.yaml
    /// `navigation.gated_tabs`). Labels reuse the canonical key of each nav
    /// concept. `includeBridges` is false only in the Fauna Kids build, which
    /// excises every bridge and so its destination.
    public static func catalogue(includeBridges: Bool = true) -> [MoreHubItem] {
        var items: [MoreHubItem] = [
            .init(id: "profile", label: L.profile.title, systemImage: "person.text.rectangle"),
            .init(id: "events", label: L.events.title, systemImage: "calendar"),
            .init(id: "media", label: L.media.title, systemImage: "photo.on.rectangle"),
            .init(id: "backups", label: L.backups.title, systemImage: "externaldrive"),
        ]
        if includeBridges {
            items.append(.init(id: "bridges", label: L.common.bridges, systemImage: "network"))
        }
        items += [
            .init(id: "notifications", label: L.common.notifications, systemImage: "bell"),
            // The standalone Moderation queue (moderation.md § Architectural
            // rules 1) — a More entry wherever the wide layout has it in the nav.
            .init(id: "moderation", label: L.common.moderation, systemImage: "shield.checkered"),
            .init(id: "settings", label: L.common.settings, systemImage: "gearshape"),
        ]
        return items
    }
}

/// The More hub's root list (`more-view`): one `{id}-tab` row per destination,
/// each registered with the in-process driver so a gesture-bound test reaches
/// a page through `more-tab` the way a human does. Shared by ios (inside its
/// More tab's `NavigationStack`) and macos (its compact window's More page);
/// what opening a row means is the host's (`onOpen`).
public struct MoreHubList: View {
    private let items: [MoreHubItem]
    private let onOpen: (MoreHubItem) -> Void

    public init(items: [MoreHubItem], onOpen: @escaping (MoreHubItem) -> Void) {
        self.items = items
        self.onOpen = onOpen
    }

    public var body: some View {
        List(items) { item in
            Button {
                onOpen(item)
            } label: {
                Label(item.label, systemImage: item.systemImage)
            }
            .accessibilityIdentifier("\(item.id)-tab")
            .automationActivate("\(item.id)-tab") { onOpen(item) }
        }
        .accessibilityIdentifier(Ids.moreView)
        // The landmark registered with the in-process driver too: an
        // identifier alone is invisible to it, and a container needs its own
        // record for `is_visible` / `wait_for`.
        .automationValue(Ids.moreView, text: { "" })
    }
}

/// `more-back-button`: returns an opened More destination to the hub's root
/// list. The host places it (ios: the navigation bar's leading item; macos: the
/// compact page's header) and owns what leaving means (`action`).
public struct MoreBackButton: View {
    private let action: () -> Void

    public init(action: @escaping () -> Void) {
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            Label(L.common.back, systemImage: "chevron.left")
        }
        .accessibilityIdentifier(Ids.moreBackButton)
        .automationActivate(Ids.moreBackButton) { action() }
    }
}
