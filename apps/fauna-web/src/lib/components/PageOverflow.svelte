<!--
  The overflow container (`docs/goal/ui/README.md` § Offer only what is
  possible → *The three containers*): written once, filled by the presentation
  seam (`#lib/presentation`'s `presentPage`), never by a page. One disclosure at
  the end of the page body — the `page-overflow-toggle`, and below it, while
  open, the page's overflow elements (back-tier, on any surface but
  `disclosure`) in declared order, each painted by the page's own `item`
  snippet so it keeps its own id. Closed on every arrival (the component mounts
  closed); painted not at all while `overflow` is empty, so a page whose
  elements are all in its body looks as it does today.
-->
<script lang="ts" generics="E">
  import type { Snippet } from 'svelte';
  import { IDS } from '#lib/generated/uiIds';
  import { t } from '#lib/i18n/strings';
  import { overflowPaint } from '#lib/presentation';

  let { overflow, item }: { overflow: readonly E[]; item: Snippet<[E]> } = $props();
  let open = $state(false);
  const paint = $derived(overflowPaint(overflow, open));
</script>

{#if paint.toggle}
  <div class="page-overflow">
    <button
      data-testid={IDS.PAGE_OVERFLOW_TOGGLE}
      class="btn-secondary"
      data-state={open ? 'open' : 'closed'}
      aria-expanded={open}
      onclick={() => { open = !open; }}
    >{t.common.more}</button>
    {#each paint.shown as element}
      {@render item(element)}
    {/each}
  </div>
{/if}

<style>
  .page-overflow { display: flex; flex-direction: column; gap: 0.5rem; margin-top: 1rem; }
</style>
