import Testing

#if DEBUG && (os(macOS) || os(iOS))
#if os(macOS)
import AppKit
#else
import UIKit
#endif
import SwiftUI

@testable import FaunaKit

// The explain component on macos and ios (`Core/Explain.swift`; `docs/goal/ui/README.md`
// § Placement, cost and explanation, rule 8) — the apple pin of tui's
// `walk::the_explain_component_opens_and_closes_by_keyboard`.
//
// Unit-level by design: no page explains anything yet, and under `swift test`
// neither seam a pressed popover could be read through is live — the in-process
// automation registry needs the e2e agent port, and SwiftUI builds no AppKit
// accessibility tree without an assistive client (measured 2026-11-22: the
// hosting view answered no children at all). The same file runs on an iOS
// simulator destination, the layout pinned through a UIKit hosting controller. So the transitions are pinned on
// the pure state the modifier drives, the `description` read on the registry's
// pure fold, and the paint by the real layout of a hosted view. The press,
// focus + Return, close and focus-back journey on the real app lands with the
// first page whose explanation moves (ui.yaml `components.explain`).

private let explanation = "What this button does, behind the explain component"

@Suite struct ExplainComponentTests {
    @Test func theControlIdFollowsTheApprovedPattern() {
        #expect(Ids.explainControl("feed-compose-button") == "feed-compose-button-explain")
    }

    @Test func closedUntilOpenedAndCloseHandsTheFocusBack() {
        var state = FaunaExplainState()
        #expect(!state.isOpen, "closed on arrival")
        #expect(state.owedFocus == nil)

        state.open()
        #expect(state.isOpen, "a press, or keyboard activation, opens it")
        #expect(state.owedFocus == nil, "opening leaves the focus to the popover")

        state.close()
        #expect(!state.isOpen, "explain-close closes it")
        #expect(state.owedFocus == .element, "and hands the focus back to the explained element")
    }

    @Test func thePlatformsOwnDismissalClosesLikeExplainClose() {
        var viaClose = FaunaExplainState()
        viaClose.open()
        viaClose.close()

        var viaEsc = FaunaExplainState()
        viaEsc.presentation(true)
        #expect(viaEsc.isOpen)
        viaEsc.presentation(false)
        #expect(viaEsc == viaClose, "Esc or a click outside is the same close, focus handed back")
    }

    @Test func closingAClosedOneOwesNothing() {
        var state = FaunaExplainState()
        state.close()
        #expect(state == FaunaExplainState(), "no focus is moved by a close that closed nothing")
    }

    @Test @MainActor func theRegistryPublishesTheExplanationAsTheDescription() {
        let bare = AutomationRegistry.Entry()
        #expect(AutomationRegistry.folding(bare, explanation: nil).attributes == nil)
        let folded = AutomationRegistry.folding(bare, explanation: explanation)
        #expect(folded.attributes?()["description"] == explanation)

        var own = AutomationRegistry.Entry()
        own.attributes = { ["description": "its own", "reason": ""] }
        let kept = AutomationRegistry.folding(own, explanation: explanation).attributes?()
        #expect(kept?["description"] == "its own", "a description the entry publishes itself wins")
        #expect(kept?["reason"] == "", "the fold keeps the entry's other attributes")
    }

    /// The real layout: an explained element is laid out wider than the same
    /// element alone, by the (i) control painted beside it.
    @Test @MainActor func theControlIsPaintedBesideTheElement() {
        let plain = fittingSize(Button("Probe") {}.fixedSize())
        let explained = fittingSize(Button("Probe") {}
            .faunaExplained("explain-probe-button", explanation)
            .fixedSize())
        #expect(plain.width > 0)
        #expect(explained.width > plain.width + 8,
                "the (i) control takes room beside the element (\(plain.width) → \(explained.width))")
        #expect(explained.height < plain.height + 8, "beside it, not below it")
    }

    @MainActor private func fittingSize(_ view: some View) -> CGSize {
        #if os(macOS)
        _ = NSApplication.shared
        return NSHostingView(rootView: view).fittingSize
        #else
        let host = UIHostingController(rootView: view)
        return host.sizeThatFits(in: CGSize(width: 10_000, height: 10_000))
        #endif
    }

    #if os(iOS)
    /// iOS: the open explanation's panel lays out its text and close button at a
    /// phone's compact width without overflowing it.
    @Test @MainActor func thePanelFitsAPhoneWidth() {
        let host = UIHostingController(rootView: FaunaExplainPanel(explanation: explanation, close: {}))
        let size = host.sizeThatFits(in: CGSize(width: 375, height: 10_000))
        #expect(size.width > 0 && size.width <= 375)
        #expect(size.height > 0)
    }
    #endif
}
#endif
