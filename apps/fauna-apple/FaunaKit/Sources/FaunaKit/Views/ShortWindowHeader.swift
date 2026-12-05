import SwiftUI

/// The short-window rule for page headers and toolbars (`docs/goal/ui/README.md`
/// § Navigation model → *Floors — width and height*): in a short window, at any
/// class, a page's header and toolbars scroll with the content instead of
/// staying pinned.
///
/// On ios a page's header is its navigation bar (the title, `page-heading`,
/// and every toolbar item the page puts there), plus any in-page header a page
/// paints above its scroll content (the thread's `ThreadHeader`). The modifier
/// reads the first scroll view of the page it wraps: scrolling the content on
/// (toward its end) takes the header away with it, scrolling back or reaching
/// the top brings it back — the platform's own scroll-away bar. It answers
/// only while `FaunaLayout.isShort`; a tall window keeps every header pinned.
/// A page's in-page header reads the answer from
/// ``EnvironmentValues/faunaHeaderScrolledAway``.
///
/// macos is never short (its window floor is the short line), so the modifier
/// is inert there; on ios it needs `onScrollGeometryChange` (iOS 18), so an
/// iOS 17 device keeps its headers pinned.
struct ShortWindowHeaderModifier: ViewModifier {
    /// The header has scrolled away with the content. Read only while the
    /// window is short (``away``).
    @State private var scrolledAway = false
    @State private var last: ScrollReading?

    /// The scroll distance that counts as a deliberate scroll either way —
    /// past the jitter a settling list or a growing composer makes.
    private static let travel: CGFloat = 12

    struct ScrollReading: Equatable {
        /// Distance scrolled from the top of the content.
        let offset: CGFloat
        /// The visible height of the scroll view.
        let container: CGFloat
    }

    private var away: Bool { FaunaLayout.shared.isShort && scrolledAway }

    func body(content: Content) -> some View {
        #if os(iOS)
        if #available(iOS 18.0, *) {
            content
                .onScrollGeometryChange(for: ScrollReading.self) { geometry in
                    ScrollReading(
                        offset: geometry.contentOffset.y + geometry.contentInsets.top,
                        container: geometry.containerSize.height)
                } action: { _, reading in
                    update(reading)
                }
                .toolbar(away ? .hidden : .automatic, for: .navigationBar)
                .environment(\.faunaHeaderScrolledAway, away)
        } else {
            content
        }
        #else
        content
        #endif
    }

    private func update(_ reading: ScrollReading) {
        defer { last = reading }
        guard FaunaLayout.shared.isShort else {
            scrolledAway = false
            return
        }
        if reading.offset <= 1 {
            scrolledAway = false
            return
        }
        // A header leaving or returning resizes the scroll view, and a list
        // already at its end then moves its offset by as much: that is the
        // header's own doing, never a scroll, so it decides nothing.
        guard let last, abs(last.container - reading.container) < 0.5 else { return }
        let moved = reading.offset - last.offset
        if moved > Self.travel {
            scrolledAway = true
        } else if moved < -Self.travel {
            scrolledAway = false
        }
    }
}

private struct FaunaHeaderScrolledAwayKey: EnvironmentKey {
    static let defaultValue = false
}

public extension EnvironmentValues {
    /// The page's header has scrolled away with its content in a short window
    /// (``ShortWindowHeaderModifier``). A page that paints its own header above
    /// its scroll content hides it while this is `true`.
    var faunaHeaderScrolledAway: Bool {
        get { self[FaunaHeaderScrolledAwayKey.self] }
        set { self[FaunaHeaderScrolledAwayKey.self] = newValue }
    }
}

public extension View {
    /// Let this page's header and toolbars scroll with its content in a short
    /// window (``ShortWindowHeaderModifier``). ``pageTitle(_:)`` carries it;
    /// a page titled with a bare `navigationTitle` wears it beside that.
    func faunaShortWindowHeader() -> some View {
        modifier(ShortWindowHeaderModifier())
    }
}
