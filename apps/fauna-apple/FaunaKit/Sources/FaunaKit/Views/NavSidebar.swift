import SwiftUI

/// The primary navigation of a window wider than compact
/// (`docs/goal/ui/README.md` § Navigation model → *Navigation shape per
/// class*): every destination in one column — a labelled sidebar in
/// `expanded` and `large`, a narrow icon rail in `medium` with the label on
/// hover or focus (and always as the accessibility label). Compact paints the
/// bottom bar + ``MoreHubList`` instead; the destinations are the same
/// ``MoreHubItem/primary(includeFeed:)`` + ``MoreHubItem/catalogue(includeBridges:)``,
/// so a selection keeps its destination across a class change.
///
/// Each row is `{id}-tab`, the page-nav id every app carries, registered with
/// the in-process driver and publishing `state` on for the destination in
/// force (off for the rest), the one-of-N current-choice signal. What opening
/// a row means is the host's (`onOpen`); the rail-or-sidebar choice is the
/// host's reading of ``FaunaLayout/layoutClass``, never a breakpoint here.
public struct FaunaNavSidebar: View {
    private let items: [MoreHubItem]
    private let selection: String?
    private let rail: Bool
    private let onOpen: (MoreHubItem) -> Void

    /// The rail's width and the sidebar's, in points.
    static let railWidth: CGFloat = 72
    static let sidebarWidth: CGFloat = 240

    public init(
        items: [MoreHubItem],
        selection: String?,
        rail: Bool,
        onOpen: @escaping (MoreHubItem) -> Void
    ) {
        self.items = items
        self.selection = selection
        self.rail = rail
        self.onOpen = onOpen
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: rail ? .center : .leading, spacing: 2) {
                ForEach(items) { item in
                    row(item)
                }
            }
            .padding(.vertical, 8)
            .padding(.horizontal, rail ? 4 : 8)
        }
        .frame(width: rail ? Self.railWidth : Self.sidebarWidth)
        .background(.bar)
    }

    private func row(_ item: MoreHubItem) -> some View {
        let selected = selection == item.id
        return Button {
            onOpen(item)
        } label: {
            Group {
                if rail {
                    Image(systemName: item.systemImage)
                        .font(.title3)
                        .frame(maxWidth: .infinity, minHeight: 44)
                } else {
                    Label(item.label, systemImage: item.systemImage)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .padding(.horizontal, 10)
                }
            }
            .contentShape(Rectangle())
            .background(
                RoundedRectangle(cornerRadius: 8)
                    .fill(selected ? Color.accentColor.opacity(0.18) : Color.clear)
            )
            .foregroundStyle(selected ? Color.accentColor : Color.primary)
        }
        .buttonStyle(.plain)
        .help(item.label)
        .accessibilityLabel(item.label)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("\(item.id)-tab")
        .automationActivate(
            "\(item.id)-tab",
            attributes: { ["state": selected ? "on" : "off"] }
        ) { onOpen(item) }
    }
}
