// The launch and onboarding stages' gated elements paint from the shared
// `Possibility` answers and their gestures ask the same answer first
// (`docs/goal/ui/README.md` § Offer only what is possible, rule 6;
// `docs/goal/behavior/nest-retirement.md`, `onboarding.md`). The answers are
// shared Rust, pinned there (`NestRetireMachine::retry_possibility` and its
// two siblings, `AccountIndexRefusal::start_over_possibility`,
// `launch_recover_possibility`, `GoalRow::cover_select_possibility`); the
// runtime halves below run web's own paint over stand-ins of those answers
// (the retire retry absent until a step failed and live after, the account-index
// reset absent on a newer build's index and live on a malformed one), and the
// source halves pin that the pages read the answers and keep no state check
// beside the paint (testing.md convention 17).
//
// Crude like its siblings: the source halves read the files as TEXT with
// comments stripped.
import { assert, assertEquals } from 'jsr:@std/assert@1';
import { formGate, formRefusal } from '../form-gate.ts';
import type { Possibility } from '../possibility.ts';
import { stripComments } from '../source-contract.ts';
import {
  retireControlPaint,
  retirePressAllowed,
  type RetireControlAnswers,
} from './retire-possibility.ts';

const read = (rel: string) => Deno.readTextFile(new URL(rel, import.meta.url)).then(stripComments);

const ABSENT = JSON.stringify({ state: 'absent' });
const POSSIBLE = JSON.stringify({ state: 'possible' });

/** The machine's three answers for a run that has / has not stopped on a
 *  failed step (stand-in of `retry_possibility`, `force_server_possibility`,
 *  `back_possibility`). */
function retireMachine(stoppedOnFailure: boolean, offerStanding: boolean): RetireControlAnswers {
  return {
    retryPossibilityJson: () => (stoppedOnFailure ? POSSIBLE : ABSENT),
    forceServerPossibilityJson: () => (offerStanding ? POSSIBLE : ABSENT),
    backPossibilityJson: () => (stoppedOnFailure ? POSSIBLE : ABSENT),
  };
}

Deno.test('the retire retry is not shown while the run is in flight and live once a step failed', () => {
  const running = retireMachine(false, false);
  assertEquals(retireControlPaint(running, 'retry').shown, false);
  assertEquals(retirePressAllowed(running, 'retry'), false);
  assertEquals(retireControlPaint(running, 'back').shown, false);
  const failed = retireMachine(true, true);
  const retry = retireControlPaint(failed, 'retry');
  assert(retry.shown && !retry.disabled);
  assertEquals(retirePressAllowed(failed, 'retry'), true);
  assertEquals(retireControlPaint(failed, 'forceServer').shown, true);
  assertEquals(retireControlPaint(failed, 'back').shown, true);
  // Before the machine exists nothing is offered.
  assertEquals(retireControlPaint(null, 'retry').shown, false);
  assertEquals(retirePressAllowed(null, 'back'), false);
});

const NEWER_BUILD: Possibility = { state: 'absent' };
const MALFORMED: Possibility = { state: 'possible' };

Deno.test('the account-index reset is not shown on a newer build and is live on a malformed index', () => {
  assertEquals(formGate(NEWER_BUILD).shown, false);
  assertEquals(formRefusal(NEWER_BUILD), '');
  const live = formGate(MALFORMED);
  assert(live.shown && !live.disabled);
  assertEquals(formRefusal(MALFORMED), null);
});

Deno.test('the retire page paints its run controls from the machine answers and keeps no failed-step scan', async () => {
  const page = await read('../components/NestRetirePage.svelte');
  assert(page.includes("retireControlPaint(m, 'retry')"), 'retire: retry is not painted from the answer');
  assert(page.includes("retireControlPaint(m, 'forceServer')"), 'retire: force-server is not painted from the answer');
  assert(page.includes("retireControlPaint(m, 'back')"), 'retire: back is not painted from the answer');
  assert(page.includes("retirePressAllowed(m, 'retry')"), 'retire: the retry press does not ask');
  assert(page.includes("retirePressAllowed(m, 'forceServer')"), 'retire: the force press does not ask');
  assert(/function back\(\)[^{]*\{[^}]*retirePressAllowed\(m, 'back'\)/.test(page), 'retire: back does not ask');
  assert(!page.includes('runFailed'), 'retire: a failed-step scan is back beside the paint');
  assert(!page.includes('snap.force_server_offered'), 'retire: a force_server_offered check is back beside the paint');
  assert(!/'Failed' in s\.state\)\s*\?\?\s*false/.test(page), 'retire: an any-step-failed scan is back');
});

Deno.test('the onboarding route paints the launch and goal controls from the shared answers', async () => {
  const page = await read('../../routes/onboarding/+page.svelte');
  assert(page.includes('launchRecoverPossibility(recoverableBoxes.length)'), 'launch: the recover button never asks its answer');
  assert(page.includes('formGate(askPossibility(launchRecoverAsk)).shown'), 'launch: the recover button is not painted from the answer');
  assert(/async function recoverFromLaunch\(\)\s*\{\s*if \(formRefusal\(askPossibility\(launchRecoverAsk\)\)/.test(page), 'launch: the recover gesture does not ask first');
  assert(!/\{#if recoverableBoxes\.length > 0\}/.test(page), 'launch: a box-emptiness check is back beside the paint');
  assert(page.includes('accountIndexStartOverPossibility(accountIndexRefusal)'), 'launch: the reset never asks its answer');
  assert(page.includes('{#if accountIndexResetGate.shown}'), 'launch: the reset is not painted from the answer');
  assert(/function revealAccountIndexReset\(\)\s*\{\s*if \(formRefusal\(/.test(page), 'launch: the reveal does not ask first');
  assert(/async function confirmAccountIndexReset\(\)\s*\{\s*if \(formRefusal\(/.test(page), 'launch: the confirm does not ask first');
  assert(!/accountIndexRefusal\?\.kind !== 'Malformed'/.test(page), 'launch: a Malformed match is back beside the paint');
  assert(!/\{#if accountIndexRefusal\?\.kind === 'Malformed'\}/.test(page), 'launch: a Malformed match is back beside the paint');
  assert(page.includes('m!.providerCellPossibility(id, goal)'), 'providers: the table radio never asks its answer');
  assert(!/\{#if row\.candidates\.length > 1\}/.test(page), 'providers: a candidates check is back beside the paint');
});
