import SwiftUI

/// How many panes a page paints side by side at a layout class
/// (`docs/goal/ui/README.md` § Navigation model → *Page shape per class*):
/// compact is one pane, a push stack; medium and expanded are two, list and
/// detail, a page's third pane pushed over the second (the list staying
/// beside it); large adds the third pane where the page has one. The rule is
/// shared Rust's (`fauna_core::presentation::PaneShape::of`, the UniFFI
/// `paneShape`, which says which panes paint); this is its pane count with
/// the deepest pane open, read by ``ByClassSplit`` and the pages that only
/// need the count. A three-region page (Events) reads `paneShape` itself.
public enum PageShape: Equatable, Sendable {
    /// One pane: the list the root, the detail pushed over it.
    case pushStack
    /// List and detail side by side.
    case twoPanes
    /// List, detail and context side by side.
    case threePanes

    /// The shape of a page at `layoutClass`; `hasThirdPane` says whether the
    /// page has a context pane at all (most pages do not).
    public static func of(_ layoutClass: LayoutClass, hasThirdPane: Bool = false) -> PageShape {
        let panes: UInt8 = hasThirdPane ? 3 : 2
        let deepest = paneShape(layoutClass: layoutClass, panes: panes, rootPanes: 1, depth: panes - 1)
        switch deepest.shown.filter({ $0 }).count {
        case 1: return .pushStack
        case 3: return .threePanes
        default: return .twoPanes
        }
    }

    /// The panes painted side by side.
    public var paneCount: Int {
        switch self {
        case .pushStack: return 1
        case .twoPanes: return 2
        case .threePanes: return 3
        }
    }
}

/// A list + detail page shaped by the window's layout class (``PageShape``),
/// shared by macos and ios (priority #2): medium and wider paint the list
/// beside the detail in a two-column `NavigationSplitView`; compact paints ONE
/// pane, a push stack.
///
/// The compact push stack is the app's own when it passes `compact` — iOS
/// keeps its native `NavigationStack` there, with the system back and the
/// navigation bar its iPhone pages always had; without it (macos) the list is
/// the root and the detail is pushed over it through ``PushedPane`` while
/// `showsDetail` holds.
///
/// The selection is the page's own state, never this view's, so it survives a
/// class change both ways (the README's *The selection survives a class
/// change*): widening a compact window that shows a detail gives list + that
/// detail; narrowing a window with a selection gives the detail with back.
/// `onBack` clears whatever `showsDetail` reads.
public struct ByClassSplit<ListPane: View, Detail: View, Compact: View>: View {
    let showsDetail: Bool
    let onBack: () -> Void
    let list: () -> ListPane
    let detail: () -> Detail
    let compact: (() -> Compact)?

    /// The compact shape is the app's own push stack.
    public init(@ViewBuilder list: @escaping () -> ListPane,
                @ViewBuilder detail: @escaping () -> Detail,
                @ViewBuilder compact: @escaping () -> Compact) {
        self.showsDetail = false
        self.onBack = {}
        self.list = list
        self.detail = detail
        self.compact = compact
    }

    public var body: some View {
        if PageShape.of(FaunaLayout.shared.layoutClass) == .pushStack {
            if let compact {
                compact()
            } else if showsDetail {
                PushedPane(onBack: onBack) { detail() }
            } else {
                list()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        } else {
            #if os(iOS)
            // Both columns stay painted at every orientation: left to itself an
            // iPad split in portrait shows the detail alone and slides the list
            // in over it, which is one pane, not the two the class decides.
            NavigationSplitView(columnVisibility: .constant(.all)) {
                list()
            } detail: {
                // The detail column keeps a navigation bar of its own for the
                // title and toolbar its screen sets, as the pushed screen had.
                NavigationStack { detail() }
            }
            .navigationSplitViewStyle(.balanced)
            // The class decides the panes, never UIKit's size class: a phone
            // in landscape is medium by width yet horizontally compact, and a
            // compact size class collapses the split to its list column — the
            // detail laid out but never in the window, so the thread could not
            // be reached at all. Nothing in the apps reads the size class.
            .environment(\.horizontalSizeClass, .regular)
            #else
            NavigationSplitView {
                list()
            } detail: {
                detail()
            }
            #endif
        }
    }
}

extension ByClassSplit where Compact == EmptyView {
    /// The compact shape is the list, with the detail pushed over it through
    /// ``PushedPane`` while `showsDetail` holds; `onBack` closes it.
    public init(showsDetail: Bool,
                onBack: @escaping () -> Void,
                @ViewBuilder list: @escaping () -> ListPane,
                @ViewBuilder detail: @escaping () -> Detail) {
        self.showsDetail = showsDetail
        self.onBack = onBack
        self.list = list
        self.detail = detail
        self.compact = nil
    }
}

/// A pane pushed over its list in a compact window (or over a wider page's
/// second pane): a back control above it runs `onBack`, returning to what it
/// was pushed over. The control carries no element id of its own — no
/// ui.yaml id names it (rule A), and Esc does the same where the page binds it.
public struct PushedPane<Content: View>: View {
    let onBack: () -> Void
    let content: () -> Content

    public init(onBack: @escaping () -> Void, @ViewBuilder content: @escaping () -> Content) {
        self.onBack = onBack
        self.content = content
    }

    public var body: some View {
        VStack(spacing: 0) {
            HStack {
                Button { onBack() } label: {
                    Label(L.common.back, systemImage: "chevron.left")
                }
                .buttonStyle(.plain)
                Spacer()
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            content()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
