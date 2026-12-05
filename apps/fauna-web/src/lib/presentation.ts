/**
 * The presentation answer on web (`docs/goal/ui/README.md` § Offer only what
 * is possible → *The presentation answer: its type, its seam and the
 * containers*): for each element of a page, shared Rust
 * (`fauna_core::presentation::Presentation`) answers its possibility, its
 * relevance and its tier, and this module sorts a page's elements into the
 * three containers from that answer. The SPA writes no tier, surface or
 * relevance of its own: the answer comes from the wasm faces in `#lib/wasm`
 * (`presentationOf`, `settingsRowsOn`), and everything here only reads it.
 *
 * Pure — no wasm import — so the seam and the containers' rules are unit
 * tested on ready-made answers (`presentation.test.ts`, web's
 * `shown-as-answered` check: web has no in-process walk).
 */
import type { Possibility } from './possibility.ts';

/** `fauna_core::presentation::Tier` (ui.yaml's `first`, `back`, `settings`). */
export type Tier = 'first' | 'back' | 'settings';
/** `fauna_core::presentation::Relevance`. */
export type Relevance = 'shown' | 'hidden';
/** `fauna_core::presentation::LayoutClass`. */
export type LayoutClass = 'compact' | 'medium' | 'expanded' | 'large';

/** `fauna_core::presentation::Container`: which of a page's three containers
 *  paints an element. */
export type Container = 'primary' | 'overflow' | 'settings_entry';

/** `Presentation`'s serde form, plus the two reading rules' answers the wasm
 *  face carries so the SPA never spells either: `placed`
 *  (`Presentation::placed`, `null` when absent or hidden) and `container`
 *  (`Presentation::container_on` for the element's own page, `null` when not
 *  placed — a back-tier element on the `disclosure` surface and a
 *  settings-tier one whose surface is its own page stay `primary`). */
export type Presentation = {
  possibility: Possibility;
  relevance: Relevance;
  tier: Tier;
  surface: string;
  placed: Tier | null;
  container: Container | null;
};

/** One placement row (`fauna_core::presentation::Placement`'s serde form). */
export type Placement = {
  page: string;
  id: string;
  tier: Record<LayoutClass, Tier>;
  surface: string;
  shown_when: string | null;
  possibility: string | null;
};

/** Where the current class is read from: the SPA's one width observer
 *  (`#lib/layout`) installs its reactive reader at boot; until it has measured
 *  (and in a unit test) the answer is `medium`, the class the SPA's layout had
 *  before the widths were ruled. */
let readLayoutClass: () => LayoutClass = () => 'medium';

/** Installed once by the width observer (`#lib/layout`); nothing else sets it. */
export function setLayoutClassReader(reader: () => LayoutClass): void {
  readLayoutClass = reader;
}

/** The layout class the SPA answers with (§ Navigation model): the one the
 *  width observer decided from the window through the shared core
 *  (`fauna_core::presentation::LayoutClass::from_scaled_width`). Read inside a
 *  derivation, it re-runs that derivation when the class changes. */
export function layoutClass(): LayoutClass {
  return readLayoutClass();
}

/** A page's elements sorted into the three containers, each in declared order. */
export type Presented<E> = Record<Container, E[]>;

/** The seam: each element sorted by its own answer's `container`; an element
 *  not placed (absent, or hidden) is in no list. A page declares its elements
 *  in one list and names no tier or container — both are the answer's. */
export function presentPage<E>(
  elements: readonly E[],
  answerOf: (element: E) => Presentation,
): Presented<E> {
  const out: Presented<E> = { primary: [], overflow: [], settings_entry: [] };
  for (const element of elements) {
    const container = answerOf(element).container;
    if (container !== null) out[container].push(element);
  }
  return out;
}

/** The overflow's paint: nothing while the page has no overflow element; else
 *  the one toggle at the end of the page body, and below it, only while open,
 *  the overflow's elements in declared order. */
export function overflowPaint<E>(
  overflow: readonly E[],
  open: boolean,
): { toggle: boolean; shown: readonly E[] } {
  if (overflow.length === 0) return { toggle: false, shown: [] };
  return { toggle: true, shown: open ? overflow : [] };
}

/** A Settings-entry row kept: a row the table places on this sub-page is
 *  painted only while its element's own answer still puts it in the
 *  Settings-entry container (absent or hidden → not painted anywhere). */
export function settingsEntries<R>(
  rows: readonly R[],
  answerOf: (row: R) => Presentation,
): R[] {
  return rows.filter((row) => answerOf(row).container === 'settings_entry');
}

/** The ui.yaml page key of a web Settings sub-page route slug — the surface
 *  its Settings-entry container asks the table for (tui's
 *  `SubPage::ui_page_key`). `null` for a sub-page with no ui.yaml page of its
 *  own (it sits inside `pages.settings`), whose container then paints nothing.
 *  Routing glue only: the slug is web's URL, the key is ui.yaml's. */
export function settingsSurfaceOf(slug: string): string | null {
  switch (slug) {
    case '':
    case 'status':
      return 'settings';
    case 'account':
    case 'privacy':
    case 'general':
    case 'encryption':
      return null;
    case 'logs':
      return 'settings-logs';
    case 'web':
      return 'web-settings';
    case 'member-review':
      return 'member_review';
    default:
      return slug;
  }
}
