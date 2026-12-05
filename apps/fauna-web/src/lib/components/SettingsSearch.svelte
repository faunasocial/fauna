<script lang="ts">
  // Settings search on the Status landing — the home of the long tail
  // (`docs/goal/ui/README.md` § Placement, cost and explanation, rule 9;
  // `settings.md` § Layout & flow item 0). The index and the match are shared
  // Rust (`fauna_client_settings_search`, through the wasm `settingsSearch`):
  // this component only paints the field and its results and turns a result
  // into a navigation. A result carries its target (nav slug + element id),
  // never a position, so a keystroke between paint and press cannot misdirect
  // it. The tui lead: `apps/fauna-tui/src/settings/search.rs`.
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { t } from '#lib/i18n/strings';
  import { IDS } from '#lib/generated/uiIds';
  import { ensureWasm, settingsSearch, type SettingsSearchHit } from '#lib/wasm';
  import { oweSettingsFocus } from '#lib/settings-search-focus';

  /** The nav slugs the Settings rail shows live (`offeredSettingsNavs`). */
  let { offeredNavs }: { offeredNavs: string[] } = $props();

  let query = $state('');
  let wasmReady = $state(false);
  onMount(() => {
    void ensureWasm().then(() => (wasmReady = true));
  });

  let blank = $derived(query.trim() === '');
  let hits: SettingsSearchHit[] = $derived(
    wasmReady && !blank ? settingsSearch(query, offeredNavs) : [],
  );

  async function open(hit: SettingsSearchHit): Promise<void> {
    query = '';
    await goto(hit.nav === 'status' ? '/app/settings' : `/app/settings/${hit.nav}`);
    if (hit.element) oweSettingsFocus(hit.element);
  }
</script>

<section class="settings-search">
  <input
    type="search"
    class="input"
    data-testid={IDS.SETTINGS_SEARCH_INPUT}
    aria-label={t.settings.search.label}
    placeholder={t.settings.search.label}
    bind:value={query}
  />
  {#if !blank && wasmReady}
    {#if hits.length === 0}
      <p class="muted" data-testid={IDS.SETTINGS_SEARCH_EMPTY}>{t.settings.search.empty}</p>
    {:else}
      <ul class="results">
        {#each hits as hit (`${hit.nav}/${hit.element ?? ''}`)}
          <li>
            <button
              class="result"
              data-testid={IDS.SETTINGS_SEARCH_RESULT}
              data-nav={hit.nav}
              data-target={hit.element ?? undefined}
              onclick={() => void open(hit)}
            >
              <span class="label">{hit.label}</span>
              {#if hit.element}<span class="page muted">{hit.pageTitle}</span>{/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<style>
  .settings-search {
    margin-bottom: 1rem;
  }
  .settings-search .input {
    width: 100%;
  }
  .results {
    list-style: none;
    margin: 0.5rem 0 0;
    padding: 0;
  }
  .result {
    display: flex;
    justify-content: space-between;
    gap: 1rem;
    width: 100%;
    padding: 0.5rem 0.75rem;
    background: none;
    border: none;
    color: var(--text);
    text-align: left;
    cursor: pointer;
  }
  .result:hover,
  .result:focus-visible {
    background: var(--bg-hover);
  }
  .result .page {
    font-size: 0.85em;
  }
</style>
