import SwiftUI

// Settings search on the Status landing — the home of the long tail
// (`docs/goal/ui/README.md` § Placement, cost and explanation, rule 9;
// `docs/goal/ui/settings.md` § Layout & flow item 0). The index and the match
// are shared Rust (`fauna_client_settings_search`, through the UniFFI
// `settingsSearch(query:offeredNavs:)`): this file only paints the field and
// its results, turns a result into a navigation, and lands the focus on the
// setting. ONE view for both Apple targets; each shell mounts it at the top of
// its Status landing and says how to open a sub-page. The tui lead is
// `apps/fauna-tui/src/settings/search.rs`, the web twin
// `apps/fauna-web/src/lib/components/SettingsSearch.svelte`.

/// The focus a Settings-search result owes its setting, and the setting that
/// holds it now.
///
/// A result opens its sub-page by navigation, and the sub-page may paint its
/// controls only once a hydrate answers — or paint the setting disabled until a
/// read resolves, and a disabled control takes no focus. So the focus is OWED,
/// not given: it lands the first time the target is on the page and enabled
/// (``View/settingsSearchTarget(_:)``), and the debt is dropped once it lands,
/// or once a newer one replaces it. The tui twin is `settle_focus`, web's
/// `oweSettingsFocus`.
///
/// The landing is not the keyboard focus alone (`settings.md` § Layout & flow
/// item 0): the setting is brought into view and marked with a brief highlight
/// at every landing, and takes the keyboard focus where the platform grants it
/// — macOS with *Keyboard navigation* off (its default) grants it only to a
/// text field, and a touch device with no keyboard to none. So the debt
/// settles when the setting LANDS (``land(_:)``), never waiting on a keyboard
/// focus that may never come.
///
/// `focused` is the element id the latest result landed on, or that holds the
/// keyboard focus now, among the settings that carry
/// ``View/settingsSearchTarget(_:)`` — published as the state snapshot's
/// `focused_element` (the e2e driver's `focused_element()` read).
@MainActor @Observable
public final class SettingsSearchFocus {
    public static let shared = SettingsSearchFocus()

    /// The element id a result opened, until it lands.
    public private(set) var owed: String?
    /// The element id landed on or holding the keyboard focus now, or `nil`.
    public private(set) var focused: String?
    /// Whether `focused` holds the keyboard focus, not only a landing — a
    /// landing the platform gave no keyboard focus is not lost by a focus
    /// change it never took part in.
    private var keyHeld = false

    public init() {}

    /// Owe the focus to `target`; a newer debt replaces an older one.
    public func owe(_ target: String?) {
        owed = target
    }

    /// Whether the setting `id`, painted with `enabled`, should land now — it
    /// is the one owed and can be acted on.
    public func shouldTake(_ id: String, enabled: Bool) -> Bool {
        enabled && owed == id
    }

    /// The owed setting `id` landed: it is in view and marked, whether or not
    /// the keyboard focus followed. Settles the debt.
    public func land(_ id: String) {
        if focused != id { keyHeld = false }
        focused = id
        if owed == id { owed = nil }
    }

    /// The setting `id` gained or lost the keyboard focus. Gaining it settles
    /// a debt owed to it; losing it clears it only when it held it.
    public func report(_ id: String, focused isFocused: Bool) {
        if isFocused {
            focused = id
            keyHeld = true
            if owed == id { owed = nil }
        } else if focused == id, keyHeld {
            focused = nil
            keyHeld = false
        }
    }

    /// The setting `id` left the screen: neither its landing nor its focus
    /// stands any more.
    public func leave(_ id: String) {
        if focused == id {
            focused = nil
            keyHeld = false
        }
    }
}

public extension SettingsPage {
    /// The answer a Settings rail row is painted from, the same on both Apple
    /// shells: the session's shared mail-usable answer for the six mail
    /// sub-pages (`MailUsableGate`; mail-settings.md § Errors & edge cases),
    /// possible for every other page.
    @MainActor
    static func railAnswer(_ page: SettingsPage, client: FaunaClient?) -> Possibility {
        #if FAUNA_KIDS
        .possible
        #else
        client?.mailUsable.answer(for: page)
            ?? (MailUsableGate.gatedPages.contains(page) ? mailUsableUnread() : .possible)
        #endif
    }

    /// The nav slugs a Settings search may open on this app: the sub-pages its
    /// rail shows, by the same answer the rail paints its rows from, so a
    /// result never opens a page this person cannot reach here (README § Offer
    /// only what is possible). Status, the landing, is always offered.
    static func offeredNavs(answer: (SettingsPage) -> Possibility) -> [String] {
        var navs = built.filter { answer($0).isShown }.map(\.navId)
        if !navs.contains(SettingsPage.status.navId) { navs.insert(SettingsPage.status.navId, at: 0) }
        return navs
    }
}

/// The search field and its results, first on the Status landing.
public struct SettingsSearchView: View {
    /// The nav slugs this app's Settings rail shows (``SettingsPage/offeredNavs(answer:)``).
    let offeredNavs: [String]
    /// Open the result's sub-page; the shell's own navigation.
    let open: (SettingsPage) -> Void

    @State private var query = ""

    public init(offeredNavs: [String], open: @escaping (SettingsPage) -> Void) {
        self.offeredNavs = offeredNavs
        self.open = open
    }

    private var blank: Bool { query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    private var hits: [SettingsSearchHit] {
        blank ? [] : settingsSearch(query: query, offeredNavs: offeredNavs)
    }

    /// A result carries its target (nav slug + element id), never a position,
    /// so a keystroke between paint and press cannot misdirect it.
    private func activate(_ hit: SettingsSearchHit) {
        guard let page = SettingsPage(navId: hit.nav) else { return }
        query = ""
        SettingsSearchFocus.shared.owe(hit.element)
        open(page)
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            TextField(L.settings.search.label, text: $query)
                .textFieldStyle(.roundedBorder)
                .accessibilityIdentifier(Ids.settingsSearchInput)
                .automationField(Ids.settingsSearchInput, text: $query)
            if !blank {
                let hits = hits
                if hits.isEmpty {
                    automationText(Ids.settingsSearchEmpty, L.settings.search.empty)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(hits, id: \.self) { hit in
                        Button {
                            activate(hit)
                        } label: {
                            HStack {
                                Text(hit.label)
                                Spacer()
                                if hit.element != nil {
                                    Text(hit.pageTitle).foregroundStyle(.secondary).font(.caption)
                                }
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .padding(.vertical, 4)
                        .accessibilityIdentifier(Ids.settingsSearchResult)
                        .automationActivate(
                            Ids.settingsSearchResult,
                            text: { hit.label },
                            attributes: {
                                var attrs = ["nav": hit.nav]
                                if let element = hit.element { attrs["target"] = element }
                                return attrs
                            }
                        ) { activate(hit) }
                    }
                }
            }
        }
    }
}

public extension View {
    /// Mark a settings control as a Settings-search target: once painted and
    /// enabled it lands the result that owes it — scrolled into view, marked
    /// with a brief highlight, and given the keyboard focus where the platform
    /// grants it — and reports its landing and focus to ``SettingsSearchFocus``. Applied beside the control's
    /// `.accessibilityIdentifier(id)`, with the same id, and inside any
    /// `.faunaPossible` / `.faunaGate` / `.disabled` that disables the control,
    /// so the target's enabled read sees it.
    ///
    /// `textField: true` on a `TextField` (applied to the field itself, not a
    /// container): a text field takes the focus by nature, so the target binds
    /// it directly and the owed focus puts the caret in the field; every other
    /// control is made focusable first. `scripts/lint-settings-search.py` holds
    /// every Apple-painted `setting` element of the index to carrying it.
    func settingsSearchTarget(_ id: String, textField: Bool = false) -> some View {
        modifier(_SettingsSearchTarget(id: id, textField: textField))
    }
}

struct _SettingsSearchTarget: ViewModifier {
    let id: String
    let textField: Bool
    @FocusState private var isFocused: Bool
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// The landing highlight is painted.
    @State private var highlighted = false
    /// Bumped at each landing; the anchor scrolls the setting into view on a change.
    @State private var landing = 0
    private var focus: SettingsSearchFocus { .shared }

    /// How long the landing highlight stays before it fades.
    private static let highlightSeconds: Double = 1.5

    private func settle() {
        guard focus.shouldTake(id, enabled: isEnabled) else { return }
        // Land at once — in view, marked, the debt settled — and ask for the
        // keyboard focus besides; where the platform refuses it, nothing is
        // forced (`settings.md` § Layout & flow item 0).
        focus.land(id)
        landing &+= 1
        highlighted = true
        isFocused = true
        let mark = landing
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.highlightSeconds) {
            guard mark == landing else { return }
            if reduceMotion {
                highlighted = false
            } else {
                withAnimation(.easeOut(duration: 0.4)) { highlighted = false }
            }
        }
    }

    @ViewBuilder private var highlight: some View {
        if highlighted {
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(Color.accentColor.opacity(0.18))
                .padding(-4)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }

    @ViewBuilder private func focusable(_ content: Content) -> some View {
        if textField {
            content.focused($isFocused)
        } else {
            content.focusable().focused($isFocused)
        }
    }

    func body(content: Content) -> some View {
        focusable(content)
            .background { highlight }
            .background { _ScrollIntoViewAnchor(trigger: landing).allowsHitTesting(false) }
            .onAppear(perform: settle)
            .onChange(of: focus.owed) { _, _ in settle() }
            .onChange(of: isEnabled) { _, _ in settle() }
            .onChange(of: isFocused, initial: false) { _, now in focus.report(id, focused: now) }
            .onDisappear { focus.leave(id) }
    }
}

/// A view-sized, non-interactive platform view behind a settings control that
/// scrolls the control into view in its enclosing scroll view whenever
/// `trigger` changes — one mechanism for every `Form` / `ScrollView` host,
/// none of which carries a `ScrollViewReader`. A host that does not scroll
/// makes it a no-op.
#if os(macOS)
private struct _ScrollIntoViewAnchor: NSViewRepresentable {
    let trigger: Int

    final class Coordinator { var seen = 0 }
    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSView { NSView(frame: .zero) }

    func updateNSView(_ view: NSView, context: Context) {
        guard trigger != context.coordinator.seen else { return }
        context.coordinator.seen = trigger
        // One runloop turn later, once the sub-page's layout has placed it.
        DispatchQueue.main.async { _ = view.scrollToVisible(view.bounds) }
    }
}
#elseif os(iOS)
private struct _ScrollIntoViewAnchor: UIViewRepresentable {
    let trigger: Int

    final class Coordinator { var seen = 0 }
    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> UIView {
        let view = UIView(frame: .zero)
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: UIView, context: Context) {
        guard trigger != context.coordinator.seen else { return }
        context.coordinator.seen = trigger
        DispatchQueue.main.async {
            var ancestor = view.superview
            while let candidate = ancestor, !(candidate is UIScrollView) { ancestor = candidate.superview }
            guard let scroll = ancestor as? UIScrollView else { return }
            scroll.scrollRectToVisible(view.convert(view.bounds, to: scroll), animated: true)
        }
    }
}
#else
private struct _ScrollIntoViewAnchor: View {
    let trigger: Int
    var body: some View { Color.clear }
}
#endif
