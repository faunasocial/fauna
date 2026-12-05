// Compiled out of release artifacts (`e2e-conventions.md` convention 15).
#if DEBUG && os(macOS)
import AppKit

/// The automation harness's key-window precondition, shared by the
/// `focus_move` / `switch_pane` walk (`FocusWalkTestCommand`) and the
/// `/element/click` routes (`InProcessAutomationServer`): a real click or
/// keystroke only ever reaches a window that is key, so a driven one first
/// makes its window key.
@MainActor
enum AutomationKeyWindow {
    /// Bring the app's window key + frontmost, and return it.
    ///
    /// **Why this is needed at all, and why it belongs here rather than in
    /// production launch code.** A real human pressing Tab can only do so in a
    /// window that is ALREADY key — that precondition is implicit, not
    /// something a person "does". But this app is launched in-process as a
    /// **bare binary** with no Dock/Finder activation
    /// (`apple-e2e-automation.md` § Architecture point 5), so `NSApp.keyWindow`
    /// is `nil` at launch — measured empirically (`test_ui_walk_sweep.py`'s
    /// first real macOS run, 2026-08-17): every other `automation*` route works
    /// with no key window because it calls SwiftUI bindings directly and never
    /// touches the AppKit responder chain, so this is the FIRST command class
    /// to expose the gap. Establishing the precondition here — never
    /// production code, and gated the same `#if DEBUG` as the rest of this
    /// file — makes the harness match reality rather than the mechanism fake
    /// one.
    @discardableResult
    static func ensure() -> NSWindow? {
        if let window = NSApp.keyWindow { return window }
        NSApp.activate(ignoringOtherApps: true)
        guard let window = NSApp.mainWindow
            ?? NSApp.windows.first(where: { $0.isVisible && $0.canBecomeKey })
        else {
            return nil
        }
        window.makeKeyAndOrderFront(nil)
        return window
    }
}

#endif
