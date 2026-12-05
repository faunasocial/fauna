// Settings search's focus-on-open (settings.md § Layout & flow item 0:
// "activating a row opens its sub-page with the focus on the setting").
//
// A result opens its sub-page by navigation, and the sub-page may paint its
// controls only once a hydrate answers — or paint the setting disabled until a
// read resolves, and a disabled control takes no focus. So the focus is OWED,
// not given: it lands the first time the target is on the page and can hold
// it, watched by a MutationObserver (a render wait, never a timer). The debt is
// dropped once it lands, or once the person acts (a real keypress or pointer
// press: they have moved on), so a late paint never steals their focus.
// The tui twin: `apps/fauna-tui/src/settings/search.rs::settle_focus`.

let cancel: (() => void) | null = null;

function settle(target: string): boolean {
  const el = document.querySelector<HTMLElement>(`[data-testid="${CSS.escape(target)}"]`);
  if (!el || el.matches(':disabled')) return false;
  if (!el.matches('a[href], button, input, select, textarea, [tabindex]')) {
    // A setting painted as a plain container still takes the focus in place.
    el.setAttribute('tabindex', '-1');
  }
  el.focus();
  return document.activeElement === el;
}

/** Owe the focus to the element whose test id is `target`. A newer debt
 *  replaces an older one. */
export function oweSettingsFocus(target: string): void {
  cancel?.();
  const observer = new MutationObserver(() => {
    if (settle(target)) cancel?.();
  });
  const moved = (e: Event) => {
    if (e.isTrusted) cancel?.();
  };
  const stop = () => {
    observer.disconnect();
    window.removeEventListener('keydown', moved, true);
    window.removeEventListener('pointerdown', moved, true);
    if (cancel === stop) cancel = null;
  };
  cancel = stop;
  observer.observe(document.body, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ['disabled'],
  });
  window.addEventListener('keydown', moved, true);
  window.addEventListener('pointerdown', moved, true);
  queueMicrotask(() => {
    if (cancel === stop && settle(target)) stop();
  });
}
