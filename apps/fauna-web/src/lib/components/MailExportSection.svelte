<script lang="ts">
  // User-settings "Export mailbox" section: a person exports **their own** whole
  // mailbox in a standard format (mbox / Maildir++ / EML-zip) over a resumable
  // wizard — format → scope → confirm → progress → done. A dumb renderer of the
  // shared `MailExportMachine` (`libs/fauna-client-mail-settings`, WASM twin
  // `WasmMailExportMachine`): build over the singleton WS-RPC client → hydrate()
  // → render snapshot() → dispatch(action) → re-render. No export logic in the
  // SPA (priority #2). Lifts the linux lead shape
  // (apps/fauna-linux/src/settings/mail_export.rs). Reuses the settings page's
  // single `error-message` via the bindable `error`. Behavior + IDs:
  // docs/goal/behavior/mail-export.md, ui.yaml § mail-export /
  // mail-export-mailbox-progress-list.
  //
  // The machine has key custody, so this page owes it three things, and they
  // land together (custody without the spawn would open a session nothing
  // drives):
  //  1. It spawns `runExport()` after a `Start` or `Resume` that lands a
  //     `Running` session — fire-and-forget; the loop mutates the machine's own
  //     snapshot and a failure lands on its `error`.
  //  2. A progress tick repaints the snapshot while the loop runs. It only
  //     re-reads the snapshot: Cancel's two-click arm is its own state the tick
  //     never touches, so a repaint cannot disarm a Cancel just armed.
  //  3. Download dispatches `MailExportAction::Download` — never a link to the
  //     nest's URL, which would hand the user the still-sealed blob. The save
  //     itself is `#lib/mail-export-save` (§ Download flow step 5), and the
  //     Done summary then names the saved file, so the press is visible.
  import { connectionStatus, identity, reconnectTick } from '#lib/store';
  import { mailExportMachine, onPushEvent, staleSurfacesForPushKind } from '#lib/rpc';
    import { sweepStaleExportArchives } from '#lib/mail-export-save';
  import {
    ensureWasm,
    exportConfirmEstimate,
    exportFormatLabel,
    transferTiming,
    carveOutPossibility,
    mailUsableUnbuilt,
    type ExportConfirmEstimate,
    type TransferTiming,
  } from '#lib/wasm';
  import { blockedReason, paintAnswer, refusal } from '#lib/mail-affordances';
  import type { Possibility } from '#lib/possibility';
  import { byteSize, durationSecs } from '#lib/value-format';
  import { resolveLocalized } from '#lib/i18n/localized';
  import { onDestroy, onMount } from 'svelte';
  import { t } from '#lib/i18n/strings';
  import type { WasmMailExportMachine } from '../../../static/fauna_wasm.js';
  import { IDS } from '#lib/generated/uiIds';

  // The parent settings page owns the single error surface; export dispatch
  // errors flow into it (the same surface the other mail-settings sections use).
  let { error = $bindable('') } = $props();

  // Shapes mirror the shared `MailExportSnapshot` serde JSON (snake_case across
  // the serde_wasm_bindgen boundary; the step/format enums serialize as their
  // PascalCase variant-name string).
  interface MailboxOption { name: string; selected: boolean; message_count: number; sealed_bytes: number; }
  interface MailboxProgressView { name: string; exported: number; total: number; }
  interface ExportSnapshot {
    step: string; // "Format" | "Scope" | "Confirm" | "Progress" | "Done"
    format: string; // "Mbox" | "MaildirPlus" | "EmlZip"
    mailboxes: MailboxOption[];
    date_from: string;
    date_to: string;
    strip_headers: boolean;
    session_state: string | null; // "Running" | "Paused" | "Errored" | "Completed" | "Cancelled"
    exported_count: number;
    skipped_count: number;
    errored_count: number;
    total_count: number;
    mailbox_progress: MailboxProgressView[];
    error_log: string[];
    blob_bytes: number | null;
    download_url: string;
    saved_archive_path: string; // the saved file's name once Download finished
    started_at: number; // the session's epoch seconds; 0 before a session exists
    last_progress_at: number;
    status: string; // "Idle" | "Loading" | "Working"
    error: string | null;
  }

  // The Progress repaint cadence — the same 400 ms the linux lead ticks at.
  const PROGRESS_TICK_MS = 400;
  // How long an armed Cancel waits for its confirming click.
  const CANCEL_ARM_MS = 4000;

  let machine: WasmMailExportMachine | null = null;
  let snap = $state<ExportSnapshot | null>(null);
  let cancelArmed = $state(false);
  let tick: ReturnType<typeof setInterval> | null = null;
  let cancelArmTimer: ReturnType<typeof setTimeout> | null = null;

  const busy = $derived(snap?.status === 'Working');

  function applySnapshot(): void {
    if (!machine) return;
    snap = machine.snapshot() as unknown as ExportSnapshot;
    if (snap?.error) error = snap.error;
  }

  // The wizard open here follows an export started, finished, failed or
  // dismissed on another device (`StaleSurfaces::mail_export`, `mail-export.md`
  // § A failed export is a record the wizard shows until the user moves on): the
  // push re-runs the machine's own hydrate, which ignores the nudge while this
  // device holds a run. Page-gated by construction — this section is mounted
  // only while the Export page shows, and a visit re-reads anyway. A reconnect
  // re-reads too: a push sent while the socket was down is never replayed.
  let unsubPush: (() => void) | null = null;
  let unsubReconnect: (() => void) | null = null;

  async function rehydrate(): Promise<void> {
    if (!machine) return;
    try {
      await machine.hydrate();
      applySnapshot();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  onMount(async () => {
    const id = $identity;
    if (!id?.secretHex) return;
    try {
      await ensureWasm();
      machine = await mailExportMachine(id.secretHex, id.handle ?? '');
      await machine.hydrate();
      applySnapshot();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
    unsubPush = onPushEvent((kind) => {
      if (staleSurfacesForPushKind(kind).mail_export) void rehydrate();
    });
    // `reconnectTick` fires once on subscribe — skip that seed value.
    let firstTick = true;
    unsubReconnect = reconnectTick.subscribe(() => {
      if (firstTick) { firstTick = false; return; }
      void rehydrate();
    });
    // Temporary archives an earlier download left behind (best-effort).
    void sweepStaleExportArchives();
  });

  onDestroy(() => {
    unsubPush?.();
    unsubReconnect?.();
    stopProgressTick();
    if (cancelArmTimer) clearTimeout(cancelArmTimer);
  });

  // Download's answer. Its GET of `download_url` is an HTTP fetch, not a wire
  // kind, so the offline gate's per-kind class cannot name it; it still needs a
  // live nest, so it paints from the gate's carve-out answer
  // (`fauna_protocol::offline_class::carve_out_affordance` over wasm) — the
  // offline words and reason every other offline control uses
  // (`mail-export.md` § Download flow; `ui/README.md` § Offer only what is
  // possible, rule 6). `null` only while there is no snapshot to paint.
  const downloadAnswer = $derived(snap ? carveOutPossibility($connectionStatus) : null);
  const downloadPaint = $derived(paintAnswer(downloadAnswer));

  // Next off Scope and the Start, from the machine's own answers (zero
  // mailboxes, a malformed or inverted range — `mail-export.md` § Wizard
  // steps); the date drafts are the snapshot's, since each keystroke
  // dispatches. The press asks the same answer again. `gatedAnswer` reads
  // `snap`, so each repaints on every snapshot.
  const scopeNextPaint = $derived.by(() => paintAnswer(gatedAnswer('Next')));
  const startPaint = $derived.by(() => paintAnswer(gatedAnswer('Start')));

  // The progress step's run controls (`mail-export-pause-button`, `-resume-button`,
  // `-cancel-button`) paint from the shared
  // `MailExportSnapshot::run_control_possibility`, absent on a failed export
  // (a record, not a run: Dismiss is then the one control). `snap` is read so
  // it repaints on every snapshot; each press asks it again.
  const runPaint = $derived.by(() => paintAnswer(gatedAnswer('Pause')));

  /** The answer a gesture's control was painted from, asked again at the
   *  press (rule 6); `null` for a gesture no answer gates. */
  function gatedAnswer(action: unknown): Possibility | null {
    if (!machine || !snap) return null;
    if (action === 'Next' && snap.step === 'Scope') {
      return machine.nextPossibility(snap.date_from, snap.date_to) as Possibility;
    }
    if (action === 'Start') return machine.startPossibility() as Possibility;
    if (action === 'Pause' || action === 'Resume' || action === 'Cancel') {
      return machine.runControlPossibility() as Possibility;
    }
    return null;
  }

  async function dispatch(action: unknown): Promise<void> {
    if (!machine) {
      // Rule 7: a gesture whose machine is missing refuses with the shared
      // unbuilt reason on the page's `error-message`, never silently.
      error = resolveLocalized(blockedReason(mailUsableUnbuilt()));
      return;
    }
    if (action === 'Download') {
      // The press asks the Download's answer again before the machine runs:
      // offline it refuses with the reason, never a request failing mid-stream.
      const verdict = refusal(carveOutPossibility($connectionStatus));
      if (verdict.refused) {
        if (verdict.reason) error = resolveLocalized(verdict.reason);
        return;
      }
    }
    const asked = gatedAnswer(action);
    if (asked) {
      const verdict = refusal(asked);
      if (verdict.refused) {
        if (verdict.reason) error = resolveLocalized(verdict.reason);
        return;
      }
    }
    const shouldRun = action === 'Start' || action === 'Resume';
    if (shouldRun || action === 'Download') {
      // The handle names the archive's root directory and the saved file, and
      // can arrive or change after the machine was built — so it is read here,
      // at the gesture.
      const handle = $identity?.handle;
      if (handle) machine.setActorHandle(handle);
    }
    // The machine clears its own error when a new action starts; the shared
    // surface follows, so a refusal never outlives the retry that succeeded.
    error = '';
    try {
      await machine.dispatch(action);
      applySnapshot();
    } catch (e) {
      applySnapshot();
      if (!error) error = e instanceof Error ? e.message : String(e);
      return;
    }
    if (shouldRun && snap?.session_state === 'Running') {
      // Fire-and-forget: a failure is already on the snapshot's `error`, which
      // the tick surfaces.
      machine.runExport().catch(() => {});
      startProgressTick();
    }
  }

  // Repaint the Progress step from the machine while `runExport` runs — a
  // synchronous snapshot read, no RPC. Stops once the wizard leaves Progress
  // (Done, or a Cancel that unwinds it).
  function startProgressTick(): void {
    if (tick) return;
    tick = setInterval(() => {
      applySnapshot();
      if (snap?.step !== 'Progress') stopProgressTick();
    }, PROGRESS_TICK_MS);
  }

  function stopProgressTick(): void {
    if (tick) clearInterval(tick);
    tick = null;
  }

  // Cancel is destructive (the partial blob is unlinked), so it asks first: the
  // first click arms, the second confirms (mail-export.md § Wizard steps).
  function onCancel(): void {
    const verdict = refusal(gatedAnswer('Cancel'));
    if (verdict.refused) {
      if (verdict.reason) error = resolveLocalized(verdict.reason);
      return;
    }
    if (cancelArmTimer) clearTimeout(cancelArmTimer);
    cancelArmTimer = null;
    if (cancelArmed) {
      cancelArmed = false;
      dispatch('Cancel');
      return;
    }
    cancelArmed = true;
    cancelArmTimer = setTimeout(() => { cancelArmed = false; }, CANCEL_ARM_MS);
  }

  // The confirm step's summary (`mail-export.md` § Wizard steps step 3): the
  // counts line, with the shared estimate's bytes and time folded in when the
  // nest reports sizes. Every figure comes from `exportConfirmEstimate`.
  function confirmSummary(snap: ExportSnapshot, estimate: ExportConfirmEstimate): string {
    const summary = t.mail_export.confirm_summary_count_fmt({
      format: formatLabel(snap.format),
      mailboxes: String(snap.mailboxes.filter((m) => m.selected).length),
      messages: String(estimate.messages),
    });
    if (estimate.sealed_bytes === 0) return summary;
    return t.mail_export.confirm_summary_estimated_fmt({
      summary,
      bytes: byteSize(estimate.sealed_bytes),
      duration: durationSecs(estimate.secs),
    });
  }

  // The format→label comes from the shared Rust map
  // (`fauna_client_mail_settings::export_format_label`, WASM twin `exportFormatLabel`)
  // — the same source the native apps consume, single-sourced (priority #2).
  // `f` is the serde `ExportFormat` variant-name string the snapshot carries.
  function formatLabel(f: string): string {
    return resolveLocalized(exportFormatLabel(f));
  }

  // Elapsed time and time left, from the shared `transfer_timing`
  // (`mail-export.md` § Wizard steps steps 4–5) — never derived here. A running
  // session reads this device's clock; the snapshot repaint tick re-renders it.
  function timing(s: ExportSnapshot): TransferTiming {
    return transferTiming(
      s.started_at,
      s.last_progress_at,
      s.session_state === 'Running',
      s.exported_count + s.skipped_count + s.errored_count,
      s.total_count,
      Math.floor(Date.now() / 1000),
    );
  }

  function progressSummary(s: ExportSnapshot): string {
    const summary = t.mail_export.progress_summary_fmt({
      exported: String(s.exported_count),
      total: String(s.total_count),
      skipped: String(s.skipped_count),
      errored: String(s.errored_count),
    });
    const { elapsed_secs: elapsed, remaining_secs: remaining } = timing(s);
    if (elapsed == null) return summary;
    if (remaining == null) {
      return t.mail_export.progress_elapsed_fmt({ summary, elapsed: durationSecs(elapsed) });
    }
    return t.mail_export.progress_remaining_fmt({
      summary,
      elapsed: durationSecs(elapsed),
      remaining: durationSecs(remaining),
    });
  }

  // § Wizard steps step 5: "X messages exported, Y bytes, time elapsed". A
  // snapshot with no clock yet (not read from the nest) keeps the untimed form.
  function doneSummary(s: ExportSnapshot): string {
    const format = formatLabel(s.format);
    if (s.blob_bytes == null) return format;
    const bytes = String(s.blob_bytes);
    const took = timing(s).elapsed_secs;
    if (took == null) {
      return s.saved_archive_path
        ? t.mail_export.saved_summary_fmt({ format, bytes, path: s.saved_archive_path })
        : t.mail_export.done_summary_fmt({ format, bytes });
    }
    const exported = String(s.exported_count);
    const elapsed = durationSecs(took);
    return s.saved_archive_path
      ? t.mail_export.saved_summary_timed_fmt({ exported, format, bytes, elapsed, path: s.saved_archive_path })
      : t.mail_export.done_summary_timed_fmt({ exported, format, bytes, elapsed });
  }

  // Format picker (step 1): a select bound to the snapshot's current format.
  function onSelectFormat(e: Event): void {
    const format = (e.currentTarget as HTMLSelectElement).value;
    dispatch({ SelectFormat: { format } });
  }
</script>

<section class="section">
  <h2>{t.mail_export.title}</h2>
  <p class="muted small">{t.mail_export.description}</p>

  {#if snap}
    <!-- Step 1 — Format. -->
    {#if snap.step === 'Format'}
      <div class="step">
        <h3 class="muted small">{t.mail_export.format_title}</h3>
        <select class="input" data-testid={IDS.MAIL_EXPORT_FORMAT_PICKER} value={snap.format} onchange={onSelectFormat} disabled={busy}>
          <option value="Mbox">{t.mail_export.format_mbox}</option>
          <option value="MaildirPlus">{t.mail_export.format_maildir}</option>
          <option value="EmlZip">{t.mail_export.format_eml}</option>
        </select>
        <div class="nav">
          <button class="btn primary" data-testid={IDS.WIZARD_NEXT_BUTTON} onclick={() => dispatch('Next')} disabled={busy}>{t.mail_export.next}</button>
        </div>
      </div>
    {/if}

    <!-- Step 2 — Scope (which mailboxes + date range + options). -->
    {#if snap.step === 'Scope'}
      <div class="step">
        <h3 class="muted small">{t.mail_export.scope_title}</h3>
        <span class="muted small">{t.mail_export.scope_mailboxes_label}</span>
        <div class="mailboxes" data-testid={IDS.MAIL_EXPORT_SCOPE_MAILBOXES}>
          {#if snap.mailboxes.length === 0}
            <p class="muted small">{t.mail_export.scope_mailboxes_empty}</p>
          {/if}
          {#each snap.mailboxes as mb (mb.name)}
            <label
              class="mailbox"
              data-testid={IDS.MAIL_EXPORT_SCOPE_MAILBOX_ITEM}
              data-state={mb.selected ? 'on' : 'off'}
            >
              <input
                type="checkbox"
                checked={mb.selected}
                disabled={busy}
                onchange={() => dispatch({ ToggleMailbox: { mailbox: mb.name } })}
              />
              <span>{mb.name}</span>
            </label>
          {/each}
        </div>
        <input
          class="input"
          data-testid={IDS.MAIL_EXPORT_SCOPE_DATE_FROM}
          placeholder={t.mail_export.scope_date_from_placeholder}
          value={snap.date_from}
          oninput={(e) => dispatch({ SetDateFrom: { value: (e.currentTarget as HTMLInputElement).value } })}
        />
        <input
          class="input"
          data-testid={IDS.MAIL_EXPORT_SCOPE_DATE_TO}
          placeholder={t.mail_export.scope_date_to_placeholder}
          value={snap.date_to}
          oninput={(e) => dispatch({ SetDateTo: { value: (e.currentTarget as HTMLInputElement).value } })}
        />
        <label class="opt">
          <input
            type="checkbox"
            data-testid={IDS.MAIL_EXPORT_SCOPE_STRIP_HEADERS_TOGGLE}
            data-state={snap.strip_headers ? 'on' : 'off'}
            checked={snap.strip_headers}
            disabled={busy}
            onchange={(e) => dispatch({ SetStripHeaders: { on: (e.currentTarget as HTMLInputElement).checked } })}
          />
          <span class="opt-text">
            <span>{t.mail_export.scope_strip_headers_label}</span>
            <span class="muted small">{t.mail_export.scope_strip_headers_subtitle}</span>
          </span>
        </label>
        <div class="nav">
          <button class="btn" data-testid={IDS.WIZARD_BACK_BUTTON} onclick={() => dispatch('Back')} disabled={busy}>{t.mail_export.back}</button>
          <button
            class="btn primary"
            data-testid={IDS.WIZARD_NEXT_BUTTON}
            onclick={() => dispatch('Next')}
            disabled={busy || scopeNextPaint.disabled}
            title={scopeNextPaint.reason ? resolveLocalized(scopeNextPaint.reason) : undefined}
          >{t.mail_export.next}</button>
        </div>
        {#if scopeNextPaint.reason}
          <p class="muted small">{resolveLocalized(scopeNextPaint.reason)}</p>
        {/if}
      </div>
    {/if}

    <!-- Step 3 — Confirm + Start. -->
    {#if snap.step === 'Confirm'}
      {@const estimate = exportConfirmEstimate(snap.mailboxes)}
      <div class="step">
        <h3 class="muted small">{t.mail_export.confirm_title}</h3>
        <p class="summary" data-testid={IDS.MAIL_EXPORT_CONFIRM_SUMMARY}>
          {confirmSummary(snap, estimate)}
        </p>
        {#if estimate.messages > 0 && estimate.sealed_bytes === 0}
          <p class="muted small">{t.mail_export.confirm_estimate_unavailable}</p>
        {/if}
        <div class="nav">
          <button class="btn" data-testid={IDS.WIZARD_BACK_BUTTON} onclick={() => dispatch('Back')} disabled={busy}>{t.mail_export.back}</button>
          <button
            class="btn primary"
            data-testid={IDS.MAIL_EXPORT_START_BUTTON}
            onclick={() => dispatch('Start')}
            disabled={busy || startPaint.disabled}
            title={startPaint.reason ? resolveLocalized(startPaint.reason) : undefined}
          >
            {t.mail_export.start_button}
          </button>
        </div>
        {#if startPaint.reason}
          <p class="muted small">{resolveLocalized(startPaint.reason)}</p>
        {/if}
      </div>
    {/if}

    <!-- Step 4 — Progress (running / paused / errored). -->
    {#if snap.step === 'Progress'}
      <div class="step">
        <h3 class="muted small">{t.mail_export.progress_title}</h3>
        <p class="summary" data-testid={IDS.MAIL_EXPORT_PROGRESS_SUMMARY}>
          {progressSummary(snap)}
        </p>
        <progress data-testid={IDS.MAIL_EXPORT_PROGRESS_BAR} value={snap.exported_count} max={snap.total_count || 1}></progress>
        <div class="progress-list" data-testid={IDS.MAIL_EXPORT_MAILBOX_PROGRESS_LIST}>
          {#each snap.mailbox_progress as mp (mp.name)}
            <div class="progress-item" data-testid={IDS.MAIL_EXPORT_MAILBOX_PROGRESS_LIST_ITEM}>
              <span data-testid={IDS.MAIL_EXPORT_MAILBOX_PROGRESS_LIST_ITEM_NAME}>{mp.name}</span>
              <span class="muted small" data-testid={IDS.MAIL_EXPORT_MAILBOX_PROGRESS_LIST_ITEM_PROGRESS}>{mp.exported}/{mp.total}</span>
            </div>
          {/each}
        </div>
        {#if snap.error_log.length > 0}
          <div class="error-log" data-testid={IDS.MAIL_EXPORT_ERROR_LOG}>
            {#each snap.error_log as line}<p class="muted small">{line}</p>{/each}
          </div>
        {/if}
        <div class="nav">
          {#if !runPaint.shown}
            <!-- A failed export is a record: Dismiss is its one control. -->
            <button class="btn danger" data-testid={IDS.MAIL_EXPORT_DISCARD_BUTTON} onclick={() => dispatch('Discard')} disabled={busy}>{t.mail_export.dismiss_failed_button}</button>
          {:else}
            <button class="btn" data-testid={IDS.MAIL_EXPORT_PAUSE_BUTTON} disabled={runPaint.disabled} onclick={() => dispatch('Pause')}>{t.mail_export.pause_button}</button>
            <button class="btn" data-testid={IDS.MAIL_EXPORT_RESUME_BUTTON} disabled={runPaint.disabled} onclick={() => dispatch('Resume')}>{t.mail_export.resume_button}</button>
            <button class="btn danger" class:armed={cancelArmed} data-testid={IDS.MAIL_EXPORT_CANCEL_BUTTON} disabled={runPaint.disabled} onclick={onCancel}>
              {cancelArmed ? t.common.confirm_q : t.mail_export.cancel_button}
            </button>
          {/if}
        </div>
      </div>
    {/if}

    <!-- Step 5 — Done (download + discard). -->
    {#if snap.step === 'Done'}
      <div class="step">
        <h3 class="muted small">{t.mail_export.done_title}</h3>
        <p class="summary" data-testid={IDS.MAIL_EXPORT_DONE_SUMMARY}>
          {doneSummary(snap)}
        </p>
        <button
          class="btn primary"
          data-testid={IDS.MAIL_EXPORT_DOWNLOAD_BUTTON}
          onclick={() => dispatch('Download')}
          disabled={busy || !snap.download_url || downloadPaint.disabled}
          title={downloadPaint.reason ? resolveLocalized(downloadPaint.reason) : undefined}
        >{t.mail_export.download_button}</button>
        <span class="muted small mono" data-testid={IDS.MAIL_EXPORT_DOWNLOAD_URL}>{snap.download_url}</span>
        <div class="nav">
          <button class="btn danger" data-testid={IDS.MAIL_EXPORT_DISCARD_BUTTON} onclick={() => dispatch('Discard')} disabled={busy}>{t.mail_export.discard_button}</button>
        </div>
      </div>
    {/if}
  {/if}
</section>

<style>
  .section { margin-bottom: 2rem; }
  .section h2 { margin-bottom: 0.5rem; font-size: 1.125rem; }
  .section h3 { margin: 0.5rem 0 0.25rem; font-size: 0.9rem; }
  .muted { color: var(--text-muted); }
  .small { font-size: 0.8rem; }
  .mono { font-family: monospace; word-break: break-all; }
  .step { display: flex; flex-direction: column; gap: 0.5rem; max-width: 32rem; margin-top: 0.5rem; }
  .nav { display: flex; gap: 0.5rem; margin-top: 0.5rem; }
  .mailboxes { display: flex; flex-direction: column; gap: 0.25rem; }
  .mailbox, .opt { display: flex; align-items: flex-start; gap: 0.5rem; }
  .opt-text { display: flex; flex-direction: column; gap: 0.125rem; }
  .summary { font-size: 0.9rem; }
  .progress-list { display: flex; flex-direction: column; gap: 0.25rem; margin-top: 0.25rem; }
  .progress-item { display: flex; justify-content: space-between; gap: 0.5rem; }
  .error-log { display: flex; flex-direction: column; gap: 0.125rem; }
  .input {
    padding: 0.5rem; border: 1px solid var(--border); border-radius: 6px;
    background: var(--bg); color: var(--text); font-size: 0.875rem;
  }
  .btn {
    padding: 0.5rem 1rem; border: 1px solid var(--border); border-radius: 6px;
    background: var(--bg-surface); color: var(--text); cursor: pointer;
    font-size: 0.875rem; text-decoration: none; display: inline-block;
  }
  .btn:hover { background: var(--bg-hover); }
  .btn:disabled { opacity: 0.5; cursor: not-allowed; pointer-events: none; }
  .btn.primary { background: var(--accent); color: #fff; border-color: var(--accent); }
  .btn.danger { border-color: var(--danger); color: var(--danger); }
  .btn.danger.armed { background: var(--danger); color: #fff; }
  progress { width: 100%; }
</style>
