<!--
  The explain component (`docs/goal/ui/README.md` § Placement, cost and
  explanation, rule 8; ui.yaml `components.explain`), written once for web and
  the one way a page puts an element behind it. Its rules live in `#lib/explain`
  (pinned by `explain.test.ts`); this file paints them:

  - the page's own element, rendered by the `children` snippet, which gets the
    `describedBy` DOM id to set as its `aria-describedby` — the explanation is
    the element's accessible description, read with no extra gesture;
  - beside it an (i) button `<element-id>-explain`, opened by a press and, being
    a button, by keyboard focus + Enter or Space; never by hover;
  - while open, a panel holding `explain-text` and `explain-close`; the focus
    moves to `explain-close`, and Esc or `explain-close` closes it and hands the
    focus back to the control; a press outside closes it too.

  Only an element the node's ui.yaml `explain:` list names takes one:

    <Explained elementId={IDS.FEED_COMPOSE_BUTTON} explanation={t.feed.compose_explanation}>
      {#snippet children({ describedBy })}
        <button data-testid={IDS.FEED_COMPOSE_BUTTON} aria-describedby={describedBy}>…</button>
      {/snippet}
    </Explained>
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { tick } from 'svelte';
  import { IDS } from '#lib/generated/uiIds';
  import { t } from '#lib/i18n/strings';
  import {
    CLOSED_EXPLAIN,
    dismissExplain,
    closeExplain,
    explainControlId,
    explainKey,
    explanationDomId,
    toggleExplain,
    type ExplainState,
  } from '#lib/explain';

  let {
    elementId,
    explanation,
    children,
  }: {
    elementId: string;
    explanation: string;
    children: Snippet<[{ describedBy: string }]>;
  } = $props();

  let explain = $state<ExplainState>(CLOSED_EXPLAIN);
  let wrap: HTMLElement | undefined = $state();
  let control: HTMLButtonElement | undefined = $state();
  let closeButton: HTMLButtonElement | undefined = $state();

  const controlId = $derived(explainControlId(elementId));
  const describedBy = $derived(explanationDomId(elementId));
  const panelDomId = $derived(`${controlId}-panel`);

  /** Take the next state, then pay the focus it owes once the panel is (or is
   *  no longer) in the DOM. */
  async function settle(next: ExplainState) {
    explain = next;
    await tick();
    if (explain.owedFocus === 'control') control?.focus();
    else if (explain.owedFocus === 'panel') closeButton?.focus();
  }

  function onWindowKey(e: KeyboardEvent) {
    const next = explainKey(explain, e.key);
    if (!next) return;
    e.preventDefault();
    e.stopPropagation();
    void settle(next);
  }

  function onWindowPointer(e: PointerEvent) {
    if (!explain.open || !wrap || wrap.contains(e.target as Node)) return;
    void settle(dismissExplain(explain));
  }
</script>

<svelte:window onkeydown={onWindowKey} onpointerdown={onWindowPointer} />

<span class="explained" bind:this={wrap}>
  {@render children({ describedBy })}
  <span id={describedBy} hidden>{explanation}</span>
  <button
    type="button"
    class="explain-control"
    data-testid={controlId}
    aria-label={t.common.explain}
    aria-expanded={explain.open}
    aria-controls={panelDomId}
    bind:this={control}
    onclick={() => void settle(toggleExplain(explain))}
  >ⓘ</button>
  {#if explain.open}
    <div class="explain-panel" id={panelDomId} role="dialog" aria-label={t.common.explain}>
      <p class="explain-text" data-testid={IDS.EXPLAIN_TEXT}>{explanation}</p>
      <button
        type="button"
        class="btn-secondary"
        data-testid={IDS.EXPLAIN_CLOSE}
        bind:this={closeButton}
        onclick={() => void settle(closeExplain(explain))}
      >{t.common.close}</button>
    </div>
  {/if}
</span>

<style>
  .explained { position: relative; display: inline-flex; align-items: baseline; gap: 0.25rem; }
  .explain-control {
    background: none;
    border: none;
    padding: 0 0.15rem;
    cursor: pointer;
    color: var(--text-secondary, inherit);
    font-size: 0.9em;
    line-height: 1;
  }
  .explain-panel {
    position: absolute;
    top: 100%;
    left: 0;
    z-index: 20;
    margin-top: 0.25rem;
    max-width: 20rem;
    padding: 0.75rem;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.5rem;
    background: var(--bg-elevated, var(--bg, #fff));
    border: 1px solid var(--border, #ccc);
    border-radius: 6px;
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.15);
  }
  .explain-text { margin: 0; white-space: normal; }
</style>
