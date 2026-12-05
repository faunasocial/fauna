<script lang="ts">
  import { page } from '$app/state';
  import { t } from '#lib/i18n/strings';
  import { IDS } from '#lib/generated/uiIds';
  import AppShellFrame from '#lib/components/AppShellFrame.svelte';
  import ConnectionStatusIndicator from '#lib/components/ConnectionStatusIndicator.svelte';
  import { identity } from '#lib/store';
  import { resolveLocalized } from '#lib/i18n/localized';
  import { SETTINGS_RAIL as railEntries, settingsRailRowGate } from '#lib/settings-rail';
  import { reasonAttr } from '#lib/admin-read-gate';
  import { mailUsable, watchMailUsable } from '#lib/mail-usable';
  import { layout } from '#lib/layout.svelte';
  import { MORE_PATH, gatedTabs } from '#lib/nav-tabs.svelte';

  // The Settings shell is a vertical **sidebar-swap** (settings.md § Navigation
  // model, ratified 2026-06-03 — the same shape as the admin shell): while in
  // `/app/settings` this layout renders its OWN shell whose vertical rail takes
  // over the app's sidebar slot. The root layout (lib/components/RootShell.svelte) yields
  // the full viewport for any `/app/settings` route (the same bare-canvas bypass
  // it uses for onboarding/admin), so the normal app nav (conversations / feed /
  // …) is replaced in place rather than sitting beside the settings content.
  // `settings-nav-back` (atop the rail) swaps it back to the non-settings app
  // (Conversations), parallel to `admin-nav-back`. The shared `.shell`/
  // `.sidebar`/`.content` frame lives in `AppShellFrame` (this shell's own
  // `.tab`/nav-back/title chrome stays here — see that component's doc
  // comment). Reference: linux `views/settings_shell.rs` + `views/nav_rail.rs`.

  let { children } = $props();

  // The rail's entries and each row's gate live in `#lib/settings-rail`, which
  // the Status landing's Settings search reads too (its `offeredNavs`).

  // Current sub-page slug (undefined on the bare /app/settings → Status default).
  // "status" normalizes to the same value as the bare root — see the matching
  // comment in [[subpage]]/+page.svelte — so the rail highlights Status active
  // for either URL form.
  let rawSubpage = $derived(page.params.subpage ?? '');
  let current = $derived(rawSubpage === 'status' ? '' : rawSubpage);

  // compact (§ Navigation model → *Page shape per class*): a push stack — the
  // bare `/app/settings` is the rail alone, and a sub-page (Status by its own
  // `/status` URL) is pushed over it with `settings-nav-back` back to the rail.
  // The rail's own way out is then `more-back-button`, to the More hub that
  // opened it; the gated `admin-tab` / `family-tab` sit at the rail's head.
  let compact = $derived(layout.cls === 'compact');
  let pushed = $derived(rawSubpage !== '');

  function href(id: string): string {
    if (!id) return compact ? '/app/settings/status' : '/app/settings';
    return `/app/settings/${id}`;
  }

  // The six mail sub-page rows paint from the one shared mail-usable answer
  // (`ui/mail-settings.md` § Errors & edge cases, the mail-usable gate): not
  // shown where this box can never serve mail, disabled with the reason while
  // mail is off or still being read — the Mail & Calendar row stays live, the
  // one step that unblocks them. The watch reads the session's one mail machine
  // from the moment the shell mounts, so the rows are decided before the person
  // reaches them.
  $effect(() => {
    const secretHex = $identity?.secretHex;
    if (!secretHex) return;
    return watchMailUsable(secretHex);
  });
  function rowGate(id: string) {
    return settingsRailRowGate(id, $mailUsable);
  }
</script>

{#snippet sidebarContent()}
  {#if compact}
    <a href={MORE_PATH} class="nav-back" data-testid={IDS.MORE_BACK_BUTTON}>
      <span class="icon">‹</span>
      <span class="label">{t.common.back}</span>
    </a>
  {:else}
    <a href="/app/conversations" class="nav-back" data-testid={IDS.SETTINGS_NAV_BACK}>
      <span class="icon">‹</span>
      <span class="label">{t.settings.exit_settings}</span>
    </a>
  {/if}
  <div class="settings-title">{t.common.settings}</div>
  {#if compact}
    {#if gatedTabs.family}
      <a href="/app/family" class="tab" data-testid={IDS.FAMILY_TAB}>{t.family.title}</a>
    {/if}
    {#if gatedTabs.admin}
      <a href="/app/admin" class="tab" data-testid={IDS.ADMIN_TAB}>{t.common.admin}</a>
    {/if}
  {/if}
  <!-- The ui.yaml GLOBAL `connection-status` element: this rail is a
       sidebar-SWAP, so the root sidebar's indicator is gone while it shows. -->
  <ConnectionStatusIndicator />
  <div class="settings-links">
    {#each railEntries as entry}
      {@const gate = rowGate(entry.id)}
      {#if !gate.shown}
        <!-- absent: this box can never serve mail -->
      {:else if gate.disabled}
        {@const reasonText = gate.reason ? resolveLocalized(gate.reason) : undefined}
        <!-- role="link": aria-disabled is honoured only on a role that takes
             it, so a bare span read as enabled to every reader (Playwright's
             is_enabled included) — the row is a disabled rail link. -->
        <span
          class="tab disabled"
          role="link"
          aria-disabled="true"
          title={reasonText}
          data-reason={reasonAttr(reasonText)}
          data-testid={entry.key ? `${IDS.SETTINGS_NAV_ROW}[${entry.key}]` : undefined}
        >{entry.label}{#if gate.reason}<span class="reason">{resolveLocalized(gate.reason)}</span>{/if}</span>
      {:else}
        <a
          href={href(entry.id)}
          class="tab"
          class:active={current === entry.id}
          data-state={current === entry.id ? 'on' : 'off'}
          data-testid={entry.key ? `${IDS.SETTINGS_NAV_ROW}[${entry.key}]` : undefined}
        >{entry.label}</a>
      {/if}
    {/each}
  </div>
{/snippet}
{#snippet mainContent()}
  {#if compact && pushed}
    <a href="/app/settings" class="nav-back pushed-back" data-testid={IDS.SETTINGS_NAV_BACK}>
      <span class="icon">‹</span>
      <span class="label">{t.common.settings}</span>
    </a>
  {/if}
  {#if !compact || pushed}
    {@render children?.()}
  {/if}
{/snippet}
<AppShellFrame sidebar={sidebarContent} main={mainContent} sidebarScrollable compact="push" {pushed} />

<style>
  .tab.disabled {
    opacity: 0.6;
    cursor: not-allowed;
  }
  .tab.disabled .reason {
    display: block;
    font-size: 0.8em;
  }
  .nav-back {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.5rem 1rem;
    color: var(--text-muted);
    font-size: 0.875rem;
    transition: background 0.15s, color 0.15s;
  }
  .nav-back:hover {
    background: var(--bg-hover);
    color: var(--text);
  }
  .nav-back .icon { font-size: 1.125rem; line-height: 1; }
  .settings-title {
    font-size: 1.25rem;
    font-weight: 700;
    padding: 0.5rem 1rem 1rem;
    color: var(--accent);
  }
  .settings-links {
    display: flex;
    flex-direction: column;
    flex: 1;
  }
  .tab {
    display: flex;
    align-items: center;
    padding: 0.5rem 1rem;
    color: var(--text-muted);
    font-size: 0.9rem;
    transition: background 0.15s, color 0.15s;
  }
  .tab:hover {
    background: var(--bg-hover);
    color: var(--text);
  }
  .tab.active {
    color: var(--accent);
    background: var(--bg-hover);
  }

  .pushed-back {
    padding: 0 0 0.75rem;
  }
</style>
