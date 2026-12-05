// Deno test for the presentation seam and its containers' rules on web — web's
// `shown-as-answered` check (`docs/goal/architecture/e2e-systematic-ui-walks.md`
// § Implementation status today; web has no in-process walk, so the check is
// this unit test over ready-made answers). The answers are fixtures in the
// wasm face's serde form: `presentationOf` reads the real table, which holds
// first-tier rows alone. Run via:
//
//     deno test apps/fauna-web/src/lib/presentation.test.ts

import {
  overflowPaint,
  presentPage,
  settingsEntries,
  settingsSurfaceOf,
  type Container,
  type Presentation,
  type Tier,
} from './presentation.ts';
import type { Possibility } from './possibility.ts';

function eq<T>(actual: T, expected: T, msg: string) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${msg}\n  expected: ${e}\n  actual:   ${a}`);
}

const POSSIBLE: Possibility = { state: 'possible' };
const BLOCKED: Possibility = { state: 'blocked', reason: { key: 'common.still_loading', args: {} } } as Possibility;
const ABSENT: Possibility = { state: 'absent' };

/** An answer as the wasm face gives it for an element of the page `PAGE`,
 *  `placed` and `container` by the type's two reading rules
 *  (`Presentation::placed`, `Presentation::container_on`). */
const PAGE = 'notifications';
function answer(tier: Tier, possibility: Possibility = POSSIBLE, hidden = false, surface = 'page'): Presentation {
  const placed = possibility.state === 'absent' || hidden ? null : tier;
  let container: Container | null = null;
  if (placed === 'first') container = 'primary';
  else if (placed === 'back') container = surface === 'disclosure' ? 'primary' : 'overflow';
  else if (placed === 'settings') container = surface === PAGE ? 'primary' : 'settings_entry';
  return { possibility, relevance: hidden ? 'hidden' : 'shown', tier, surface, placed, container };
}

// One page of fixture elements: one of each tier, plus an absent, a hidden and
// a blocked one, and the two surfaces a page paints itself (a back-tier
// element behind its own disclosure, a settings-tier one on its own page).
const FIXTURE: Record<string, Presentation> = {
  heading: answer('first'),
  later: answer('back'),
  moved: answer('settings', POSSIBLE, false, 'muted-words'),
  gone: answer('first', ABSENT),
  switched_off: answer('back', POSSIBLE, true),
  waiting: answer('back', BLOCKED),
  action: answer('first'),
  dialog: answer('back', POSSIBLE, false, 'disclosure'),
  own_setting: answer('settings', POSSIBLE, false, PAGE),
};
const DECLARED = ['heading', 'later', 'moved', 'gone', 'switched_off', 'waiting', 'action', 'dialog', 'own_setting'];

Deno.test('each element lands in the container its answer places it, in declared order', () => {
  const p = presentPage(DECLARED, (id) => FIXTURE[id]);
  eq(p.primary, ['heading', 'action', 'dialog', 'own_setting'], 'page body: first, disclosure, own-page settings');
  eq(p.overflow, ['later', 'waiting'], 'overflow: back-tier, blocked placed like possible');
  eq(p.settings_entry, ['moved'], 'settings entry');
});

Deno.test('an absent or hidden element is in no container', () => {
  const p = presentPage(DECLARED, (id) => FIXTURE[id]);
  for (const id of ['gone', 'switched_off']) {
    eq([...p.primary, ...p.overflow, ...p.settings_entry].includes(id), false, `${id} painted nowhere`);
  }
});

Deno.test('the overflow paints nothing while the page has no back-tier element', () => {
  eq(overflowPaint([], false), { toggle: false, shown: [] }, 'closed, empty');
  eq(overflowPaint([], true), { toggle: false, shown: [] }, 'open, empty');
});

Deno.test('the overflow toggle stands closed on arrival and reveals the back tier only while open', () => {
  const overflow = presentPage(DECLARED, (id) => FIXTURE[id]).overflow;
  eq(overflowPaint(overflow, false), { toggle: true, shown: [] }, 'closed');
  eq(overflowPaint(overflow, true), { toggle: true, shown: ['later', 'waiting'] }, 'open');
});

Deno.test('a Settings entry is painted only while its own answer still places it settings', () => {
  const rows = [
    { page: 'notifications', id: 'a' },
    { page: 'notifications', id: 'b' },
    { page: 'notifications', id: 'c' },
  ];
  const answers: Record<string, Presentation> = {
    a: answer('settings', POSSIBLE, false, 'muted-words'),
    b: answer('settings', ABSENT, false, 'muted-words'),
    c: answer('settings', BLOCKED, false, 'muted-words'),
  };
  eq(settingsEntries(rows, (r) => answers[r.id]).map((r) => r.id), ['a', 'c'], 'absent dropped, blocked kept');
});

Deno.test('a page whose elements are all first-tier keeps its layout: everything first, no overflow', () => {
  // The Notifications pilot: every row ui.yaml gives it is first-tier on `page`.
  const notifications = [
    'page-heading',
    'error-message',
    'notification-count-badge',
    'notification-mark-read',
    'notification-clear',
  ];
  const p = presentPage(notifications, () => answer('first'));
  eq(p.primary, notifications, 'declared order, unchanged');
  eq(p.overflow, [], 'no overflow');
  eq(p.settings_entry, [], 'no settings entry');
  eq(overflowPaint(p.overflow, false).toggle, false, 'no overflow toggle');
});

Deno.test('a Settings sub-page route names its ui.yaml page as the surface', () => {
  eq(settingsSurfaceOf(''), 'settings', 'root');
  eq(settingsSurfaceOf('status'), 'settings', 'status synonym');
  eq(settingsSurfaceOf('logs'), 'settings-logs', 'logs');
  eq(settingsSurfaceOf('web'), 'web-settings', 'web');
  eq(settingsSurfaceOf('member-review'), 'member_review', 'member review');
  eq(settingsSurfaceOf('muted-words'), 'muted-words', 'same name');
  eq(settingsSurfaceOf('account'), null, 'inside pages.settings');
});
