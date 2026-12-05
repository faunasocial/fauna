import Testing
@testable import FaunaKit

// ui/README.md § Offer only what is possible → The presentation answer: its
// type, its seam and the containers. The apple apps have no in-process walk,
// so these stand in for the walks doc's `shown-as-answered` invariant: the
// seam's sort and the Settings entry, run over a fixture table with one
// back-tier row on the `overflow` surface and one settings-tier row whose
// surface is another Settings sub-page, put every element in the container
// the shared `container_on` ruling names — and a page whose rows are all
// first-tier comes back exactly as declared.
//
// The fixture answers are assembled the way `Presentation::of` assembles
// them (the row's tier for the class, its surface); the container ruling
// itself is the UniFFI face's, never re-spelled here.

private let page = "notifications"
private let otherSubPage = "settings-privacy"

private func row(_ id: String, _ tier: Tier, _ surface: String, on home: String = page) -> FfiPlacement {
    FfiPlacement(
        page: home, id: id,
        tier: TierByClass(compact: tier, medium: tier, expanded: tier, large: tier),
        surface: surface, shownWhen: nil, possibility: nil)
}

private func fixture(_ rows: [FfiPlacement]) -> FaunaPlacementSource {
    FaunaPlacementSource(
        row: { p, id in rows.first { $0.page == p && $0.id == id } },
        settingsRows: { surface, _ in rows.filter { $0.surface == surface && $0.page != surface } },
        answer: { p, id, _, possibility, governed in
            let r = rows.first { $0.page == p && $0.id == id }
            return Presentation(
                possibility: possibility, relevance: governed,
                tier: r?.tier.medium ?? .first, surface: r?.surface ?? "page")
        })
}

private let rows = [
    row("first-a", .first, "page"),
    row("back-overflow", .back, "overflow"),
    row("back-disclosure", .back, "disclosure"),
    row("settings-elsewhere", .settings, otherSubPage),
    row("settings-own", .settings, page),
]

private func declared(_ ids: [String]) -> [FaunaDeclaredElement<String>] {
    ids.map { FaunaDeclaredElement(id: $0, payload: $0) }
}

@Test func eachElementGoesToTheContainerTheRulingNames() {
    let presented = FaunaPresentation.sort(
        declared(["first-a", "back-overflow", "back-disclosure", "settings-elsewhere", "settings-own", "no-row"]),
        on: page, source: fixture(rows))
    #expect(presented.primary.map(\.id) == ["first-a", "back-disclosure", "settings-own", "no-row"],
            "first, a disclosure the page opens, its own Settings row and a row-less element stay in the body, in order")
    #expect(presented.overflow.map(\.id) == ["back-overflow"], "a back-tier element on `overflow` goes to the overflow")
    #expect(presented.settingsEntry.map(\.id) == ["settings-elsewhere"],
            "a settings-tier element aimed at another sub-page is not painted on its page")
}

@Test func aPageOfFirstTierRowsRendersAsDeclared() {
    let ids = ["first-a", "no-row", "also-no-row"]
    let presented = FaunaPresentation.sort(declared(ids), on: page, source: fixture(rows))
    #expect(presented.primary.map(\.id) == ids)
    #expect(presented.overflow.isEmpty && presented.settingsEntry.isEmpty)
    #expect(!FaunaOverflowState.paintsToggle(itemCount: presented.overflow.count),
            "an empty overflow paints no toggle")
}

@Test func anElementNotPlacedIsInNoContainer() {
    let elements = [
        FaunaDeclaredElement(id: "back-overflow", possibility: .absent, payload: "x"),
        FaunaDeclaredElement(id: "first-a", possibility: .blocked(reason: LocalizedText(key: "common.still_loading", args: [:])), payload: "y"),
    ]
    let presented = FaunaPresentation.sort(elements, on: page, source: fixture(rows))
    #expect(presented.overflow.isEmpty, "absent is painted nowhere")
    #expect(presented.primary.map(\.id) == ["first-a"], "blocked is placed like possible, painted disabled")
}

@Test func aSwitchOffHidesTheElementItGoverns() {
    let governed = FfiPlacement(
        page: page, id: "governed",
        tier: TierByClass(compact: .first, medium: .first, expanded: .first, large: .first),
        surface: "page", shownWhen: "the-switch", possibility: nil)
    let source = fixture([governed])
    #expect(FaunaPresentation.sort(declared(["governed"]), on: page, switches: ["the-switch": false],
                                   source: source).primary.isEmpty)
    #expect(FaunaPresentation.sort(declared(["governed"]), on: page, switches: ["the-switch": true],
                                   source: source).primary.map(\.id) == ["governed"])
    #expect(FaunaPresentation.sort(declared(["governed"]), on: page, source: source).primary.map(\.id) == ["governed"],
            "a switch the page does not report answers shown")
}

@Test func theSettingsEntryTakesOnlyRowsAimedAtItsSubPage() {
    let source = fixture(rows)
    let entries = FaunaPresentation.settingsEntries(on: otherSubPage, source: source) { row in
        FaunaDeclaredElement(id: row.id, payload: row.id)
    }
    #expect(entries.map(\.id) == ["settings-elsewhere"], "the row keeps its own id")
    let own = FaunaPresentation.settingsEntries(on: page, source: source) { row in
        FaunaDeclaredElement(id: row.id, payload: row.id)
    }
    #expect(own.isEmpty, "a sub-page's own settings row is its body's, never taken again")
    let unregistered = FaunaPresentation.settingsEntries(on: otherSubPage, source: source) { (_: FfiPlacement) -> FaunaDeclaredElement<String>? in nil }
    #expect(unregistered.isEmpty, "a row whose home page registers no element paints nothing")
}

@Test func theOverflowIsClosedOnEveryArrival() {
    var state = FaunaOverflowState()
    #expect(!state.isOpen)
    state.toggle()
    #expect(state.isOpen)
    state.arrive()
    #expect(!state.isOpen, "arriving at the page closes it")
    #expect(FaunaOverflowState.paintsToggle(itemCount: 1))
}

@Test func theGeneratedTableAimsNoEntryAtAnySubPageToday() {
    // README.md § Implementation status today: ui.yaml's settings-tier rows
    // all name their own page, so every Settings-entry container is empty.
    for page in SettingsPage.allCases {
        guard let surface = page.placementPageKey else { continue }
        let entries = FaunaPresentation.settingsEntries(on: surface) { row in
            FaunaDeclaredElement(id: row.id, payload: row.id)
        }
        #expect(entries.isEmpty, "\(surface) takes no entry yet")
    }
}
