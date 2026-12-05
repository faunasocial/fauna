<!--
  The Settings-entry container (`docs/goal/ui/README.md` § Offer only what is
  possible → *The three containers*): written once, on every Settings
  sub-page. It asks the placement table for every row whose surface is this
  sub-page (`settingsRowsOn`, its ui.yaml key from `settingsSurfaceOf`), keeps a
  row while its element's own answer still places it `settings`, and paints
  that element as a row here through its registered component — the element
  itself, keeping its own id. Paints nothing while no row names the sub-page,
  which is every sub-page today.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { ensureWasm, presentationOf, settingsRowsOn } from '#lib/wasm';
  import { settingsEntries, settingsSurfaceOf, type Placement } from '#lib/presentation';
  import { SETTINGS_ENTRIES, settingsEntryKey } from '#lib/settings-entries';

  let { subpage }: { subpage: string } = $props();
  let wasmUp = $state(false);
  onMount(() => {
    void ensureWasm().then(() => { wasmUp = true; }, () => {});
  });

  const rows = $derived.by((): Placement[] => {
    const surface = settingsSurfaceOf(subpage);
    if (!wasmUp || surface === null) return [];
    const table = settingsRowsOn(surface);
    const registered = table.filter((row) => {
      if (SETTINGS_ENTRIES[settingsEntryKey(row)]) return true;
      // A failure that slips through is never silent (ui/README.md § Offer
      // only what is possible): the table moved an element here that no page
      // registered a component for.
      console.error(`settings entry ${settingsEntryKey(row)} is placed on ${surface} but has no registered component`);
      return false;
    });
    return settingsEntries(registered, (row) =>
      presentationOf(row.page, row.id, SETTINGS_ENTRIES[settingsEntryKey(row)].possibility()),
    );
  });
</script>

{#if rows.length > 0}
  <div class="settings-entries">
    {#each rows as row (settingsEntryKey(row))}
      {@const Entry = SETTINGS_ENTRIES[settingsEntryKey(row)].component}
      <Entry />
    {/each}
  </div>
{/if}

<style>
  .settings-entries { display: flex; flex-direction: column; gap: 0.5rem; margin-top: 1rem; }
</style>
