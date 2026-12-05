import SwiftUI

/// The apple apps' presentation seam (`docs/goal/ui/README.md` § Offer only
/// what is possible → *The presentation answer: its type, its seam and the
/// containers*).
///
/// Every element's answer is the shared `Presentation` (`fauna_core::
/// presentation`, carried over UniFFI whole): its possibility, its relevance,
/// its tier and its surface, assembled by `presentationOf` over the element's
/// row in the placement table generated from ui.yaml. Which of the page's
/// three containers paints it is the shared reading rule
/// `presentationContainerOn` — the primary area, the page's overflow, or the
/// Settings entry of another sub-page. Swift writes no tier, no surface and
/// no relevance rule of its own: it asks, and the containers below paint what
/// the answer says.
///
/// tui assembles a page's elements in one list (`App::page_elements`);
/// SwiftUI has no such list, so the apple seam is one modifier at each
/// element's declaration, ``SwiftUI/View/faunaPresented(_:on:_:switches:)``,
/// which folds in ``SwiftUI/View/faunaPossible(_:)`` — the same shape the
/// possibility seam already has. The sorting and the Settings entry's rows are
/// pure functions over a ``FaunaPlacementSource`` so a unit test can run them
/// over a fixture table (apple has no in-process walk; the test stands in for
/// the walks doc's `shown-as-answered` invariant).
public struct FaunaPlacementSource {
    /// The placement row for (page, id), or `nil` when the element has none.
    public var row: (_ page: String, _ id: String) -> FfiPlacement?
    /// The rows a Settings sub-page's Settings-entry container is aimed at.
    public var settingsRows: (_ surface: String, _ layoutClass: LayoutClass) -> [FfiPlacement]
    /// The whole answer for (page, id) given its possibility and relevance.
    public var answer: (
        _ page: String, _ id: String, _ layoutClass: LayoutClass,
        _ possibility: Possibility, _ governed: Relevance
    ) -> Presentation

    public init(
        row: @escaping (_ page: String, _ id: String) -> FfiPlacement?,
        settingsRows: @escaping (_ surface: String, _ layoutClass: LayoutClass) -> [FfiPlacement],
        answer: @escaping (
            _ page: String, _ id: String, _ layoutClass: LayoutClass,
            _ possibility: Possibility, _ governed: Relevance
        ) -> Presentation
    ) {
        self.row = row
        self.settingsRows = settingsRows
        self.answer = answer
    }

    /// The generated table, read through the UniFFI faces.
    public static let table = FaunaPlacementSource(
        row: { page, id in placement(page: page, id: id) },
        settingsRows: { surface, layoutClass in
            settingsRowsOn(surface: surface, class: layoutClass)
        },
        answer: { page, id, layoutClass, possibility, governed in
            presentationOf(page: page, id: id, class: layoutClass,
                           possibility: possibility, governed: governed)
        }
    )
}

/// One element a page declares, as the seam sorts it: its ui.yaml id, its
/// possibility (the page's predicate already folded with the offline gate)
/// and whatever the container paints for it.
public struct FaunaDeclaredElement<Payload> {
    public let id: String
    public let possibility: Possibility
    public let payload: Payload

    public init(id: String, possibility: Possibility = .possible, payload: Payload) {
        self.id = id
        self.possibility = possibility
        self.payload = payload
    }
}

/// A page's elements in the three containers, each in declared order.
public struct FaunaPresentedElements<Payload> {
    public var primary: [FaunaDeclaredElement<Payload>] = []
    public var overflow: [FaunaDeclaredElement<Payload>] = []
    /// Settings-tier elements another Settings sub-page paints; their own
    /// page paints them not at all.
    public var settingsEntry: [FaunaDeclaredElement<Payload>] = []
}

public enum FaunaPresentation {
    /// The apple apps' layout class — the main window's, decided by the one
    /// observer (``FaunaLayout``) from the shared thresholds
    /// (`ui/README.md` § Navigation model).
    public static var layoutClass: LayoutClass { FaunaLayout.current }

    /// An element's relevance from its row's `shown_when`: nothing governs it
    /// → shown; it names a switch of the same page that the page reports in
    /// `switches` → that switch's state (off → hidden). A condition id (no
    /// shared `condition_holds` exists yet) or a switch the page does not
    /// report answers shown — tui's `relevance_of`, the same reading.
    public static func relevance(row: FfiPlacement?, switches: [String: Bool]) -> Relevance {
        guard let governor = row?.shownWhen, let on = switches[governor] else { return .shown }
        return on ? .shown : .hidden
    }

    /// The whole answer for `id` on the ui.yaml page `page`.
    public static func answer(
        _ id: String, on page: String, _ possibility: Possibility = .possible,
        switches: [String: Bool] = [:], source: FaunaPlacementSource = .table
    ) -> Presentation {
        let governed = relevance(row: source.row(page, id), switches: switches)
        return source.answer(page, id, layoutClass, possibility, governed)
    }

    /// Which container paints `id` on its own page `page`, or `nil` when it
    /// is not placed (absent or hidden) — the shared `container_on` ruling.
    public static func container(
        _ id: String, on page: String, _ possibility: Possibility = .possible,
        switches: [String: Bool] = [:], source: FaunaPlacementSource = .table
    ) -> Container? {
        presentationContainerOn(
            presentation: answer(id, on: page, possibility, switches: switches, source: source),
            page: page)
    }

    /// Sort a page's declared elements into the three containers. An element
    /// not placed is in no list. A page whose elements are all first-tier
    /// comes back as its declared list in `primary`, the others empty.
    public static func sort<Payload>(
        _ declared: [FaunaDeclaredElement<Payload>], on page: String,
        switches: [String: Bool] = [:], source: FaunaPlacementSource = .table
    ) -> FaunaPresentedElements<Payload> {
        var presented = FaunaPresentedElements<Payload>()
        for element in declared {
            switch container(element.id, on: page, element.possibility,
                             switches: switches, source: source) {
            case .primary: presented.primary.append(element)
            case .overflow: presented.overflow.append(element)
            case .settingsEntry: presented.settingsEntry.append(element)
            case nil: break
            }
        }
        return presented
    }

    /// The Settings-entry container's content for the Settings sub-page
    /// `surface` (its ui.yaml key): for every row the table aims at it, the
    /// element its home page declares (`element`, `nil` when that page
    /// registers none — the row is then skipped), kept only while its own
    /// answer on its home page still says `SettingsEntry`. Empty while no row
    /// names the sub-page, so it paints nothing today.
    public static func settingsEntries<Payload>(
        on surface: String, source: FaunaPlacementSource = .table,
        element: (FfiPlacement) -> FaunaDeclaredElement<Payload>?
    ) -> [FaunaDeclaredElement<Payload>] {
        source.settingsRows(surface, layoutClass).compactMap { row in
            guard let declared = element(row) else { return nil }
            let answer = container(declared.id, on: row.page, declared.possibility, source: source)
            return answer == .settingsEntry ? declared : nil
        }
    }
}

// MARK: - The three containers

/// The overflow's open state: closed on every arrival at the page.
public struct FaunaOverflowState: Equatable {
    public private(set) var isOpen = false

    public init() {}

    /// Arriving at the page closes it, whatever it was.
    public mutating func arrive() { isOpen = false }

    public mutating func toggle() { isOpen.toggle() }

    /// The toggle is painted only while the page has a back-tier element.
    public static func paintsToggle(itemCount: Int) -> Bool { itemCount > 0 }
}

/// One element the seam moved into the page's overflow.
struct FaunaOverflowItem: Equatable {
    let id: String
    let view: AnyView

    static func == (lhs: Self, rhs: Self) -> Bool { lhs.id == rhs.id }
}

struct FaunaOverflowItemsKey: PreferenceKey {
    static let defaultValue: [FaunaOverflowItem] = []
    static func reduce(value: inout [FaunaOverflowItem], nextValue: () -> [FaunaOverflowItem]) {
        value.append(contentsOf: nextValue())
    }
}

/// The primary area's half of the seam, at one element's declaration.
struct FaunaPresentedModifier: ViewModifier {
    let id: String
    let page: String
    let possibility: Possibility
    let switches: [String: Bool]

    @ViewBuilder
    func body(content: Content) -> some View {
        switch FaunaPresentation.container(id, on: page, possibility, switches: switches) {
        case .primary:
            content.faunaPossible(possibility)
        case .overflow:
            // Painted by the page's overflow, not here: handed up, in
            // declared order, to the container `faunaPageOverflow` mounts.
            Color.clear.frame(width: 0, height: 0)
                .preference(key: FaunaOverflowItemsKey.self, value: [
                    FaunaOverflowItem(id: id, view: AnyView(content.faunaPossible(possibility))),
                ])
        case .settingsEntry, nil:
            // A settings-tier element is a row of another Settings sub-page
            // (its Settings-entry container paints it); an element not placed
            // is painted nowhere.
            EmptyView()
        }
    }
}

/// The page's overflow: one disclosure at the end of the page body — the
/// `page-overflow-toggle` and, while open, the back-tier elements below it in
/// declared order. Paints nothing while the page has no back-tier element;
/// closed on every arrival.
struct FaunaPageOverflowModifier: ViewModifier {
    @State private var items: [FaunaOverflowItem] = []
    @State private var state = FaunaOverflowState()

    func body(content: Content) -> some View {
        // A bottom inset, not a wrapping stack: the page body above keeps its
        // own structure and layout, and opening the overflow moves nothing
        // above it (rule 2's "hiding leaves no hole").
        content.safeAreaInset(edge: .bottom, spacing: 0) {
            if FaunaOverflowState.paintsToggle(itemCount: items.count) {
                VStack(alignment: .leading, spacing: 0) {
                    Button {
                        state.toggle()
                    } label: {
                        Label(L.common.more, systemImage: state.isOpen ? "chevron.up" : "chevron.down")
                    }
                    .buttonStyle(.borderless)
                    .automationActivate(
                        Ids.pageOverflowToggle,
                        attributes: { ["state": state.isOpen ? "open" : "closed"] }
                    ) { state.toggle() }
                    .padding(.horizontal)
                    if state.isOpen {
                        ForEach(items, id: \.id) { item in item.view }
                    }
                }
            }
        }
        .onPreferenceChange(FaunaOverflowItemsKey.self) { items = $0 }
        .onAppear { state.arrive() }
    }
}

/// Builds the element a Settings-tier row's home page declares, for the
/// Settings sub-page that paints it. Supplied by the app; none is registered
/// while no row is placed in Settings away from its own page.
public typealias FaunaSettingsEntryElement = (FfiPlacement) -> FaunaDeclaredElement<AnyView>?

private struct FaunaSettingsEntryElementKey: EnvironmentKey {
    static let defaultValue: FaunaSettingsEntryElement = { _ in nil }
}

public extension EnvironmentValues {
    var faunaSettingsEntryElement: FaunaSettingsEntryElement {
        get { self[FaunaSettingsEntryElementKey.self] }
        set { self[FaunaSettingsEntryElementKey.self] = newValue }
    }
}

/// The Settings-entry container of one Settings sub-page: every settings-tier
/// row the table aims at `surface`, each the element itself with its own id
/// and gesture. Paints nothing while no row names the sub-page — every
/// sub-page today.
public struct FaunaSettingsEntry: View {
    private let surface: String?
    @Environment(\.faunaSettingsEntryElement) private var element

    /// `surface` is the sub-page's ui.yaml key (`SettingsPage.placementPageKey`);
    /// `nil` for a sub-page with no key of its own, which takes no entries.
    public init(surface: String?) {
        self.surface = surface
    }

    public var body: some View {
        if let surface {
            let entries = FaunaPresentation.settingsEntries(on: surface, element: element)
            if !entries.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(entries, id: \.id) { entry in
                        entry.payload.faunaPossible(entry.possibility)
                    }
                }
            }
        }
    }
}

public extension View {
    /// Place this element by the shared answer: painted here (with
    /// ``faunaPossible(_:)``) when its container is the primary area, handed
    /// to the page's overflow when it is one step back, and not painted on
    /// this page at all when it is a Settings entry or not placed. `page` is
    /// the ui.yaml page key the table is read under; `switches` reports the
    /// page's own switch states, read when a row's `shown_when` names one.
    /// A page with no placement rows paints exactly as before.
    func faunaPresented(
        _ id: String, on page: String, _ possibility: Possibility = .possible,
        switches: [String: Bool] = [:]
    ) -> some View {
        modifier(FaunaPresentedModifier(id: id, page: page, possibility: possibility, switches: switches))
    }

    /// Mount the page's overflow at the end of this page body (once per page,
    /// at the app's page host). Paints nothing while no element below it is
    /// placed one step back.
    func faunaPageOverflow() -> some View {
        modifier(FaunaPageOverflowModifier())
    }
}
