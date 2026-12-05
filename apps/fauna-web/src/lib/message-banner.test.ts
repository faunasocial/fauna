// Deno tests for the running tab's banner log. Run via:
//
//     deno test --allow-read --no-check apps/fauna-web/src/lib/message-banner.test.ts
//
// The when/for-whom decision is the shared `MessageNotificationTracker` and is
// pinned Rust-side; a stub manager stands in for it here. What is web's own is
// the log `fauna_e2e_agent::MESSAGE_BANNERS_KEY` reads, whose contract is
// "append-only for the process lifetime; both counters only ever increase" —
// an identity switch rebuilds the tracker, never the log.

import { messageBanners, raiseNewMessageBanners, resetMessageBanners } from './message-banner.ts';

function eq<T>(actual: T, expected: T, msg: string) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`${msg}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}

// A browser's constructor, minus the browser: every call is a banner handed over.
(globalThis as unknown as { Notification: unknown }).Notification = class {
  constructor(_title: string, _opts?: unknown) {}
};

function stubManager(rows: Array<{ threadId: string; label: string }>, seed: string[]) {
  return {
    newMessageBanners: () => rows.map((r) => ({ ...r, snippet: '' })),
    messageBannerSeed: () => seed,
  } as unknown as Parameters<typeof raiseNewMessageBanners>[0];
}

Deno.test('an actor reset keeps the fired log and both counters (the process-lifetime contract)', () => {
  raiseNewMessageBanners(stubManager([{ threadId: 't-1', label: 'a' }], ['t-0']));
  const before = messageBanners();
  eq(before.fired.length >= 1, true, 'the first tick fired');

  resetMessageBanners();
  const after = messageBanners();
  eq(after.started, before.started, 'started survives the reset');
  eq(after.completed, before.completed, 'completed survives the reset');
  eq(after.fired, before.fired, 'the fired log survives the reset');
  eq(after.seeded_with, [], 'the departing tracker\'s seed is not the incoming one\'s');

  raiseNewMessageBanners(stubManager([{ threadId: 't-3', label: 'b' }], ['t-1', 't-2']));
  const later = messageBanners();
  eq(later.fired.slice(before.fired.length), [{ thread_id: 't-3', label: 'b' }], 'a banner after the reset appends');
  eq(later.started, before.started + 1, 'started only grows');
  eq(later.completed, before.completed + 1, 'completed only grows');
});
