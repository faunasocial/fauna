import SwiftUI
import os
#if canImport(UIKit)
import UIKit
#endif

/// The apple apps' ONE observer of the window's size (`docs/goal/ui/README.md`
/// § Navigation model → *Where the class is decided: once, in shared Rust*).
///
/// The root view of each app's main window wears ``SwiftUI/View/faunaLayoutObserver()``,
/// which reports the window's size in points and the person's text scale
/// here; the class comes from the shared `layoutClassFromScaledWidth`
/// (`fauna_core::presentation::LayoutClass::from_scaled_width`) and the short
/// reading from `layoutIsShort`, so no page and neither app carries a
/// breakpoint of its own. Views read the class through
/// `@Environment(FaunaLayout.self)`; the presentation seam
/// (``FaunaPresentation/layoutClass``) and the state protocol's
/// `layout_class` read the same value through ``current``.
@MainActor
@Observable
public final class FaunaLayout {
    /// The one observer every main-window root reports to.
    public static let shared = FaunaLayout()

    /// The window's layout class; `medium` until the first size arrives.
    public private(set) var layoutClass: LayoutClass = .medium
    /// The window is under the short line (ui/README.md § Navigation model →
    /// *Floors — width and height*).
    public private(set) var isShort = false
    /// The observed window content's height in points, as last measured —
    /// what a short window's composer cap is a third of (``composerMaxHeight``).
    /// 0 until the first size arrives.
    public private(set) var windowHeight: CGFloat = 0
    /// The observed window content's width in points, as last measured — what
    /// a sheet or dialog's width is capped by (``SwiftUI/View/faunaSheetWidth(_:)``).
    /// 0 until the first size arrives.
    public private(set) var windowWidth: CGFloat = 0
    /// A text input holds the focus — on iOS, the software keyboard is up
    /// (the input that raised it is the one focused). Always false on macos.
    public private(set) var textInputActive = false

    /// The compact bottom bar gives up its height: a short window in
    /// `compact` while a text input holds the focus (ui/README.md § Navigation
    /// model → *Floors — width and height*). A rail or sidebar never hides.
    public var hidesCompactBar: Bool {
        layoutClass == .compact && isShort && textInputActive
    }

    /// The tallest a composer may grow: a third of the window's height in a
    /// short window, `nil` (the composer's own line cap alone) otherwise
    /// (ui/README.md § Navigation model → *Floors — width and height*: "a
    /// composer is one line that grows to at most a third of the window's
    /// height"). A macos window is never short, so it is always `nil` there.
    public var composerMaxHeight: CGFloat? {
        guard isShort, windowHeight > 0 else { return nil }
        return windowHeight / 3
    }

    private var lastSize: CGSize?
    private var lastTextScale = 1.0

    /// The class read off any thread — the presentation seam's static
    /// functions and the state serializer. Written only by ``observe``.
    public nonisolated static var current: LayoutClass {
        currentBox.withLock { $0 }
    }

    /// The class the state protocol publishes as `layout_class`, the shared
    /// `LayoutClass::as_str`'s spelling: the class whose shell is on screen
    /// once a shell has said so (``painted(_:)``), else `current`. The class
    /// is decided the moment the size arrives but painted a render later, so
    /// publishing the decision alone let a driver that waited for the class
    /// drive the shell it was replacing (measured 2026-11-21: the macos walk's
    /// first `switch_pane` after a move to compact found no page region).
    public nonisolated static var currentName: String {
        layoutClassName(class: paintedBox.withLock { $0 } ?? current)
    }

    private nonisolated static let currentBox = OSAllocatedUnfairLock(uncheckedState: LayoutClass.medium)
    private nonisolated static let paintedBox = OSAllocatedUnfairLock<LayoutClass?>(uncheckedState: nil)

    /// A window shell names the class it is painting, once it is on screen;
    /// `nil` when no shell that paints by class is mounted (macos's
    /// onboarding window). A shell that never calls this (ios today) leaves
    /// `layout_class` reading the decided class.
    public func painted(_ shown: LayoutClass?) {
        Self.paintedBox.withLock { $0 = shown }
    }

    /// The observed window content's size in points, as last measured — the
    /// state protocol's `layout_size` (`fauna_e2e_agent::LAYOUT_SIZE_KEY`), so
    /// a test can measure that a window really reaches the 320-point floor
    /// rather than read a class that any width under 600 answers. `nil`
    /// until the first size arrives.
    public nonisolated static var currentSize: CGSize? {
        sizeBox.withLock { $0 }
    }

    private nonisolated static let sizeBox = OSAllocatedUnfairLock<CGSize?>(uncheckedState: nil)

    /// The widest line running text paints (`ui/README.md` § Navigation model
    /// → *Reading width is capped at every class*), the shared
    /// `layout::READING_MAX_UNITS` — macOS has no app-wide text scale, and
    /// iOS's widest phone never reaches it.
    public nonisolated static let readingMaxWidth = CGFloat(layoutMetrics().readingMaxUnits)

    init() {}

    /// A new size (points) or text scale for the observed window.
    func observe(size: CGSize? = nil, textScale: Double? = nil) {
        if let size { lastSize = size }
        if let textScale { lastTextScale = textScale }
        guard let size = lastSize, size.width > 0 else { return }
        let scale = lastTextScale > 0 ? lastTextScale : 1.0
        let decided = layoutClassFromScaledWidth(logicalWidth: Double(size.width), textScale: scale)
        let short = layoutIsShort(logicalHeight: Double(size.height), textScale: scale)
        Self.currentBox.withLock { $0 = decided }
        Self.sizeBox.withLock { $0 = size }
        if decided != layoutClass { layoutClass = decided }
        if short != isShort { isShort = short }
        if abs(size.height - windowHeight) > 0.5 { windowHeight = size.height }
        if abs(size.width - windowWidth) > 0.5 { windowWidth = size.width }
    }

    /// The width a sheet or dialog that would like `ideal` points takes: its
    /// ideal, capped by the window it is raised over — a dialog or sheet never
    /// asks for more than the window (`docs/goal/ui/README.md` § Navigation
    /// model → *Floors — width and height*). `ideal` until the first size.
    public func sheetWidth(_ ideal: CGFloat) -> CGFloat {
        windowWidth > 0 ? min(ideal, windowWidth) : ideal
    }

    /// The software keyboard rose or fell.
    func observe(textInputActive active: Bool) {
        if active != textInputActive { textInputActive = active }
    }

    /// The person's text scale for `size` — 1.0 at the platform's default
    /// text size. iOS reads Dynamic Type through `UIFontMetrics`; macOS has
    /// no app-wide text scale, so its scale is 1.0.
    static func textScale(for size: DynamicTypeSize) -> Double {
        #if canImport(UIKit) && !os(watchOS)
        let traits = UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(size))
        let base: CGFloat = 17
        return Double(UIFontMetrics.default.scaledValue(for: base, compatibleWith: traits) / base)
        #else
        return 1.0
        #endif
    }
}

private struct FaunaLayoutObserving: ViewModifier {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGSize.self) { proxy in
                proxy.size
            } action: { size in
                FaunaLayout.shared.observe(size: size, textScale: FaunaLayout.textScale(for: dynamicTypeSize))
            }
            .onChange(of: dynamicTypeSize, initial: true) { _, size in
                FaunaLayout.shared.observe(textScale: FaunaLayout.textScale(for: size))
            }
            #if canImport(UIKit) && !os(watchOS)
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
                FaunaLayout.shared.observe(textInputActive: true)
            }
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
                FaunaLayout.shared.observe(textInputActive: false)
            }
            #endif
            .environment(FaunaLayout.shared)
    }
}

extension View {
    /// Report this view's size to ``FaunaLayout`` — worn once, by the root of
    /// each app's main window, and nowhere else.
    public func faunaLayoutObserver() -> some View {
        modifier(FaunaLayoutObserving())
    }

    /// Size a sheet, dialog or onboarding view that would like `ideal` points
    /// of width: its ideal, capped by the window (``FaunaLayout/sheetWidth(_:)``)
    /// — never a fixed width or a minimum above the window. `minHeight` /
    /// `idealHeight` pass through. Worn in place of `.frame(width:)` /
    /// `.frame(minWidth:)` on every such surface.
    public func faunaSheetWidth(
        _ ideal: CGFloat, minHeight: CGFloat? = nil, idealHeight: CGFloat? = nil
    ) -> some View {
        modifier(FaunaSheetWidth(ideal: ideal, minHeight: minHeight, idealHeight: idealHeight))
    }
}

private struct FaunaSheetWidth: ViewModifier {
    let ideal: CGFloat
    let minHeight: CGFloat?
    let idealHeight: CGFloat?

    func body(content: Content) -> some View {
        let width = FaunaLayout.shared.sheetWidth(ideal)
        #if os(macOS)
        // A macOS sheet takes its content's size, so the width is set.
        content.frame(width: width)
            .frame(minHeight: minHeight, idealHeight: idealHeight)
        #else
        // An iOS sheet is as wide as the system makes it; the width is only a
        // floor, so content still fills a wider sheet.
        content.frame(minWidth: width)
            .frame(minHeight: minHeight, idealHeight: idealHeight)
        #endif
    }
}
