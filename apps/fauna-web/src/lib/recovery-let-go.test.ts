// Deno tests for the Recovery-kit let-go's gates. Run via:
//
//     just web-unit-test
//
// Web's render-only-while-dead test for `docs/goal/ui/settings.md` § Recovery
// kit, the fifth act — tui's
// `the_let_go_renders_only_while_a_generation_is_dead_and_arms_on_the_word`
// is the reference.

import { letGoAnswer, letGoRenders, type DeadGenerations } from './recovery-let-go.ts';

// The button's arming on the confirm word is shared Rust's
// (`generation_let_go::let_go_possibility`, read over wasm as
// `recoveryLetGoPossibility`); `personal-settings-possibility-contract.test.ts`
// pins that the page paints from it and asks it again.

const copy = {
  let_go_done: (v: { retired: string }) => `${v.retired} unreadable items were let go.`,
  let_go_kept: 'Some of this data became readable again and was kept.',
};
const nothingDead: DeadGenerations = { generation_ids: [], unreadable_status: null };
const oneDead: DeadGenerations = {
  generation_ids: ['07'.repeat(32)],
  unreadable_status: { key: 'settings.recovery_kit.unreadable_status_undated', args: { rows: '11' } },
};

Deno.test('the trio renders only while the shared line is present', () => {
  if (letGoRenders(null)) throw new Error('an unread dead list must not render the trio');
  if (letGoRenders(nothingDead)) throw new Error('nothing dead — the trio stays off the page');
  if (!letGoRenders(oneDead)) throw new Error('a dead generation renders the trio');
});

Deno.test('the answer names the retired count, and a kept generation', () => {
  const done = letGoAnswer({ retired: 11, kept: false, dead: nothingDead }, copy);
  if (done !== '11 unreadable items were let go.') throw new Error(`got ${JSON.stringify(done)}`);
  const kept = letGoAnswer({ retired: 3, kept: true, dead: oneDead }, copy);
  if (kept !== '3 unreadable items were let go. Some of this data became readable again and was kept.') {
    throw new Error(`a kept generation is named, never skipped; got ${JSON.stringify(kept)}`);
  }
});
