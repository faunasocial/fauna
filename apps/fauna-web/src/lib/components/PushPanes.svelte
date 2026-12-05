<script lang="ts">
  // The page shape per layout class (`docs/goal/ui/README.md` § Navigation
  // model → *Page shape per class*) for a list / detail (/ context) page —
  // web's one shape for it, as `ByClassSplit` is macos's. Which panes paint is
  // shared Rust's `PaneShape::of` (`#lib/wasm`'s `paneShape`) at the class of
  // the SPA's one width observer
  // (`#lib/layout`); the page supplies the panes as snippets and its own
  // selection as `depth` (0 the list, 1 the detail, 2 the context), and `onBack`
  // pops one level — clearing whatever `depth` reads. The back control paints
  // above the panes whenever the shape says a pushed pane hides what it was
  // pushed over (compact: the pane before it; medium and expanded: the second
  // pane, the list staying beside the third), under the page's own back id
  // (`backId`, ui.yaml's `{surface}-back`).
  //
  // Each snippet's markup stays styled by the page that authored it (Svelte
  // scopes a snippet to its author), so a page keeps its own pane widths;
  // this frame only lays the panes out and hides the ones its class does not
  // paint.
  import type { Snippet } from 'svelte';
  import { layout } from '#lib/layout.svelte';
  import { paneShape } from '#lib/wasm';
  import { t } from '#lib/i18n/strings';

  let {
    list,
    detail,
    context,
    depth,
    onBack,
    backId,
    gap = '1.5rem',
  }: {
    list: Snippet;
    detail: Snippet;
    context?: Snippet;
    depth: number;
    onBack: () => void;
    backId: string;
    gap?: string;
  } = $props();

  const shape = $derived(paneShape(layout.cls, context ? 3 : 2, depth));
</script>

<div class="push-panes" style:gap data-push-depth={depth}>
  {#if shape.back}
    <button type="button" class="pane-back" data-testid={backId} onclick={onBack}>‹ {t.common.back}</button>
  {/if}
  <div class="panes" style:gap>
    <div class="pane pane-list" class:hidden={!shape.shown[0]} class:alone={shape.shown.filter(Boolean).length === 1}>
      {@render list()}
    </div>
    <div class="pane pane-detail" class:hidden={!shape.shown[1]}>
      {@render detail()}
    </div>
    {#if context}
      <div class="pane pane-context" class:hidden={!shape.shown[2]}>
        {@render context()}
      </div>
    {/if}
  </div>
</div>

<style>
  .push-panes {
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
  }
  .panes {
    display: flex;
    flex: 1;
    min-height: 0;
  }
  .pane {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    overflow-y: auto;
  }
  .pane-list {
    flex: 0 1 auto;
  }
  .pane-list.alone,
  .pane-detail,
  .pane-context {
    flex: 1 1 0;
  }
  .pane.hidden {
    display: none;
  }
  .pane-back {
    align-self: flex-start;
    margin-bottom: 0.5rem;
    background: none;
    border: none;
    color: var(--text-muted);
    cursor: pointer;
    padding: 0;
  }
</style>
