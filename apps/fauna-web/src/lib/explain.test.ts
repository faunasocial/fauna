// Deno test for the explain component on web (`docs/goal/ui/README.md`
// § Placement, cost and explanation, rule 8; ui.yaml `components.explain`).
// Two halves, like web's other component witnesses:
//  1. the transitions `#lib/explain` owns — open by press or keyboard
//     activation, close by `explain-close` / Esc with the focus handed back to
//     the control, a press outside closing without stealing the focus;
//  2. a contract over `Explained.svelte`'s source (testing.md convention 17):
//     the approved ids, the control a real <button> (so Enter / Space open it),
//     no hover-only opening, the explanation the element's aria-describedby
//     target, and the control's screen-reader name the shared `common.explain`.
// The cross-app journey lands with the first page whose explanation moves.
// Run via:
//
//     deno test --allow-read apps/fauna-web/src/lib/explain.test.ts

import { assert, assertEquals } from "jsr:@std/assert";
import { stripComments } from "./source-contract.ts";
import {
  CLOSED_EXPLAIN,
  closeExplain,
  dismissExplain,
  explainControlId,
  explainKey,
  explanationDomId,
  openExplain,
  toggleExplain,
} from "./explain.ts";
import { IDS } from "./generated/uiIds.ts";
import { t } from "./i18n/strings.ts";

Deno.test("the control id follows ui.yaml's explain_controls pattern", () => {
  assertEquals(explainControlId("feed-compose-button"), "feed-compose-button-explain");
  assert(explanationDomId("feed-compose-button") !== explainControlId("feed-compose-button"));
});

Deno.test("the approved component ids are the generated ones", () => {
  assertEquals(IDS.EXPLAIN_TEXT, "explain-text");
  assertEquals(IDS.EXPLAIN_CLOSE, "explain-close");
});

Deno.test("mounts closed, owing no focus", () => {
  assertEquals(CLOSED_EXPLAIN, { open: false, owedFocus: null });
});

Deno.test("a press opens it and owes the focus to the panel", () => {
  const open = toggleExplain(CLOSED_EXPLAIN);
  assertEquals(open, { open: true, owedFocus: "panel" });
  assertEquals(openExplain(CLOSED_EXPLAIN), open);
});

Deno.test("explain-close and a second press close it, the focus back on the control", () => {
  const open = openExplain(CLOSED_EXPLAIN);
  assertEquals(closeExplain(open), { open: false, owedFocus: "control" });
  assertEquals(toggleExplain(open), { open: false, owedFocus: "control" });
});

Deno.test("Esc closes an open one, the focus back on the control; other keys are the page's", () => {
  const open = openExplain(CLOSED_EXPLAIN);
  assertEquals(explainKey(open, "Escape"), { open: false, owedFocus: "control" });
  assertEquals(explainKey(open, "Enter"), null);
  assertEquals(explainKey(open, "?"), null);
  // Esc on a closed one is not the component's: the page's own Esc still fires.
  assertEquals(explainKey(CLOSED_EXPLAIN, "Escape"), null);
});

Deno.test("closing a closed one owes nothing new", () => {
  assertEquals(closeExplain(CLOSED_EXPLAIN), CLOSED_EXPLAIN);
  assertEquals(dismissExplain(CLOSED_EXPLAIN), CLOSED_EXPLAIN);
});

Deno.test("a press outside closes it and leaves the focus where the press put it", () => {
  assertEquals(dismissExplain(openExplain(CLOSED_EXPLAIN)), { open: false, owedFocus: null });
});

Deno.test("the control's screen-reader name is the shared common.explain string", () => {
  assertEquals(t.common.explain, "More about this");
});

// --- the component's source contract ---

const source = await Deno.readTextFile(
  new URL("./components/Explained.svelte", import.meta.url),
).then(stripComments);

Deno.test("the component paints the approved ids", () => {
  assert(source.includes("data-testid={controlId}"), "control id");
  assert(source.includes("explainControlId(elementId)"), "control id from the pattern");
  assert(source.includes("data-testid={IDS.EXPLAIN_TEXT}"), "explain-text");
  assert(source.includes("data-testid={IDS.EXPLAIN_CLOSE}"), "explain-close");
});

Deno.test("the control is a real button opened by its click, never by hover alone", () => {
  const at = source.indexOf("data-testid={controlId}");
  const open = source.lastIndexOf("<", at);
  assert(source.slice(open, open + 7) === "<button", "the control must be a <button> so Enter / Space activate it");
  assert(source.includes("toggleExplain(explain)"), "the click toggles through #lib/explain");
  for (const hover of ["onmouseenter", "onmouseover", "onpointerenter", "onpointerover", "onfocus="]) {
    assert(!source.includes(hover), `${hover}: the component opens by press or keyboard activation only`);
  }
  assert(source.includes("aria-label={t.common.explain}"), "the control's name is common.explain");
});

Deno.test("the explanation is the explained element's accessible description", () => {
  assert(source.includes("{@render children({ describedBy })}"), "the element gets its aria-describedby target");
  assert(source.includes("id={describedBy}"), "the description node is always in the DOM");
  assert(source.includes("explanationDomId(elementId)"), "the description id from #lib/explain");
});

Deno.test("Esc goes through #lib/explain and the focus owed is paid", () => {
  assert(source.includes("explainKey(explain, e.key)"), "Esc via explainKey");
  assert(source.includes("control?.focus()"), "focus back to the control");
  assert(source.includes("closeButton?.focus()"), "focus into the panel on open");
  assert(source.includes("dismissExplain(explain)"), "a press outside closes");
});
