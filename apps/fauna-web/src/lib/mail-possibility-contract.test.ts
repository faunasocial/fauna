// The mail-settings pages' gated elements paint from the shared `Possibility`
// answers and their actions ask the same answer first (`docs/goal/ui/README.md`
// § Offer only what is possible, rule 6; `docs/goal/ui/mail-settings.md` §
// Errors & edge cases). The answers are shared Rust, pinned there
// (`fauna_client_mail_settings`: `MailExportSnapshot::run_control_possibility`,
// `AliasView::row_controls_possibility`, `MailAliasesSnapshot::submit_possibility`,
// `add_credential_submit_possibility`, `member_(un|re)subscribe_possibility`,
// `MailImportSnapshot::*_possibility`); the runtime halves below run web's own
// paint (`#lib/mail-affordances`) over stand-ins of those answers, and the
// source halves pin that each page reads the answer and keeps no state check
// beside the paint (testing.md convention 17).
//
// Crude like its siblings: the source halves read the files as TEXT with
// comments stripped.
import { assert, assertEquals } from 'jsr:@std/assert@1';
import { paintAnswer, refusal } from './mail-affordances.ts';
import type { Possibility } from './possibility.ts';
import { stripComments } from './source-contract.ts';

const read = (rel: string) => Deno.readTextFile(new URL(rel, import.meta.url)).then(stripComments);

const ABSENT: Possibility = { state: 'absent' };
const POSSIBLE: Possibility = { state: 'possible' };

// Stand-ins of the shared answers over the fields they read.
const exportRunControl = (sessionState: string | null): Possibility =>
  sessionState === 'Errored' ? ABSENT : POSSIBLE;
const aliasRowControls = (row: { is_canonical: boolean }): Possibility =>
  row.is_canonical ? ABSENT : POSSIBLE;
const memberUnsubscribe = (status: string): Possibility =>
  status === 'Subscribed'
    ? POSSIBLE
    : { state: 'blocked', reason: { key: 'mail_lists.member_already_unsubscribed' } };

Deno.test('the export run controls are not shown on a failed export and are live on a running one', () => {
  const failed = paintAnswer(exportRunControl('Errored'));
  assertEquals(failed.shown, false);
  for (const live of ['Running', 'Paused', 'Completed', null]) {
    const paint = paintAnswer(exportRunControl(live));
    assert(paint.shown && !paint.disabled, String(live));
  }
  assertEquals(refusal(exportRunControl('Errored')).refused, true);
  assertEquals(refusal(exportRunControl('Running')).refused, false);
});

Deno.test('the alias row controls are not shown on the canonical row and are live on any other', () => {
  assertEquals(paintAnswer(aliasRowControls({ is_canonical: true })).shown, false);
  const other = paintAnswer(aliasRowControls({ is_canonical: false }));
  assert(other.shown && !other.disabled);
  assertEquals(refusal(aliasRowControls({ is_canonical: true })).refused, true);
  assertEquals(refusal(aliasRowControls({ is_canonical: false })).refused, false);
});

Deno.test('the unsubscribe is disabled with its reason on an unsubscribed member', () => {
  const blocked = paintAnswer(memberUnsubscribe('Unsubscribed'));
  assert(blocked.shown && blocked.disabled);
  assertEquals(blocked.reason?.key, 'mail_lists.member_already_unsubscribed');
  const live = paintAnswer(memberUnsubscribe('Subscribed'));
  assert(live.shown && !live.disabled);
});

Deno.test('the export page paints its run controls from the shared answer and asks it at the press', async () => {
  const page = await read('./components/MailExportSection.svelte');
  assert(page.includes('machine.runControlPossibility()'), 'export: the run controls never ask their answer');
  // `$derived.by(() => …)` re-runs on every snapshot (the answer reads `snap`);
  // either form paints from the answer.
  assert(
    /const runPaint = \$derived(\.by\(\(\) => |\()paintAnswer\(/.test(page),
    'export: the run controls are not painted from the answer',
  );
  for (const id of ['PAUSE', 'RESUME', 'CANCEL']) {
    const at = page.indexOf(`IDS.MAIL_EXPORT_${id}_BUTTON`);
    assert(at >= 0, `export: ${id} is gone`);
    assert(page.slice(at, at + 160).includes('runPaint.disabled'), `export: ${id} is not painted from the answer`);
  }
  assert(/function onCancel\(\)[^{]*\{\s*const verdict = refusal\(gatedAnswer\('Cancel'\)\)/.test(page), 'export: the cancel press does not ask');
  assert(page.includes("action === 'Pause' || action === 'Resume' || action === 'Cancel'"), 'export: pause/resume do not ask at dispatch');
  assert(!page.includes('isFailedExport'), 'export: a failed-state check is back beside the paint');
  assert(!/session_state\s*===\s*'Errored'/.test(page), 'export: an Errored check is back beside the paint');
});

Deno.test('the import page paints its progress and source controls from the shared answers', async () => {
  const page = await read('./components/MailImportSection.svelte');
  for (
    const [ask, id, paint] of [
      ['runControlPossibility', 'MAIL_IMPORT_PAUSE_BUTTON', 'runPaint'],
      ['runControlPossibility', 'MAIL_IMPORT_RESUME_BUTTON', 'runPaint'],
      ['runControlPossibility', 'MAIL_IMPORT_CANCEL_BUTTON', 'runPaint'],
      ['dismissPossibility', 'MAIL_IMPORT_DISMISS_BUTTON', 'dismissPaint'],
      ['restartPossibility', 'MAIL_IMPORT_RESTART_BUTTON', 'restartPaint'],
      ['forgetSourcePossibility', 'MAIL_IMPORT_SOURCE_FORGET_BUTTON', 'forgetPaint'],
    ]
  ) {
    assert(page.includes(`'${ask}'`), `import: ${ask} is never asked`);
    const at = page.indexOf(`IDS.${id}`);
    assert(at >= 0, `import: ${id} is gone`);
    assert(page.slice(at, at + 260).includes(`${paint}.disabled`), `import: ${id} is not painted from its answer`);
  }
  assert(!page.includes('isFailedImport') && !page.includes('restartOffered'), 'import: a state check is back beside the paint');
  assert(!/\{#if snap\.source_remembered\}/.test(page), 'import: a remembered-source check is back beside the paint');
});

Deno.test('the alias page paints the sheet submit and the row controls from the shared answers', async () => {
  const page = await read('./components/MailAliasesSection.svelte');
  assert(page.includes('machine.submitPossibility(editingId != null, kind, patternInput)'), 'aliases: the submit never asks its answer');
  assert(/const submitVerdict = refusal\(submitAnswer\(\)\)/.test(page), 'aliases: the submit press does not ask');
  assert(page.includes('mailAliasRowControlsPossibility(v)'), 'aliases: the row controls never ask their answer');
  for (const id of ['DISABLED_TOGGLE', 'EDIT_BUTTON', 'REVOKE_BUTTON', 'OVERFLOW_MENU']) {
    const at = page.indexOf(`IDS.MAIL_ALIASES_LIST_ITEM_${id}`);
    assert(at >= 0, `aliases: ${id} is gone`);
    assert(page.slice(at, at + 200).includes('rowPaint(v).disabled'), `aliases: ${id} is not painted from the answer`);
  }
  for (const fn of ['openEdit', 'onRevoke', 'onDelete', 'onActiveToggle']) {
    const at = page.indexOf(`function ${fn}(`);
    assert(at >= 0 && page.slice(at, at + 120).includes('rowRefused(v)'), `aliases: ${fn} does not ask first`);
  }
  assert(!page.includes('v.is_canonical'), 'aliases: an is_canonical check is back beside the paint');
  assert(!/patternInput\.trim\(\)\s*===\s*''/.test(page), 'aliases: an empty-pattern check is back beside the paint');
});

Deno.test('the credential submit and the member controls paint from the shared answers', async () => {
  const settings = await read('./components/MailSettingsSection.svelte');
  assert(settings.includes("addCredentialSubmitPossibility(isPlain ? 'Plain' : 'OAuthBearer', passwordInput)"), 'credential: the submit never asks its answer');
  assert(settings.includes('disabled={credentialSubmitPaint.disabled}'), 'credential: the submit is not painted from the answer');
  assert(!settings.includes('t.settings.mail.password_required'), 'credential: an empty-password check is back beside the paint');
  assert(!/if \(!passwordInput\)/.test(settings), 'credential: an empty-password check is back in the submit');
  const lists = await read('./components/MailListsSection.svelte');
  assert(lists.includes('memberUnsubscribePossibility') && lists.includes('memberResubscribePossibility'), 'members: the answers are never asked');
  assert(!/disabled=\{m\.status !==/.test(lists), 'members: a status check is back beside the paint');
});
