/** The conversations build's RESTORE TAIL, one per built manager — web's half of
 *  the shape native already has (`ConversationsSession::start_receive_loop`'s
 *  prologue awaits the replica restore; activation does not).
 *
 *  The wasm `restoreMlsState` stays pending, by design, for as long as the
 *  replica read keeps meeting a transport fault (`devices.md` § Cross-device
 *  MLS group-state sync, the *launch resilience* status entry) — so it cannot
 *  ride the build, whose settle deadline (`#lib/singleton-build`) would kill
 *  every launch whose nest stayed unreachable for longer than 45 s. The build
 *  resolves once the manager is installed; the restore and the passes ordered
 *  after it run here, and every reader that needs a RESTORED engine — the
 *  receive rail before its first MLS pass, a caller acting on the user's
 *  behalf — waits on this instead.
 *
 *  Keyed by the manager object, so a superseded build's tail can never be
 *  mistaken for its replacement's. `abandon` lets go of the waiters of a build
 *  the module has retired (an actor switch, a memo clear): the tail itself
 *  cannot be stopped, but nobody waits on it any more. */
export class RestoreTails<M extends object> {
  #tails = new WeakMap<M, { settled: boolean; done: Promise<void>; release: () => void }>();

  /** Run `run` as `m`'s tail. The returned promise resolves when it settles,
   *  whichever way (a failure is the tail's own to log), or when `m` is
   *  abandoned. A second `begin` for the same manager is refused. */
  begin(m: M, run: () => Promise<void>): Promise<void> {
    if (this.#tails.has(m)) throw new Error('restore tail: already begun for this manager');
    let release!: () => void;
    const done = new Promise<void>((resolve) => (release = resolve));
    const entry = { settled: false, done, release };
    this.#tails.set(m, entry);
    let ran: Promise<void>;
    try {
      ran = run();
    } catch (e) {
      ran = Promise.reject(e);
    }
    ran.then(
      () => undefined,
      () => undefined,
    ).finally(() => {
      entry.settled = true;
      entry.release();
    });
    return done;
  }

  /** Has `m`'s tail settled? True too for a manager with no tail (one built
   *  by a path that runs none — nothing is pending on it). */
  settled(m: M): boolean {
    return this.#tails.get(m)?.settled ?? true;
  }

  /** Resolves once `m`'s tail has settled or `m` was abandoned; at once for a
   *  manager with no tail. Never rejects. */
  wait(m: M): Promise<void> {
    return this.#tails.get(m)?.done ?? Promise.resolve();
  }

  /** Release every waiter on `m` without marking its tail settled: `settled`
   *  keeps answering false, so a retired engine is never read as restored. */
  abandon(m: M): void {
    this.#tails.get(m)?.release();
  }
}
