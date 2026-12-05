/**
 * The web SPA's ONE observer of its window's width (`docs/goal/ui/README.md`
 * § Navigation model → *Where the class is decided: once, in shared Rust*).
 *
 * It measures the window in scaled units — CSS px divided by the person's text
 * scale, the root font size over the browser default of 16 px — and asks the
 * shared core for the class (`layoutClassFromScaledWidth`) and the short line
 * (`layoutIsShort`); no threshold is spelled here. It then writes the answer on
 * the root element, so page CSS keys on the class and never on a width:
 *
 * - `data-layout-class` — `compact` | `medium` | `expanded` | `large`;
 * - `data-layout-short` — present while the window is short;
 * - `data-input-focus` — present while a text input holds the focus (a short
 *   compact window hides its bottom bar then).
 *
 * The class is also the presentation answer's (`#lib/presentation`'s
 * `layoutClass()`, through the reader installed here) and the state protocol's
 * `layout_class` (the test agent reads the root element's attribute).
 */
import { setLayoutClassReader, type LayoutClass } from '#lib/presentation';
import { ensureWasm, layoutClassFromScaledWidth, layoutIsShort } from '#lib/wasm';

const BROWSER_DEFAULT_FONT_PX = 16;

const state = $state<{ cls: LayoutClass; short: boolean; measured: boolean }>({
  cls: 'medium',
  short: false,
  measured: false,
});

/** The current layout, reactive: read inside a template or a derivation. */
export const layout = {
  get cls(): LayoutClass {
    return state.cls;
  },
  get short(): boolean {
    return state.short;
  },
  /** False until the first measurement (the wasm core not loaded yet). */
  get measured(): boolean {
    return state.measured;
  },
};

function textScale(): number {
  const px = parseFloat(getComputedStyle(document.documentElement).fontSize);
  return px > 0 ? px / BROWSER_DEFAULT_FONT_PX : 1;
}

function measure(): void {
  const scale = textScale();
  const cls = layoutClassFromScaledWidth(window.innerWidth, scale);
  const short = layoutIsShort(window.innerHeight, scale);
  const root = document.documentElement;
  if (root.dataset.layoutClass !== cls) root.dataset.layoutClass = cls;
  if (short) root.dataset.layoutShort = '';
  else delete root.dataset.layoutShort;
  if (state.cls !== cls) state.cls = cls;
  if (state.short !== short) state.short = short;
  state.measured = true;
}

/** Whether `el` takes typed text (the focus that hides a short compact bar). */
function isTextInput(el: Element | null): boolean {
  if (!el) return false;
  if (el instanceof HTMLTextAreaElement) return true;
  if (el instanceof HTMLInputElement) {
    return !['button', 'checkbox', 'radio', 'range', 'submit', 'reset', 'file', 'color', 'image'].includes(el.type);
  }
  return el instanceof HTMLElement && el.isContentEditable;
}

function trackFocus(): void {
  const root = document.documentElement;
  if (isTextInput(document.activeElement)) root.dataset.inputFocus = '';
  else delete root.dataset.inputFocus;
}

let started = false;

/** Start the observer once per page load (the app shell calls it at boot). */
export function startLayoutObserver(): void {
  if (started || typeof window === 'undefined') return;
  started = true;
  setLayoutClassReader(() => state.cls);
  void ensureWasm().then(() => {
    measure();
    window.addEventListener('resize', measure);
    // A text-size change (browser setting, user stylesheet) moves the root
    // font size without a resize; re-measure whenever the root's box changes.
    new ResizeObserver(measure).observe(document.documentElement);
  });
  document.addEventListener('focusin', trackFocus);
  document.addEventListener('focusout', () => queueMicrotask(trackFocus));
}
