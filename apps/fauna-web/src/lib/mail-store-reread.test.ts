// Behavioural cover for `rereadAtStoreReady` — the account-store edge's mail
// re-read (`docs/goal/ui/mail-settings.md` § Errors & edge cases, *Controls
// wait for their reads*). Assertions are on state (how many reads, what the
// snapshot holds), never on elapsed time.

import { assertEquals } from "jsr:@std/assert";
import { rereadAtStoreChange, rereadAtStoreReady } from "./mail-store-reread.ts";

/** A machine whose reads are refused until `storeUp`, like one over a store
 *  still assembling. */
function machine() {
  const m = {
    storeUp: false,
    read: false,
    hydrates: 0,
    snapshot: () => ({ read: m.read }),
    hydrate: () => {
      m.hydrates += 1;
      if (!m.storeUp) return Promise.reject(new Error("common.needs_nest"));
      m.read = true;
      return Promise.resolve();
    },
  };
  return m;
}

/** An edge the test fires by hand. */
function edge() {
  let fire!: () => void;
  const ready = new Promise<void>((resolve) => (fire = resolve));
  return { ready: () => ready, fire };
}

Deno.test("a first read refused before the store came up is read again at the edge", async () => {
  const m = machine();
  await m.hydrate().catch(() => {});
  assertEquals(m.read, false, "the mount's read was refused: still loading");

  const e = edge();
  const reread = rereadAtStoreReady(m, e.ready);
  await Promise.resolve();
  assertEquals(m.hydrates, 1, "nothing reads before the store is up");

  m.storeUp = true;
  e.fire();
  assertEquals(await reread, true);
  assertEquals(m.hydrates, 2);
  assertEquals(m.read, true, "waiting alone made the read resolve");
});

Deno.test("a read that resolved before the edge is not made twice", async () => {
  const m = machine();
  m.storeUp = true;
  await m.hydrate();

  assertEquals(await rereadAtStoreReady(m, () => Promise.resolve()), false);
  assertEquals(m.hydrates, 1);

  const late = machine();
  const e = edge();
  const reread = rereadAtStoreReady(late, e.ready);
  late.storeUp = true;
  await late.hydrate(); // the page's own read landed first
  e.fire();
  assertEquals(await reread, false, "the live snapshot decides at the edge");
  assertEquals(late.hydrates, 1);
});

/** A store change notice the test fires by hand: the `onStoreChange` shape. */
function notices() {
  const listeners = new Set<() => void>();
  return {
    subscribe: (l: () => void) => {
      listeners.add(l);
      return () => {
        listeners.delete(l);
      };
    },
    fire: () => {
      for (const l of [...listeners]) l();
    },
    get count() {
      return listeners.size;
    },
  };
}

/** Let the re-read's promise chain settle. */
async function settle() {
  for (let i = 0; i < 10; i++) await Promise.resolve();
}

Deno.test("a read still refused after the edge is read again at each store change", async () => {
  const m = machine();
  const n = notices();
  let repaints = 0;
  rereadAtStoreChange(m, n.subscribe, () => (repaints += 1));
  await m.hydrate().catch(() => {}); // the visit's own read, refused
  assertEquals(m.hydrates, 1);

  n.fire(); // a change that is not yet the first listing
  await settle();
  assertEquals(m.hydrates, 2, "a notice while unread reads again");
  assertEquals(m.read, false);

  m.storeUp = true;
  n.fire(); // the first listing lands
  await settle();
  assertEquals(m.hydrates, 3);
  assertEquals(m.read, true, "waiting alone made the read resolve");
  assertEquals(repaints, 2, "each re-read repaints");
  assertEquals(n.count, 0, "a resolved read ends the watch");

  n.fire();
  await settle();
  assertEquals(m.hydrates, 3, "a resolved read is never read again");
});

Deno.test("a store change finds a resolved read and reads nothing", async () => {
  const m = machine();
  const n = notices();
  rereadAtStoreChange(m, n.subscribe);
  m.storeUp = true;
  await m.hydrate(); // the page's own read resolved first
  n.fire();
  await settle();
  assertEquals(m.hydrates, 1, "the live snapshot decides at the notice");
  assertEquals(n.count, 0);
});

Deno.test("a notice during a re-read reads once more after it", async () => {
  const m = machine();
  const n = notices();
  rereadAtStoreChange(m, n.subscribe);
  n.fire(); // starts a re-read, refused
  n.fire(); // lands while it is in flight
  m.storeUp = true; // the listing landed meanwhile
  await settle();
  assertEquals(m.hydrates, 2, "the in-flight read is followed by one more");
  assertEquals(m.read, true);
});
