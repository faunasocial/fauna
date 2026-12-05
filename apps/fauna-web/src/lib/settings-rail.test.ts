// Deno test for `offeredSettingsNavs` — the Settings search's `offeredNavs`
// is exactly the rail rows shown live (settings.md § Layout & flow item 0: an
// app offers only results on the sub-pages its rail shows). Run via:
//
//     deno test apps/fauna-web/src/lib/settings-rail.test.ts

import { offeredSettingsNavs, SETTINGS_RAIL } from './settings-rail.ts';
import { MAIL_SUBPAGES } from './mail-gate.ts';

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

Deno.test('the landing is offered as status and every live row by its slug', () => {
  const navs = offeredSettingsNavs({ state: 'possible' });
  assert(navs[0] === 'status', `first nav is status: ${navs[0]}`);
  assert(!navs.includes(''), 'the bare landing slug is never passed');
  assert(navs.length === SETTINGS_RAIL.length, 'mail usable: every row offered');
  assert(navs.includes('personalization') && navs.includes('mail-spam'), 'rows by slug');
});

Deno.test('a mail sub-page row disabled or hidden by the mail gate is not offered', () => {
  for (const answer of [
    { state: 'absent' as const },
    { state: 'blocked' as const, reason: { key: 'x', args: {} } },
    null,
  ]) {
    const navs = offeredSettingsNavs(answer as never);
    for (const id of MAIL_SUBPAGES) assert(!navs.includes(id), `${id} withheld`);
    assert(navs.includes('mail-settings'), 'Mail & Calendar stays: the one unblocking step');
  }
});
