// The Nests page's and the Devices custody row's gated elements paint from the
// shared `Possibility` answers and their actions ask the same answer first
// (`docs/goal/ui/README.md` § Offer only what is possible, rule 6;
// `docs/goal/ui/nests.md` and `devices.md` § Errors & edge cases). The answers
// are shared Rust, pinned there (`fauna_client_pair`'s
// `LinkedNestRow::unlink_possibility` and siblings,
// `fauna_client_capabilities::custody_view::custody_revoke_possibility_for`);
// the runtime halves below run web's own paint over stand-ins of those answers
// (the unlink button absent on the home row and live on a pairing, the custody
// revoke blocked while pending and live once minted), and the source halves pin
// that each page reads the answer and keeps no row-field check beside the paint
// (testing.md convention 17).
//
// Crude like its siblings: the source halves read the files as TEXT with
// comments stripped.
import { assert, assertEquals } from 'jsr:@std/assert@1';
import { formGate, formRefusal } from './form-gate.ts';
import type { Possibility } from './possibility.ts';
import { stripComments } from './source-contract.ts';

const read = (rel: string) => Deno.readTextFile(new URL(rel, import.meta.url)).then(stripComments);

const ABSENT: Possibility = { state: 'absent' };
const POSSIBLE: Possibility = { state: 'possible' };
const REVOKE_PENDING: Possibility = {
  state: 'blocked',
  reason: { key: 'devices.custody_revoke_pending' },
};

// Stand-ins of the shared answers, over the row fields they read.
const unlinkAnswer = (row: { is_home: boolean }): Possibility => (row.is_home ? ABSENT : POSSIBLE);
const revokeAnswer = (row: { pending: boolean }): Possibility => (row.pending ? REVOKE_PENDING : POSSIBLE);

Deno.test('the unlink button is not shown on the home row and is live on a pairing', () => {
  const home = formGate(unlinkAnswer({ is_home: true }));
  assertEquals(home.shown, false);
  const pairing = formGate(unlinkAnswer({ is_home: false }));
  assert(pairing.shown && !pairing.disabled);
  // An absent control has nothing to refuse with: the press does nothing.
  assertEquals(formRefusal(unlinkAnswer({ is_home: true })), '');
  assertEquals(formRefusal(unlinkAnswer({ is_home: false })), null);
});

Deno.test('the custody revoke is disabled with its reason while pending and live once minted', () => {
  const pending = formGate(revokeAnswer({ pending: true }));
  assert(pending.shown && pending.disabled);
  assertEquals(formRefusal(revokeAnswer({ pending: true })) !== null, true);
  const live = formGate(revokeAnswer({ pending: false }));
  assert(live.shown && !live.disabled);
  assertEquals(formRefusal(revokeAnswer({ pending: false })), null);
});

Deno.test('the nests page paints each gated element from its shared answer and keeps no row-field check beside it', async () => {
  const page = await read('./components/NestsSection.svelte');
  for (const [face, ids] of [
    ['forwardQueueActionsPossibility', ['NESTS_FORWARD_RETRY_BUTTON', 'NESTS_FORWARD_DISCARD_BUTTON']],
    ['custodyRestoreSubmitPossibility', ['NESTS_CUSTODY_RESTORE_SUBMIT_BUTTON']],
    ['linkedNestUnlinkPossibility', ['NESTS_ITEM_UNLINK_BUTTON']],
    ['linkedNestBlessedPossibility', ['NEST_TRUST_BLESSED_TOGGLE']],
    ['linkedNestMintPossibility', ['NEST_TRUST_GRANT_MINT_BUTTON']],
    ['trustGrantKeepPossibility', ['NEST_TRUST_GRANT_KEEP_BUTTON']],
    ['trustGenerationRestorePossibility', ['NEST_TRUST_GENERATION_RESTORE']],
    ['custodyHolderRevokePossibility', ['NEST_TRUST_CUSTODY_REVOKE_BUTTON']],
  ] as [string, string[]][]) {
    assert(page.includes(`${face}(`), `${face} is never asked`);
    for (const id of ids) assert(page.includes(`IDS.${id}`), `IDS.${id} is gone`);
  }
  // Each press asks its answer first (`refused(...)` is the page's one refusal).
  for (
    const fn of [
      'const unlink = async',
      'const retryForwards = async',
      'const discardForwards = async',
      'const keepGrant = async',
      'const restoreGeneration = async',
      'const setBlessed = async',
      'async function revokeCustodyNest',
    ]
  ) {
    const at = page.indexOf(fn);
    assert(at >= 0, `${fn} not found`);
    assert(page.slice(at, at + 260).includes('refused('), `${fn} does not ask its answer first`);
  }
  assert(page.includes('refused(() => custodyRestoreSubmitPossibility(address))'), 'the restore press does not ask');
  assert(page.includes('refused(() => linkedNestMintPossibility(opening))'), 'the mint opener does not ask');
  // No row-field check beside the paint.
  for (
    const gone of [
      '{#if !p.is_home}\n              <button',
      '{#if g.unattested}\n                          <button',
      'generationShowsRestore',
      'disabled={c.pending}',
      "restoreInput.trim() === ''",
      '{#if p.mint_options.length > 0}',
      '{#if forwardView}',
    ]
  ) {
    assert(!page.includes(gone), `nests: a row-field check is back beside the paint: ${gone}`);
  }
});

Deno.test('the devices custody revoke paints from the shared answer and asks it at the press', async () => {
  const page = await read('./components/DevicesSection.svelte');
  assert(page.includes('custodyHolderRevokePossibility(row)'), 'devices: the revoke never asks its answer');
  assert(/function revokeCustody\(row[^)]*\)[^{]*\{\s*const refusal = formRefusal\(/.test(page), 'devices: the press does not ask first');
  assert(page.includes('disabled={revokeGate(row).disabled}'), 'devices: the revoke is not painted from the answer');
  assert(!/disabled=\{row\.pending\}/.test(page), 'devices: a pending check is back beside the paint');
});
