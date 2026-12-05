/**
 * The elements a Settings-entry container can paint away from their own page
 * (`docs/goal/ui/README.md` § Offer only what is possible → *The three
 * containers*): keyed `<ui.yaml page>/<element id>`, each the element's own
 * component (so it keeps its own id and gesture) and its own possibility
 * answer. Web pages paint their elements inline, so an element the placement
 * table moves to the `settings` tier is lifted into a component and registered
 * here in that page's placement pass; the tier itself stays the table's.
 *
 * Empty today: no placement row is settings-tier. A row the table places
 * `settings` with no entry here is reported, never dropped silently
 * (`SettingsEntryRows.svelte`).
 */
import type { Component } from 'svelte';
import type { Possibility } from './possibility.ts';

export type SettingsEntry = {
  component: Component<Record<string, never>>;
  possibility: () => Possibility;
};

export const SETTINGS_ENTRIES: Readonly<Record<string, SettingsEntry>> = {};

/** The registry key of a placement row. */
export function settingsEntryKey(row: { page: string; id: string }): string {
  return `${row.page}/${row.id}`;
}
