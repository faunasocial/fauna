<script lang="ts">
  // User-settings "Import mailbox" section: a person pulls their existing mail
  // off a foreign IMAP server (Gmail / Outlook / iCloud / generic) into their
  // Fauna mailbox over a five-screen wizard — source → scope → confirm →
  // progress → done. A dumb renderer of the shared `MailImportMachine`
  // (`libs/fauna-client-mail-settings`, WASM twin `WasmMailImportMachine`):
  // build over the singleton WS-RPC client → hydrate() → render snapshot() →
  // dispatch(action) → re-render. No import logic in the SPA (priority #2).
  // Lifts the tui lead shape (apps/fauna-tui/src/settings/mail_import.rs) and
  // its linux twin (apps/fauna-linux/src/settings/mail_import.rs). Reuses the
  // settings page's single `error-message` via the bindable `error`. Behavior +
  // IDs: docs/goal/behavior/mailbox-migration.md, ui.yaml § mail-import /
  // mail-import-mailbox-progress-list.
  //
  // ── The one thing web does differently, and it is NOT a shortcut ───────────
  //
  // This page ships a REDUCED slice, and the reduction is in the wizard's first
  // step. `MailImportNest` is real on web (`MailImportClient<WsRpcClient>`,
  // wasm-clean), so hydrate, the session read, and Pause/Resume/Cancel on an
  // already-open session all work against the nest for real. `ImportSourceNest`
  // is the stub: the web IMAP transport (sans-io `rustls` over the relay) is
  // unbuilt and the relay host is undeployed, so `Connect` — which dials the
  // FOREIGN server — returns the honest `Rejected` rejection
  // (mailbox-migration.md § Implementation status today names this as the last
  // unbuilt leg of the whole feature).
  //
  // So the Source step is painted, actuable, and tells the truth when clicked:
  // the ui.yaml element scope is the contract and a control that silently
  // vanished would be a worse lie than one that explains itself. `notice`
  // carries that explanation ABOVE the step rather than only on the rejection,
  // so nobody types a real mailbox password into a form that cannot use it.
  // When the transport lands, delete `SOURCE_UNAVAILABLE` and this comment —
  // nothing else about this page has to change.
  //
  // The fetch-drive loop (`run_import`) is not spawned here for the same
  // reason: it reads the source. tui and linux spawn it after a successful
  // Start; web cannot, and pretending otherwise would fake progress.
  import { identity, reconnectTick } from '#lib/store';
  import { mailImportMachine, onPushEvent, staleSurfacesForPushKind } from '#lib/rpc';
  import {
    ensureWasm,
    importSelectedTotals,
    importSourceKindLabel,
    importSourceKinds,
    importTlsModeLabel,
    mailImportConnectActions,
    transferTiming,
    mailUsableUnbuilt,
    type TransferTiming,
  } from '#lib/wasm';
  import { blockedReason, importSourceKindsOffered, paintAnswer, refusal } from '#lib/mail-affordances';
  import type { Possibility } from '#lib/possibility';
  import { byteSize, durationSecs } from '#lib/value-format';
  import { confirmSummaryText } from '#lib/mail-import-confirm';
  import { resolveLocalized } from '#lib/i18n/localized';
  import { onDestroy, onMount } from 'svelte';
  import { nextSourceDrafts } from '#lib/mail-import-controls';
  import { t } from '#lib/i18n/strings';
  import type { WasmMailImportMachine } from '../../../static/fauna_wasm.js';
  import { IDS } from '#lib/generated/uiIds';

  // The parent settings page owns the single error surface; import dispatch
  // errors flow into it (the same surface the other mail-settings sections use).
  let { error = $bindable('') } = $props();

  // Shapes mirror the shared `MailImportSnapshot` serde JSON (snake_case across
  // the serde_wasm_bindgen boundary; the step/kind enums serialize as their
  // PascalCase variant-name string).
  interface SourceMailboxOption {
    name: string;
    selected: boolean;
    message_count: number;
    byte_total?: number | null;
  }
  interface ImportSnapshot {
    step: string; // "Source" | "Scope" | "Confirm" | "Progress" | "Done"
    source_kind: string; // "Gmail" | "Outlook" | "ICloud" | "Generic"
    host: string;
    port: number;
    tls_mode: string; // "Implicit" | "StartTls"
    username: string;
    mailboxes: SourceMailboxOption[];
    date_from: string;
    max_size_bytes: number;
    session_state: string | null; // "Running" | "Paused" | "Errored" | "Completed" | "Cancelled"
    imported_count: number;
    skipped_count: number;
    errored_count: number;
    total_count: number;
    started_at: number; // the session's epoch seconds; 0 before a session exists
    last_progress_at: number;
    error_log: string[];
    // The shared machine's remembered-source / rebuilt-mailbox / opt-out reads.
    source_remembered: boolean;
    rebuilt_mailboxes: string[];
    import_duplicates: boolean;
    status: string; // "Idle" | "Loading" | "Working"
    error: string | null;
  }

  // The field's unit is MB; the action takes bytes. The machine owns the
  // default (§ Wizard steps step 3) — the field seeds from the snapshot's
  // `max_size_bytes`, never from a literal here.
  const MB = 1024 * 1024;

  let machine = $state<WasmMailImportMachine | null>(null);
  // Cancel's two-click arm: page state the snapshot re-read never touches, so a
  // repaint cannot disarm a Cancel just armed (MailExportSection's shape).
  const CANCEL_ARM_MS = 4000;
  let cancelArmed = $state(false);
  let cancelArmTimer: ReturnType<typeof setTimeout> | null = null;
  let unsubPush: (() => void) | null = null;
  let unsubReconnect: (() => void) | null = null;
  onDestroy(() => {
    unsubPush?.();
    unsubReconnect?.();
    if (cancelArmTimer) clearTimeout(cancelArmTimer);
  });

  // Cancel aborts the import, so it asks first: the first click arms, the
  // second confirms (mailbox-migration.md § Wizard steps).
  function onCancel(): void {
    if (cancelArmTimer) clearTimeout(cancelArmTimer);
    cancelArmTimer = null;
    if (machine && refuseUnless(controlAnswer('runControlPossibility'))) return;
    if (cancelArmed) {
      cancelArmed = false;
      dispatch('Cancel');
      return;
    }
    cancelArmed = true;
    cancelArmTimer = setTimeout(() => { cancelArmed = false; }, CANCEL_ARM_MS);
  }
  let snap = $state<ImportSnapshot | null>(null);
  // Review skipped reveals the run's skip log below the Done card: a page-local
  // view toggle (the snapshot already carries the log), cleared whenever the
  // wizard is off Done so a fresh visit hides it — tui's `show_skipped` shape.
  let showSkipped = $state(false);
  $effect(() => {
    if (snap?.step !== 'Done') showSkipped = false;
  });

  // Page-local draft buffers, exactly as tui and linux hold them: every Source
  // and Scope text field is a client-only value the machine would otherwise
  // take one dispatch per keystroke for, and the whole form commits as ONE
  // ordered multi-action dispatch at Connect / Next. (`password` is deliberately
  // never read back out of the snapshot — § Credential handling keeps it in
  // client memory only, and the machine clears it the moment Connect succeeds.)
  let hostInput = $state('');
  let portInput = $state('');
  let usernameInput = $state('');
  let passwordInput = $state('');
  let dateFromInput = $state('');
  let maxSizeInput = $state('');

  const busy = $derived(snap?.status === 'Working');
  // Which Source fields this provider asks for — the per-provider table in
  // mailbox-migration.md § Wizard steps step 1, as transcribed by the tui lead
  // app. Gmail/iCloud take an app password; Outlook takes OAuth *or* the IMAP
  // fallback; Generic takes the IMAP fields alone.
  const appPasswordKind = $derived(snap?.source_kind === 'Gmail' || snap?.source_kind === 'ICloud');
  const imapFieldsKind = $derived(snap?.source_kind === 'Outlook' || snap?.source_kind === 'Generic');

  // The Outlook source's shared answer — `MailImportSnapshot::
  // outlook_source_possibility` over the machine's LIVE snapshot
  // (`mailbox-migration.md`; `mail-settings.md` § Errors & edge cases, *The
  // in-page predicates*; `ui/README.md` § Offer only what is possible, rule 2).
  // Web has no Microsoft sign-in transport until the relay lands, so the answer
  // is absent here: Outlook leaves the source picker and no sign-in button is
  // painted — nothing on this app could make it work. `snap` is read so the
  // answer re-reads on every snapshot.
  const outlookAnswer = $derived.by(() =>
    snap && machine ? (machine.outlookSourcePossibility() as Possibility) : null,
  );
  const outlookPaint = $derived(paintAnswer(outlookAnswer));

  // Next off Scope and the Start, from the machine's own answers (zero
  // mailboxes, a malformed since date — `mailbox-migration.md` § Wizard
  // steps): Next over the typed since-date draft, which only Next commits.
  // Each press asks the same answer again (`refuseUnless`).
  function scopeNextAnswer(): Possibility | null {
    return snap && machine ? (machine.nextPossibility(dateFromInput) as Possibility) : null;
  }
  // Reads `snap` and `dateFromInput`, so it repaints on either.
  const scopeNextPaint = $derived.by(() => paintAnswer(scopeNextAnswer()));
  const startPaint = $derived(paintAnswer(snap && machine ? (machine.startPossibility() as Possibility) : null));

  // The progress and source controls paint from the shared snapshot answers
  // (`MailImportSnapshot::run_control_possibility`, `dismiss_possibility`,
  // `restart_possibility`, `forget_source_possibility`), read over the
  // machine's LIVE snapshot (`snap` is read so each repaints on every
  // snapshot); each press asks the same answer again (`pressControl`). A failed
  // import is a record: the run controls and Restart are absent and Dismiss is
  // its one control — all of it the answers', nothing derived here.
  // `mail-import-quota-skip-rest-button` (`skip_rest_possibility`) is not
  // painted on web: its run never starts here, so no run is ever paused on a
  // full mailbox.
  type ControlAsk = 'runControlPossibility' | 'dismissPossibility' | 'restartPossibility' | 'forgetSourcePossibility';
  function controlAnswer(ask: ControlAsk): Possibility | null {
    return snap && machine ? (machine[ask]() as Possibility) : null;
  }
  const runPaint = $derived(paintAnswer(controlAnswer('runControlPossibility')));
  const dismissPaint = $derived(paintAnswer(controlAnswer('dismissPossibility')));
  const restartPaint = $derived(paintAnswer(controlAnswer('restartPossibility')));
  const forgetPaint = $derived(paintAnswer(controlAnswer('forgetSourcePossibility')));
  function pressControl(ask: ControlAsk, action: unknown): void {
    if (machine && refuseUnless(controlAnswer(ask))) return;
    void dispatch(action);
  }

  /** Rule 6 at the press: `true` (refused, its reason on `error-message`)
   *  unless `answer` is possible. With no machine the caller goes on to
   *  `dispatch`, whose unbuilt refusal says why (rule 7). */
  function refuseUnless(answer: Possibility | null): boolean {
    const verdict = refusal(answer);
    if (!verdict.refused) return false;
    if (verdict.reason) error = resolveLocalized(verdict.reason);
    return true;
  }
  // The picker's kinds are the shared `SOURCE_KINDS` over wasm (read once a
  // snapshot exists, i.e. once wasm is loaded — the picker paints only then).
  const sourceKinds = $derived(importSourceKindsOffered(snap ? importSourceKinds() : [], outlookAnswer));

  // The source the account remembers (`mailbox-migration.md` § Credential
  // handling): the machine prefilled the Source step, so this visit's drafts
  // fill from it once — never over what the user typed — and empty when a
  // Forget lands (tui: `settings::apply_mail_import_snapshot`).
  let draftsSeeded = false;
  let wasRemembered = false;

  function applySnapshot(): void {
    if (!machine) return;
    const next = machine.snapshot() as unknown as ImportSnapshot;
    if (next.step === 'Source') {
      const drafts = nextSourceDrafts(next, usernameInput === '', draftsSeeded, wasRemembered);
      if (drafts) {
        hostInput = drafts.host;
        portInput = drafts.port;
        usernameInput = drafts.username;
        if (drafts.clearPassword) passwordInput = '';
        draftsSeeded = drafts.seeded;
      }
    }
    // Scope step: the starting max size is the machine's own value, written
    // only into an empty field so a Back shows what Next last committed
    // (apple's `syncDraftsFromSnapshot` shape).
    if (next.step === 'Scope' && maxSizeInput === '') {
      maxSizeInput = String(Math.floor(next.max_size_bytes / MB));
    }
    wasRemembered = next.source_remembered;
    snap = next;
    if (snap?.error) error = snap.error;
  }

  // The import open here follows a failure, completion or dismissal on another
  // device (`StaleSurfaces::mail_import`, `mailbox-migration.md` § A failed
  // import is a record the wizard shows until the user moves on): the push
  // re-runs the machine's own hydrate, which ignores the nudge while this
  // device holds a run. A reconnect re-reads too: a push sent while the socket
  // was down is never replayed.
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
      machine = await mailImportMachine(id.secretHex);
      await machine.hydrate();
      applySnapshot();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
    unsubPush = onPushEvent((kind) => {
      if (staleSurfacesForPushKind(kind).mail_import) void rehydrate();
    });
    // `reconnectTick` fires once on subscribe — skip that seed value.
    let firstTick = true;
    unsubReconnect = reconnectTick.subscribe(() => {
      if (firstTick) { firstTick = false; return; }
      void rehydrate();
    });
  });

  // Dispatch `actions` IN ORDER, awaiting each before the single re-read, so a
  // Scope→Confirm advance can never observe a half-committed scope (the tui
  // `MailImportDispatch` rule).
  async function dispatch(...actions: unknown[]): Promise<void> {
    if (!machine) {
      // Rule 7: a gesture whose machine is missing refuses with the shared
      // unbuilt reason on the page's `error-message`, never silently.
      error = resolveLocalized(blockedReason(mailUsableUnbuilt()));
      return;
    }
    try {
      for (const action of actions) await machine.dispatch(action);
      applySnapshot();
    } catch (e) {
      applySnapshot();
      if (!error) error = e instanceof Error ? e.message : String(e);
    }
  }

  // Step 1: re-seed the Source-step host/port drafts from the snapshot the
  // kind-change dispatch just wrote — tui/linux/apple's `syncDraftsFromSnapshot`
  // shape. Nothing did this here before, so picking Outlook left the host
  // field empty and `connect()` sent it verbatim. Unconditional,
  // matching the other apps: a Generic pick after Gmail paints
  // `imap.gmail.com` (no `Generic` preset to overwrite it with) rather than
  // blanking the field.
  async function selectSourceKind(kind: string): Promise<void> {
    await dispatch({ SelectSourceKind: { kind } });
    if (snap) {
      hostInput = snap.host;
      portInput = String(snap.port);
    }
  }

  // Step 1→2: commit whichever Source fields this provider actually shows, then
  // Connect — one op, now built by `fauna_client_mail_settings::connect_actions`
  // (tui's and linux's shared builder) instead of a hand-rolled mirror: the
  // kind-gate on host/port and the port-parse both move into the one shared fn.
  function connect(): void {
    if (!snap) return;
    void dispatch(
      ...mailImportConnectActions(snap.source_kind, hostInput, portInput, usernameInput, passwordInput),
    );
  }

  // Step 2→3: commit both Scope drafts, then advance. An unparseable max-size
  // buffer falls back to the machine's own default rather than sending a
  // stale/zero value (tui's `scope_next_actions`).
  function scopeNext(): void {
    if (machine && refuseUnless(scopeNextAnswer())) return;
    const mb = Number.parseInt(maxSizeInput.trim(), 10);
    const bytes = Number.isInteger(mb) && mb > 0 ? mb * MB : (snap?.max_size_bytes ?? MB);
    void dispatch(
      { SetDateFrom: { value: dateFromInput.trim() } },
      { SetMaxSizeBytes: { value: bytes } },
      'Next',
    );
  }

  // The two picker vocabularies come from the shared Rust maps over wasm — the
  // same source every other app consumes, single-sourced (priority #2). `k`/`m`
  // are the serde variant-name strings the snapshot carries.
  function sourceLabel(k: string): string {
    return resolveLocalized(importSourceKindLabel(k));
  }
  function tlsLabel(m: string): string {
    return resolveLocalized(importTlsModeLabel(m));
  }

  function confirmSummary(s: ImportSnapshot): string {
    return confirmSummaryText(
      sourceLabel(s.source_kind),
      importSelectedTotals(s),
      {
        plain: t.mail_import.confirm_summary_fmt,
        sized: t.mail_import.confirm_summary_sized_fmt,
      },
      byteSize,
    );
  }

  // Elapsed time and time left, from the shared `transfer_timing`
  // (`mailbox-migration.md` § Wizard steps steps 5–6) — never derived here. A
  // running session reads this device's clock; the snapshot repaint re-renders it.
  function timing(s: ImportSnapshot): TransferTiming {
    return transferTiming(
      s.started_at,
      s.last_progress_at,
      s.session_state === 'Running',
      s.imported_count + s.skipped_count + s.errored_count,
      s.total_count,
      Math.floor(Date.now() / 1000),
    );
  }

  function progressSummary(s: ImportSnapshot): string {
    const summary = t.mail_import.progress_summary_fmt({
      imported: String(s.imported_count),
      total: String(s.total_count),
      skipped: String(s.skipped_count),
      errored: String(s.errored_count),
    });
    const { elapsed_secs: elapsed, remaining_secs: remaining } = timing(s);
    if (elapsed == null) return summary;
    if (remaining == null) {
      return t.mail_import.progress_elapsed_fmt({ summary, elapsed: durationSecs(elapsed) });
    }
    return t.mail_import.progress_remaining_fmt({
      summary,
      elapsed: durationSecs(elapsed),
      remaining: durationSecs(remaining),
    });
  }

  // § Wizard steps step 6: the counts and the time elapsed; a snapshot with no
  // clock yet keeps the untimed form.
  function doneSummary(s: ImportSnapshot): string {
    const counts = {
      imported: String(s.imported_count),
      skipped: String(s.skipped_count),
      errored: String(s.errored_count),
    };
    const took = timing(s).elapsed_secs;
    return took == null
      ? t.mail_import.done_summary_fmt(counts)
      : t.mail_import.done_summary_timed_fmt({ ...counts, elapsed: durationSecs(took) });
  }
</script>

<section class="section">
  <h2>{t.mail_import.title}</h2>
  <p class="muted small">{t.mail_import.description}</p>

  {#if snap}
    <!-- Step 1 — Source (provider + credentials). -->
    {#if snap.step === 'Source'}
      <div class="step">
        <h3 class="muted small">{t.mail_import.source_title}</h3>
        <!-- Said BEFORE the fields, not after the click: nobody should type a
             real mailbox password into a form that cannot use it yet. -->
        <p class="notice small">{t.mail_import.source_unavailable}</p>
        <select
          class="input"
          data-testid={IDS.MAIL_IMPORT_SOURCE_PICKER}
          value={snap.source_kind}
          onchange={(e) => selectSourceKind((e.currentTarget as HTMLSelectElement).value)}
          disabled={busy}
        >
          <!-- Outlook is offered only where its shared answer is not absent. -->
          {#each sourceKinds as k (k)}
            <option value={k}>{sourceLabel(k)}</option>
          {/each}
        </select>

        <!-- Painted for every provider kind — nothing in ui.yaml scopes
             `source-username` to a subset the way the other four are annotated. -->
        <input
          class="input"
          data-testid={IDS.MAIL_IMPORT_SOURCE_USERNAME}
          placeholder={t.mail_import.source_username_placeholder}
          bind:value={usernameInput}
          disabled={busy}
        />

        {#if appPasswordKind}
          <input
            class="input"
            type="password"
            data-testid={IDS.MAIL_IMPORT_SOURCE_APP_PASSWORD}
            placeholder={t.mail_import.source_app_password_label}
            bind:value={passwordInput}
            disabled={busy}
          />
          <p class="muted small">
            {snap.source_kind === 'Gmail'
              ? t.mail_import.source_app_password_help_gmail
              : t.mail_import.source_app_password_help_icloud}
          </p>
        {/if}

        {#if snap.source_kind === 'Outlook' && outlookPaint.shown}
          <!-- Painted from the shared Outlook answer (absent on web: no
               Microsoft sign-in transport yet, so never painted here). Web has
               no sign-in handler, so even a shown button stays disabled; its
               blocked reason rides the title. The IMAP fallback below is the
               real path for an Outlook account. -->
          <button
            class="btn"
            data-testid={IDS.MAIL_IMPORT_SOURCE_OAUTH_BUTTON}
            disabled
            title={outlookPaint.reason ? resolveLocalized(outlookPaint.reason) : undefined}
          >
            {t.mail_import.source_oauth_button}
          </button>
        {/if}

        {#if imapFieldsKind}
          <input
            class="input"
            data-testid={IDS.MAIL_IMPORT_SOURCE_HOST}
            placeholder={t.mail_import.source_host_placeholder}
            bind:value={hostInput}
            disabled={busy}
          />
          <input
            class="input"
            data-testid={IDS.MAIL_IMPORT_SOURCE_PORT}
            placeholder={t.mail_import.source_port_placeholder}
            bind:value={portInput}
            disabled={busy}
          />
          <select
            class="input"
            data-testid={IDS.MAIL_IMPORT_SOURCE_TLS_MODE}
            value={snap.tls_mode}
            onchange={(e) => dispatch({ SetTlsMode: { mode: (e.currentTarget as HTMLSelectElement).value } })}
            disabled={busy}
          >
            <option value="Implicit">{tlsLabel('Implicit')}</option>
            <option value="StartTls">{tlsLabel('StartTls')}</option>
          </select>
          <input
            class="input"
            type="password"
            data-testid={IDS.MAIL_IMPORT_SOURCE_PASSWORD}
            placeholder={t.mail_import.source_password_placeholder}
            bind:value={passwordInput}
            disabled={busy}
          />
        {/if}

        {#if forgetPaint.shown}
          <!-- Painted for every provider while the account remembers a source. -->
          <button class="btn" data-testid={IDS.MAIL_IMPORT_SOURCE_FORGET_BUTTON} onclick={() => pressControl('forgetSourcePossibility', 'ForgetSource')} disabled={busy || forgetPaint.disabled}>
            {t.mail_import.source_forget_button}
          </button>
        {/if}

        <div class="nav">
          <button class="btn primary" data-testid={IDS.MAIL_IMPORT_CONNECT_BUTTON} onclick={connect} disabled={busy}>
            {t.mail_import.connect_button}
          </button>
        </div>
      </div>
    {/if}

    <!-- Step 2 — Scope (which mailboxes, since when, how big). -->
    {#if snap.step === 'Scope'}
      <div class="step">
        <h3 class="muted small">{t.mail_import.scope_title}</h3>
        <span class="muted small">{t.mail_import.scope_mailboxes_label}</span>
        <div class="mailboxes" data-testid={IDS.MAIL_IMPORT_SCOPE_MAILBOXES}>
          {#if snap.mailboxes.length === 0}
            <p class="muted small">{t.mail_import.scope_mailboxes_empty}</p>
          {/if}
          {#each snap.mailboxes as mb (mb.name)}
            <label class="mailbox">
              <input
                type="checkbox"
                data-testid={IDS.MAIL_IMPORT_SCOPE_MAILBOX_ITEM}
                data-state={mb.selected ? 'on' : 'off'}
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
          data-testid={IDS.MAIL_IMPORT_SCOPE_DATE_FROM}
          placeholder={t.mail_import.scope_date_from_placeholder}
          bind:value={dateFromInput}
          disabled={busy}
        />
        <input
          class="input"
          data-testid={IDS.MAIL_IMPORT_SCOPE_MAX_SIZE}
          placeholder={t.mail_import.scope_max_size_label}
          bind:value={maxSizeInput}
          disabled={busy}
        />
        <!-- Informational only: no MailImportAction changes the mapping, and the
             goal doc names no control for it either (§ Wizard steps step 3). -->
        <p class="muted small" data-testid={IDS.MAIL_IMPORT_SCOPE_MAILBOX_MAPPING}>
          {t.mail_import.scope_mailbox_mapping_label}
        </p>
        <!-- The advanced opt-out; its label carries the double-storage warning
             itself — never painted without it. `data-state` reads the snapshot. -->
        <label class="mailbox">
          <input
            type="checkbox"
            data-testid={IDS.MAIL_IMPORT_SCOPE_IMPORT_DUPLICATES_TOGGLE}
            data-state={snap.import_duplicates ? 'on' : 'off'}
            checked={snap.import_duplicates}
            disabled={busy}
            onchange={() => dispatch({ SetImportDuplicates: { value: !snap?.import_duplicates } })}
          />
          <span>{t.mail_import.scope_import_duplicates_label}</span>
        </label>
        <div class="nav">
          <button class="btn" data-testid={IDS.WIZARD_BACK_BUTTON} onclick={() => dispatch('Back')} disabled={busy}>
            {t.mail_import.back}
          </button>
          <button
            class="btn primary"
            data-testid={IDS.WIZARD_NEXT_BUTTON}
            onclick={scopeNext}
            disabled={busy || scopeNextPaint.disabled}
            title={scopeNextPaint.reason ? resolveLocalized(scopeNextPaint.reason) : undefined}
          >
            {t.mail_import.next}
          </button>
        </div>
        {#if scopeNextPaint.reason}
          <p class="muted small">{resolveLocalized(scopeNextPaint.reason)}</p>
        {/if}
      </div>
    {/if}

    <!-- Step 3 — Confirm + the durable commit. -->
    {#if snap.step === 'Confirm'}
      <div class="step">
        <h3 class="muted small">{t.mail_import.confirm_title}</h3>
        <p class="summary" data-testid={IDS.MAIL_IMPORT_CONFIRM_SUMMARY}>{confirmSummary(snap)}</p>
        <div class="nav">
          <button class="btn" data-testid={IDS.WIZARD_BACK_BUTTON} onclick={() => dispatch('Back')} disabled={busy}>
            {t.mail_import.back}
          </button>
          <button
            class="btn primary"
            data-testid={IDS.MAIL_IMPORT_START_BUTTON}
            onclick={() => {
              if (machine && refuseUnless(machine.startPossibility() as Possibility)) return;
              void dispatch('Start');
            }}
            disabled={busy || startPaint.disabled}
            title={startPaint.reason ? resolveLocalized(startPaint.reason) : undefined}
          >
            {t.mail_import.start_button}
          </button>
        </div>
        {#if startPaint.reason}
          <p class="muted small">{resolveLocalized(startPaint.reason)}</p>
        {/if}
      </div>
    {/if}

    <!-- Step 4 — Progress (running / paused / errored / cancelled). -->
    {#if snap.step === 'Progress'}
      <div class="step">
        <h3 class="muted small">{t.mail_import.progress_title}</h3>
        <p class="summary" data-testid={IDS.MAIL_IMPORT_PROGRESS_SUMMARY}>
          {progressSummary(snap)}
        </p>
        <progress data-testid={IDS.MAIL_IMPORT_PROGRESS_BAR} value={snap.imported_count} max={snap.total_count || 1}></progress>
        <!-- The machine tracks only GLOBAL counts, not a per-mailbox breakdown
             (MailImportSnapshot has no mailbox_progress field the way export's
             does), so each row shows its PLANNED message count rather than a
             live per-mailbox fraction — the tui lead app's own
             accurate-to-what-exists simplification, inherited verbatim. -->
        <div class="progress-list" data-testid={IDS.MAIL_IMPORT_MAILBOX_PROGRESS_LIST}>
          {#each snap.mailboxes.filter((m) => m.selected) as mb (mb.name)}
            <div class="progress-item" data-testid={IDS.MAIL_IMPORT_MAILBOX_PROGRESS_LIST_ITEM}>
              <span data-testid={IDS.MAIL_IMPORT_MAILBOX_PROGRESS_LIST_ITEM_NAME}>{mb.name}</span>
              <span class="muted small" data-testid={IDS.MAIL_IMPORT_MAILBOX_PROGRESS_LIST_ITEM_PROGRESS}>
                {t.mail_import.progress_row_fmt({ count: String(mb.message_count) })}
              </span>
            </div>
          {/each}
        </div>
        <span class="muted small">{t.mail_import.error_log_title}</span>
        <div class="error-log" data-testid={IDS.MAIL_IMPORT_ERROR_LOG}>
          {#each snap.error_log as line}<p class="muted small">{line}</p>{/each}
        </div>
        <div class="nav">
          {#if dismissPaint.shown}
            <!-- A failed import is a record: Dismiss is its one control. -->
            <button class="btn danger" data-testid={IDS.MAIL_IMPORT_DISMISS_BUTTON} onclick={() => pressControl('dismissPossibility', 'Dismiss')} disabled={busy || dismissPaint.disabled}>{t.mail_import.dismiss_failed_button}</button>
          {/if}
          {#if runPaint.shown}
            <button class="btn" data-testid={IDS.MAIL_IMPORT_PAUSE_BUTTON} onclick={() => pressControl('runControlPossibility', 'Pause')} disabled={busy || runPaint.disabled}>
              {t.mail_import.pause_button}
            </button>
            <button class="btn" data-testid={IDS.MAIL_IMPORT_RESUME_BUTTON} onclick={() => pressControl('runControlPossibility', 'Resume')} disabled={busy || runPaint.disabled}>
              {t.mail_import.resume_button}
            </button>
          {/if}
          {#if restartPaint.shown}
            <button class="btn" data-testid={IDS.MAIL_IMPORT_RESTART_BUTTON} onclick={() => pressControl('restartPossibility', 'RestartRebuiltMailboxes')} disabled={busy || restartPaint.disabled}>
              {t.mail_import.restart_button}
            </button>
          {/if}
          {#if runPaint.shown}
            <button class="btn danger" class:armed={cancelArmed} data-testid={IDS.MAIL_IMPORT_CANCEL_BUTTON} onclick={onCancel} disabled={busy || runPaint.disabled}>
              {cancelArmed ? t.common.confirm_q : t.mail_import.cancel_button}
            </button>
          {/if}
        </div>
      </div>
    {/if}

    <!-- Step 5 — Done. -->
    {#if snap.step === 'Done'}
      <div class="step">
        <h3 class="muted small">{t.mail_import.done_title}</h3>
        <p class="summary" data-testid={IDS.MAIL_IMPORT_DONE_SUMMARY}>
          {doneSummary(snap)}
        </p>
        <!-- Neither button is backed by a MailImportAction. View imported goes
             to the mail surface; Review skipped toggles the skip log below. -->
        <div class="nav">
          <a class="btn primary" data-testid={IDS.MAIL_IMPORT_VIEW_IMPORTED_BUTTON} href="/conversations">
            {t.mail_import.view_imported_button}
          </a>
          <button class="btn" data-testid={IDS.MAIL_IMPORT_REVIEW_SKIPPED_BUTTON} onclick={() => { showSkipped = !showSkipped; }}>
            {t.mail_import.review_skipped_button}
          </button>
        </div>
        {#if showSkipped}
          <span class="muted small">{t.mail_import.error_log_title}</span>
          <div class="error-log" data-testid={IDS.MAIL_IMPORT_ERROR_LOG}>
            {#each snap.error_log as line}<p class="muted small">{line}</p>{/each}
          </div>
        {/if}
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
  .step { display: flex; flex-direction: column; gap: 0.5rem; max-width: 32rem; margin-top: 0.5rem; }
  .nav { display: flex; gap: 0.5rem; margin-top: 0.5rem; }
  .btn.danger.armed { background: var(--danger); color: #fff; }
  .mailboxes { display: flex; flex-direction: column; gap: 0.25rem; }
  .mailbox { display: flex; align-items: flex-start; gap: 0.5rem; }
  .summary { font-size: 0.9rem; }
  .notice {
    padding: 0.5rem 0.75rem; border: 1px solid var(--border); border-radius: 6px;
    background: var(--bg-surface); color: var(--text-muted);
  }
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
  progress { width: 100%; }
</style>
