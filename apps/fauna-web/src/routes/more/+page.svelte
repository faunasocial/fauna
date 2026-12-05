<script lang="ts">
  // The More hub (`docs/goal/ui/README.md` § Navigation model → *Navigation
  // shape per class*; ui.yaml `more-view`): in a compact window the bottom bar
  // carries Conversations / Feed / Contacts / More, and this page lists every
  // other destination as its `{page}-tab` row — the same ids the sidebar rows
  // carry wider than compact. A destination opened from here paints
  // `more-back-button` back to this list (the app shell). Wider than compact
  // the hub has no place: the shell lands it on Feed.
  import { t } from '#lib/i18n/strings';
  import { IDS } from '#lib/generated/uiIds';
  import { MORE_TABS } from '#lib/nav-tabs.svelte';
</script>

<section class="more" data-testid={IDS.MORE_VIEW}>
  <h1>{t.common.more}</h1>
  <ul>
    {#each MORE_TABS as tab}
      <li>
        <a href={tab.path} class="row" data-testid={tab.testid}>
          <span class="icon">{tab.icon}</span>
          <span class="label">{tab.label}</span>
        </a>
      </li>
    {/each}
  </ul>
</section>

<style>
  .more h1 {
    font-size: 1.25rem;
    margin: 0 0 1rem;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    padding: 0.75rem 0.5rem;
    color: var(--text);
    border-bottom: 1px solid var(--border);
  }
  .row:hover {
    background: var(--bg-hover);
  }
  .icon {
    font-size: 1.125rem;
  }
</style>
