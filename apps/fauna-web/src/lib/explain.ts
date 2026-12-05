// The explain component's rules on web (`docs/goal/ui/README.md` § Placement,
// cost and explanation, rule 8; ui.yaml `components.explain`): rung 4 of the
// explanation ladder, one shared component on all 7 apps. tui leads
// (`App::open_explain` / `App::close_explain`, `apps/fauna-tui/src/app.rs`);
// macos and ios share FaunaKit's `.faunaExplained` (`Core/Explain.swift`).
//
// The component itself is `#lib/components/Explained.svelte`, the one way a web
// page puts an element behind it; this module holds its ids and its open/close
// transitions, pure so `explain.test.ts` pins them without a DOM.

/** The explain control's id for one explained element: `<element-id>-explain`
 *  (ui.yaml `id_generation_patterns.explain_controls`). */
export function explainControlId(elementId: string): string {
  return `${elementId}-explain`;
}

/** The DOM id of the always-present (hidden) node holding the explanation —
 *  the explained element's `aria-describedby` target, so a screen reader reads
 *  the text as the element's description with no extra gesture. A DOM id, not
 *  a ui.yaml id: the automation id of the open text is `explain-text`. */
export function explanationDomId(elementId: string): string {
  return `${elementId}-explanation`;
}

/** Where the keyboard focus is owed after the latest transition; `null`
 *  leaves it where the gesture put it. */
export type ExplainFocus = 'control' | 'panel' | null;

export interface ExplainState {
  readonly open: boolean;
  readonly owedFocus: ExplainFocus;
}

/** Every component mounts closed, so a page left and arrived at again starts
 *  with its explanations closed. */
export const CLOSED_EXPLAIN: ExplainState = { open: false, owedFocus: null };

/** A press on the control, or its keyboard activation (Enter / Space on a
 *  focused button): open, the focus owed to the panel (its `explain-close`),
 *  so Esc and Tab act inside it at once. Never hover alone. */
export function openExplain(_s: ExplainState): ExplainState {
  return { open: true, owedFocus: 'panel' };
}

/** `explain-close`, Esc, or a second press on the control: closed, the focus
 *  handed back to the control. Closing a closed one owes nothing new. */
export function closeExplain(s: ExplainState): ExplainState {
  return s.open ? { open: false, owedFocus: 'control' } : s;
}

/** A press outside the component while it is open: closed, the focus left on
 *  whatever the press landed on (pulling it back would steal it). */
export function dismissExplain(s: ExplainState): ExplainState {
  return s.open ? { open: false, owedFocus: null } : s;
}

/** The control's press: open when closed, close when open. */
export function toggleExplain(s: ExplainState): ExplainState {
  return s.open ? closeExplain(s) : openExplain(s);
}

/** A key pressed while the component is mounted: the next state, or `null`
 *  when the key is not the component's (leave it to the page). Only Esc, and
 *  only while open — opening by keyboard is the control's own button
 *  activation, so no key here opens it. */
export function explainKey(s: ExplainState, key: string): ExplainState | null {
  if (s.open && key === 'Escape') return closeExplain(s);
  return null;
}
