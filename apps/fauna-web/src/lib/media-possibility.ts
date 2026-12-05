/**
 * The Media page's write affordances, painted from the shared media machine's
 * answers (`docs/goal/ui/media.md` § Errors & edge cases → *What this person
 * may write*; `docs/goal/ui/README.md` § Offer only what is possible, rule 6).
 * `file-upload` / `upload-button` paint from `MediaMachine::upload_possibility`,
 * `media-delete-button` / `file-version-restore-button` from
 * `MediaMachine::write_possibility(<item filter_value>)`, and
 * `file-version-undelete-button` from `MediaMachine::recovery_possibility` —
 * the page derives none of it, and the machine's gestures refuse on the same
 * readings.
 */
import { paintPossibility, type Possibility } from './possibility.ts';

/** The answers the wasm `MediaMachine` gives, as its serde JSON. */
export interface MediaPossibilitySource {
  uploadPossibilityJson(): string;
  writePossibilityJson(folder: string): string;
  recoveryPossibilityJson(folder: string): string;
}

export type Paint = ReturnType<typeof paintPossibility>;

/** The upload controls' paint. Before the machine exists they are shown but
 *  dead, with nothing to say yet. */
export function uploadPaint(machine: MediaPossibilitySource | null): Paint {
  if (!machine) return { shown: true, disabled: true, reason: null };
  return paintPossibility(JSON.parse(machine.uploadPossibilityJson()) as Possibility);
}

/** The delete and restore controls' paint on an item of the set
 *  `filterValue` names. A followed item is head-only: absent. */
export function writePaint(
  machine: MediaPossibilitySource | null,
  filterValue: string,
  followed: boolean,
): Paint {
  if (!machine || followed) return paintPossibility({ state: 'absent' });
  return paintPossibility(JSON.parse(machine.writePossibilityJson(filterValue)) as Possibility);
}

/** `file-version-undelete-button`'s paint on a pruned version of an item of
 *  the set `filterValue` names: possible only on the caller's own set, since
 *  the nest's undelete is owner-scoped (`docs/goal/behavior/file-versions.md`
 *  § Retention (3)) — a writing member of a shared set is offered none. A
 *  followed item is head-only: absent. */
export function recoveryPaint(
  machine: MediaPossibilitySource | null,
  filterValue: string,
  followed: boolean,
): Paint {
  if (!machine || followed) return paintPossibility({ state: 'absent' });
  return paintPossibility(JSON.parse(machine.recoveryPossibilityJson(filterValue)) as Possibility);
}

/** `share-link-button`'s paint on an opened item: the shared
 *  `share_link_possibility` over the item's `share_link_eligible` (a followed
 *  item is never eligible) — absent where the file cannot be linked
 *  (`docs/goal/behavior/share-links.md` § Which files can be linked). `ask` is
 *  the wasm call; before it can answer (the chunk not loaded) the button is
 *  absent, never offered on a guess. */
export function shareLinkPaint(
  ask: (eligible: boolean) => Possibility,
  eligible: boolean,
  followed: boolean,
): Paint {
  try {
    return paintPossibility(ask(eligible && !followed));
  } catch {
    return paintPossibility({ state: 'absent' });
  }
}
