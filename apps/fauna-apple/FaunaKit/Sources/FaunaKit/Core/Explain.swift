import SwiftUI

// The explain component (`docs/goal/ui/README.md` § Placement, cost and
// explanation, rule 8; ui.yaml `components.explain`): rung 4 of the explanation
// ladder, one shared component on all 7 apps. Written once here for both Apple
// apps; tui's lead is `App::open_explain` / `App::close_explain`
// (`apps/fauna-tui/src/app.rs`).
//
// What it is on Apple:
// - the explained element carries the explanation as its accessible
//   description (`.accessibilityHint`, read by VoiceOver with no extra
//   gesture) and as the automation registry's `description` attribute, the
//   same read tui answers (`Element::explained`);
// - beside it, an (i) control with id `<element-id>-explain`
//   (`id_generation_patterns.explain_controls`), opened by a press and, being
//   an ordinary button, by keyboard focus + Space or Return — never by hover;
// - while open, a popover holding `explain-text` and `explain-close` — on
//   iOS at compact width a sheet at the medium detent; Esc (a hardware
//   keyboard's, on iOS), a swipe or click outside, or `explain-close` closes
//   it and the focus is handed back to the explained element when it takes
//   focus;
// - its open state is the view's own `@State`, so a page left and arrived at
//   again starts with it closed.
//
// The per-view cap of 3 is the ui.yaml lint's (`just ui-presentation-lint
// --report explain`), over each node's `explain:` list; this modifier is the
// one way an Apple view puts an element behind the component.

public extension Ids {
    /// The explain control's id for one explained element:
    /// `<element-id>-explain` (ui.yaml `id_generation_patterns.explain_controls`).
    static func explainControl(_ elementId: String) -> String {
        "\(elementId)-explain"
    }
}

public extension View {
    /// Put this element's explanation behind the explain component: an (i)
    /// control `<elementId>-explain` beside it opens a popover holding the
    /// text, and the text is the element's accessible description.
    ///
    /// Apply it OUTSIDE the element's own `.accessibilityIdentifier` /
    /// `automation*` registration, so the registration reads the explanation:
    /// ```swift
    /// Button(L.feed.compose) { compose() }
    ///     .automationActivate(Ids.feedComposeButton) { compose() }
    ///     .faunaExplained(Ids.feedComposeButton, L.feed.composeExplanation)
    /// ```
    /// Only an element the node's ui.yaml `explain:` list names takes one.
    func faunaExplained(_ elementId: String, _ explanation: String) -> some View {
        modifier(FaunaExplainedModifier(elementId: elementId, explanation: explanation))
    }
}

/// Where the keyboard focus sits within one explained element's component.
enum FaunaExplainFocus: Hashable {
    case element
    case control
}

/// The explain component's own state for one explained element: whether its
/// explanation is open, and where the keyboard focus is owed after a close.
/// The modifier drives it from every gesture; it is pure so the open and close
/// transitions are pinned without a window (`ExplainComponentTests`).
struct FaunaExplainState: Equatable {
    private(set) var isOpen = false
    /// Where the focus goes after the latest transition; `nil` leaves it where
    /// the platform puts it (on open, the popover takes it).
    private(set) var owedFocus: FaunaExplainFocus?

    /// A press on the control, or its keyboard activation.
    mutating func open() {
        isOpen = true
        owedFocus = nil
    }

    /// `explain-close`, Esc, or a click outside the popover: closed, and the
    /// focus handed back to the explained element. Closing a closed one is a
    /// no-op, so a dismissal reported twice owes nothing new.
    mutating func close() {
        guard isOpen else { return }
        isOpen = false
        owedFocus = .element
    }

    /// The popover's own presentation binding written by the platform.
    mutating func presentation(_ shown: Bool) {
        if shown { open() } else { close() }
    }
}

struct FaunaExplainedModifier: ViewModifier {
    let elementId: String
    let explanation: String

    @State private var state = FaunaExplainState()
    @FocusState private var focus: FaunaExplainFocus?

    private var controlId: String { Ids.explainControl(elementId) }

    /// Open the explanation: the action of a press on the control and of
    /// keyboard activation of it, and what the registry's click fires.
    private func open() {
        state.open()
    }

    /// Close the explanation and hand the focus back to the explained element.
    private func close() {
        state.close()
        settleFocus()
    }

    private func settleFocus() {
        if let owed = state.owedFocus { focus = owed }
    }

    /// The popover's binding: the platform's own dismissals (Esc, a click
    /// outside) go through the same close as `explain-close`.
    private var presented: Binding<Bool> {
        Binding(
            get: { state.isOpen },
            set: { shown in
                state.presentation(shown)
                settleFocus()
            })
    }

    func body(content: Content) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
            content
                .accessibilityHint(explanation)
                .environment(\.faunaExplanation, explanation)
                .focused($focus, equals: .element)
            control
        }
    }

    @ViewBuilder
    private var control: some View {
        #if os(iOS) || os(macOS)
        Button(action: open) {
            Image(systemName: "info.circle")
                .foregroundStyle(.secondary)
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(L.common.explain)
        .accessibilityIdentifier(controlId)
        .automationActivate(controlId, perform: open)
        .environment(\.faunaExplanation, nil)
        .focused($focus, equals: .control)
        .popover(isPresented: presented, arrowEdge: .bottom) {
            FaunaExplainPanel(explanation: explanation, close: close)
        }
        #else
        // watchOS has no popover and no explain control to press: the
        // explanation is the element's accessible description alone.
        EmptyView()
        #endif
    }
}

#if os(iOS) || os(macOS)
/// The open explanation: `explain-text` and `explain-close`.
struct FaunaExplainPanel: View {
    let explanation: String
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(explanation)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier(Ids.explainText)
                .automationValue(Ids.explainText, text: { explanation })
            Button(L.common.close, action: close)
                .keyboardShortcut(.cancelAction)
                .accessibilityIdentifier(Ids.explainClose)
                .automationActivate(Ids.explainClose, perform: close)
        }
        .padding(12)
        .frame(maxWidth: 320, alignment: .leading)
        .environment(\.faunaExplanation, nil)
        #if os(iOS)
        // iOS: a popover at regular width; at compact width (every iPhone,
        // an iPad split narrow) a sheet at the medium detent, so a short
        // explanation never takes the whole screen. Its swipe-down dismissal
        // writes the same presentation binding as Esc and `explain-close`.
        .presentationCompactAdaptation(.sheet)
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        #endif
    }
}
#endif
