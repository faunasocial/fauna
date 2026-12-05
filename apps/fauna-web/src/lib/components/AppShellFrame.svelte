<script lang="ts">
  // Shared sidebar-shell chrome for web's three sidebar-swap layouts
  // (lib/components/RootShell.svelte, routes/admin/+layout.svelte,
  // routes/settings/+layout.svelte) — the flex .shell/.sidebar/.content
  // frame every one of them used to hand-copy, each own style block naming
  // the other two and asking a human to keep them in sync by hand (named
  // three times over, never actually built — priority #2).
  //
  // Deliberately narrow: only the byte-identical-everywhere frame lives
  // here — .shell, the sidebar's base box model, .content, and their
  // per-layout-class counterparts. Everything that differs per shell — .tab
  // and its hover/active states (real gap/padding/font-size/transition deltas
  // between the three), nav-back/title/logo chrome — stays in
  // each caller's own style block (the connection-status indicator, the same
  // on all three, is its own ConnectionStatusIndicator component), scoped to
  // markup the caller defines
  // in its own sidebar/main snippet: Svelte scopes a snippet's elements
  // to the component that AUTHORED the snippet, not the one that renders
  // it, so this frame can render the callers' markup without owning its
  // styling. A global (unscoped) stylesheet was rejected for exactly the
  // risk that scoping avoids — profile/+page.svelte already has its own,
  // differently-styled .tab class, which a global rule would corrupt.
  //
  // The frame's shape follows the layout class the SPA's one width observer
  // writes on the root element (`#lib/layout`; `docs/goal/ui/README.md`
  // § Navigation model), never a width of its own: `expanded` and `large` a
  // labelled sidebar, `medium` a narrow icon rail, `compact` the shell's
  // `compact` shape —
  //
  // - `bar` (the app shell): a bottom bar under the content, hidden while a
  //   short window's text input holds the focus;
  // - `push` (the Settings and Admin shells): a push stack — the rail is the
  //   root, painted alone while `pushed` is false, and the sub-page replaces
  //   it while `pushed` is true.
  //
  // `sidebarScrollable` is the one real per-shell delta in the shared base
  // itself: the settings rail is long enough to need its own vertical
  // scroll (`.sidebar { overflow-y: auto }`); root's and admin's shorter
  // rails don't carry it.
  import type { Snippet } from 'svelte';

  let {
    sidebar,
    main,
    sidebarScrollable = false,
    compact = 'bar',
    pushed = false,
  }: {
    sidebar: Snippet;
    main: Snippet;
    sidebarScrollable?: boolean;
    compact?: 'bar' | 'push';
    pushed?: boolean;
  } = $props();
</script>

<div class="shell" class:compact-bar={compact === 'bar'} class:compact-push={compact === 'push'} class:pushed>
  <nav class="sidebar" class:scrollable={sidebarScrollable}>
    {@render sidebar()}
  </nav>
  <main class="content">
    {@render main()}
  </main>
</div>

<style>
  .shell {
    display: flex;
    height: 100vh;
  }
  .sidebar {
    width: 200px;
    flex-shrink: 0;
    background: var(--bg-surface);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    padding: 1rem 0;
  }
  .sidebar.scrollable {
    overflow-y: auto;
  }
  .content {
    flex: 1;
    min-width: 0;
    overflow-y: auto;
    padding: 1.5rem;
  }

  /* medium: the app shell's destinations in a narrow icon rail; a
     Settings/Admin rail (text rows, the list pane of two) only narrows. */
  :global(html[data-layout-class='medium']) .compact-bar .sidebar {
    width: 4.5rem;
    overflow-x: hidden;
  }
  :global(html[data-layout-class='medium']) .compact-push .sidebar {
    width: 160px;
  }

  /* compact, the app shell: a bottom bar under the content. */
  :global(html[data-layout-class='compact']) .shell.compact-bar {
    flex-direction: column-reverse;
  }
  :global(html[data-layout-class='compact']) .compact-bar .sidebar {
    width: 100%;
    flex-direction: row;
    border-right: none;
    border-top: 1px solid var(--border);
    padding: 0;
    justify-content: space-around;
  }
  :global(html[data-layout-class='compact'][data-layout-short][data-input-focus]) .compact-bar .sidebar {
    display: none;
  }

  /* compact, the Settings and Admin shells: the rail is the root and the
     sub-page is pushed over it. */
  :global(html[data-layout-class='compact']) .compact-push .sidebar {
    width: 100%;
    border-right: none;
  }
  :global(html[data-layout-class='compact']) .compact-push:not(.pushed) .content {
    display: none;
  }
  :global(html[data-layout-class='compact']) .compact-push.pushed .sidebar {
    display: none;
  }

  :global(html[data-layout-class='compact']) .content {
    padding: 1rem;
  }
</style>
