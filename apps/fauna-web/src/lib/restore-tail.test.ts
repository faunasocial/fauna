// Behavioural cover for `RestoreTails` — the conversations build's restore,
// split off the build (`#lib/conversations`' `buildConversationsManager`).
// Assertions are on STATE and promise ordering, never on elapsed time.

import { assert, assertEquals, assertThrows } from "jsr:@std/assert";
import { RestoreTails } from "./restore-tail.ts";

/** A tail the test settles by hand — the wasm restore that stays pending
 *  while the replica read is cut off. */
function held() {
  let resolve!: () => void;
  let reject!: (e: unknown) => void;
  const p = new Promise<void>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { run: () => p, resolve, reject };
}

const tick = () => new Promise<void>((r) => setTimeout(r, 0));

Deno.test("a manager with no tail reads settled and its wait resolves at once", async () => {
  const tails = new RestoreTails<object>();
  const m = {};
  assert(tails.settled(m));
  await tails.wait(m);
});

Deno.test("a pending tail holds its waiters, and its settling releases them", async () => {
  const tails = new RestoreTails<object>();
  const m = {};
  const restore = held();
  void tails.begin(m, restore.run);
  let waited = false;
  void tails.wait(m).then(() => (waited = true));
  await tick();
  assert(!tails.settled(m), "the restore is still pending — the engine is not restored");
  assert(!waited, "a waiter must not pass a pending restore");
  restore.resolve();
  await tick();
  assert(tails.settled(m));
  assert(waited);
});

Deno.test("a tail that fails still settles — a failed restore is the tail's own to log", async () => {
  const tails = new RestoreTails<object>();
  const m = {};
  const restore = held();
  const done = tails.begin(m, restore.run);
  restore.reject(new Error("restore mls state: nest rejected"));
  await done;
  assert(tails.settled(m));
});

Deno.test("a tail that throws synchronously still settles", async () => {
  const tails = new RestoreTails<object>();
  const m = {};
  await tails.begin(m, () => {
    throw new Error("boom");
  });
  assert(tails.settled(m));
});

Deno.test("abandoning releases the waiters but never reads the engine as restored", async () => {
  const tails = new RestoreTails<object>();
  const m = {};
  const restore = held();
  void tails.begin(m, restore.run);
  let waited = false;
  void tails.wait(m).then(() => (waited = true));
  tails.abandon(m);
  await tick();
  assert(waited, "a retired build's waiters must not hang on its tail");
  assert(!tails.settled(m), "an abandoned, still-pending restore is not a settled one");
});

Deno.test("tails are per manager — a superseded build's tail never stands for its replacement's", async () => {
  const tails = new RestoreTails<object>();
  const old = {};
  const next = {};
  const oldRestore = held();
  void tails.begin(old, oldRestore.run);
  await tails.begin(next, () => Promise.resolve());
  assert(tails.settled(next));
  assert(!tails.settled(old));
  assertEquals(tails.settled({}), true);
});

Deno.test("a second tail for the same manager is refused", () => {
  const tails = new RestoreTails<object>();
  const m = {};
  void tails.begin(m, () => Promise.resolve());
  assertThrows(() => tails.begin(m, () => Promise.resolve()));
});
