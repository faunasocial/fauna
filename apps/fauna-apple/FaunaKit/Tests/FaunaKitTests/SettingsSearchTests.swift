import Testing
@testable import FaunaKit

// Settings search on the Apple apps (`docs/goal/ui/settings.md` § Layout & flow
// item 0): the offered navs, a hit resolving to a sub-page this shell can open,
// and the owed focus (`SettingsSearchFocus`). The match itself is shared Rust,
// tested in `fauna-client-settings-search`.

@MainActor
@Test func offeredNavsFollowTheRailAnswerAndAlwaysOfferStatus() {
    let navs = SettingsPage.offeredNavs { page in
        page == .status || page == .mutedWords ? .absent : .possible
    }
    #expect(navs.first == "status")
    #expect(!navs.contains("muted-words"))
    #expect(navs.contains("general"))
}

#if !FAUNA_KIDS
@MainActor
@Test func aHitOpensASubPageThisShellCanResolve() {
    let navs = SettingsPage.offeredNavs { _ in .possible }
    let hits = settingsSearch(query: "engagement signals", offeredNavs: navs)
    let first = hits.first
    #expect(first?.element == Ids.personalizationShareSignalsToggle)
    #expect(SettingsPage(navId: first?.nav) == .personalization)
    // Every hit's nav resolves, so a result row never opens nothing.
    for hit in settingsSearch(query: "mail", offeredNavs: navs) {
        #expect(SettingsPage(navId: hit.nav) != nil, "unresolvable nav \(hit.nav)")
    }
}
#endif

@MainActor
@Test func aBlankQueryFindsNothing() {
    #expect(settingsSearch(query: "  ", offeredNavs: ["status"]).isEmpty)
}

@MainActor
@Test func anOwedFocusLandsOnlyOnItsEnabledTargetAndSettles() {
    let focus = SettingsSearchFocus()
    focus.owe("target")
    #expect(!focus.shouldTake("other", enabled: true))
    #expect(!focus.shouldTake("target", enabled: false), "a disabled control takes no focus")
    #expect(focus.shouldTake("target", enabled: true))
    focus.report("target", focused: true)
    #expect(focus.focused == "target")
    #expect(focus.owed == nil, "the debt settles once it lands")
    focus.report("other", focused: false)
    #expect(focus.focused == "target", "another control losing focus leaves it")
    focus.report("target", focused: false)
    #expect(focus.focused == nil)
}

@MainActor
@Test func aLandingWithNoKeyboardFocusSettlesAndHolds() {
    // macOS with Keyboard navigation off: the Toggle lands (in view, marked)
    // and never takes the keyboard focus (settings.md § Layout & flow item 0).
    let focus = SettingsSearchFocus()
    focus.owe("toggle")
    focus.land("toggle")
    #expect(focus.focused == "toggle", "the landing is reported without a keyboard focus")
    #expect(focus.owed == nil, "the landing settles the debt")
    focus.report("toggle", focused: false)
    #expect(focus.focused == "toggle", "a focus it never held is not lost")
    focus.leave("toggle")
    #expect(focus.focused == nil, "leaving the screen ends the landing")
}

@MainActor
@Test func aLandingThatTookTheKeyboardFocusEndsWithIt() {
    let focus = SettingsSearchFocus()
    focus.owe("field")
    focus.land("field")
    focus.report("field", focused: true)
    focus.report("field", focused: false)
    #expect(focus.focused == nil)
}

@MainActor
@Test func aNewerLandingReplacesAnOlderOne() {
    let focus = SettingsSearchFocus()
    focus.owe("first")
    focus.land("first")
    focus.owe("second")
    focus.land("second")
    #expect(focus.focused == "second")
    focus.leave("first")
    #expect(focus.focused == "second", "the older setting leaving does not clear the newer landing")
}

@MainActor
@Test func aNewerDebtReplacesAnOlderOne() {
    let focus = SettingsSearchFocus()
    focus.owe("first")
    focus.owe("second")
    #expect(!focus.shouldTake("first", enabled: true))
    #expect(focus.shouldTake("second", enabled: true))
}
