// The account-store edge's mail re-read (`docs/goal/ui/mail-settings.md`
// § Errors & edge cases, *Controls wait for their reads*): a first hydrate
// refused because this tab's account store had not come up yet
// (`common.needs_nest`) is read again the moment it does, so waiting alone
// makes the enable toggle and the rail's mail rows live — never a second
// visit. tui's `App::store_ready_page_ops`, linux's
// `DataMessage::AccountStoreReady` and android's and FaunaKit's UniFFI
// `set_store_ready_listener` are the twins. A read still refused after that
// edge reads again at each store change notice (`rereadAtStoreChange`).
//
// Dependency-free, so a unit test drives it with a fake machine and edge;
// `#lib/mail-usable` wires it to the session's one machine and
// `accountRuntimeNextSettled`.

/** The two calls the re-read needs off a mail-settings machine. */
export interface RereadableMailMachine {
  snapshot(): unknown;
  hydrate(): Promise<unknown>;
}

/** Whether the machine's LIVE snapshot holds a resolved read. */
function resolved(machine: RereadableMailMachine): boolean {
  const snap = machine.snapshot() as { read?: boolean } | null | undefined;
  return snap?.read === true;
}

/** Wait for the store-ready edge, then read again when no read has resolved.
 *  Resolves `true` when it read, `false` when the first read had resolved
 *  before or by the edge (nothing to do). The edge decides when; the live
 *  snapshot decides whether, so a read that resolved meanwhile is never made
 *  twice. A failed re-read rides the machine's snapshot, as the visit's does. */
export async function rereadAtStoreReady(
  machine: RereadableMailMachine,
  storeReady: () => Promise<void>,
): Promise<boolean> {
  if (resolved(machine)) return false;
  await storeReady();
  if (resolved(machine)) return false;
  await machine.hydrate().catch(() => {});
  return true;
}

/** Read again at each store change notice while no read has resolved; returns
 *  the stop. A read still refused after the store-ready edge waits on the
 *  store's first listing of the scope (`account-client-lifecycle.md`
 *  § The first listing): this tab's runtime lists at its first pass, which
 *  runs at the reconnect after its start has settled — the edge — and that
 *  listing is a change of the store, this notice (`mail-settings.md` § Errors
 *  & edge cases, *Controls wait for their reads*; tui's
 *  `App::store_changed_settings_ops`). Subscribe before the visit's own read:
 *  the notice replays nothing. The live snapshot decides at every notice, so a
 *  resolved read is never read again — the subscription ends at the first
 *  notice that finds it resolved, or as soon as a re-read resolves it. A
 *  notice landing while a re-read is in flight reads once more after it (that
 *  read may have started before the listing landed). `reread` runs after each
 *  re-read (the Mail page's repaint). */
export function rereadAtStoreChange(
  machine: RereadableMailMachine,
  subscribe: (listener: () => void) => () => void,
  reread: () => void = () => {},
): () => void {
  let stopped = false;
  let reading = false;
  let again = false;
  let unsubscribe: (() => void) | null = null;
  const stop = () => {
    stopped = true;
    unsubscribe?.();
    unsubscribe = null;
  };
  const onNotice = async () => {
    if (stopped) return;
    if (resolved(machine)) return stop();
    if (reading) {
      again = true;
      return;
    }
    reading = true;
    try {
      do {
        again = false;
        await machine.hydrate().catch(() => {});
        if (!stopped) reread();
      } while (again && !stopped && !resolved(machine));
    } finally {
      reading = false;
    }
    if (resolved(machine)) stop();
  };
  unsubscribe = subscribe(() => void onNotice());
  return stop;
}
