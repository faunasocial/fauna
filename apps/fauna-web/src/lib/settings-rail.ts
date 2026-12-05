// The Settings rail (settings.md § Navigation model): one entry per sub-page,
// in rail order, plus each row's gate. Read by the Settings shell
// (`routes/settings/+layout.svelte`), which paints it, and by the Status
// landing's Settings search, which offers only results on the sub-pages this
// rail shows (settings.md § Layout & flow item 0).
import { t } from './i18n/strings.ts';
import { isMailSubpage, railRowGate } from './mail-gate.ts';
import type { Possibility } from './possibility.ts';
import type { LocalizedText } from './i18n/localized.ts';

export interface SettingsRailEntry {
  /** The sub-page slug (`''` for the Status landing). */
  id: string;
  /** The ui.yaml page key, or the nav slug for an entry realized from the
   *  `settings` page itself; absent on the Account row. */
  key?: string;
  label: string;
}

// `key` is the ui.yaml page key the row opens (or the two-element nav slug for
// an entry realized from the `settings` page itself — status/privacy/general/
// encryption): the row's id is `settings-nav-row[<key>]` (ui.yaml
// `navigation.sub_page_nav_rows`). The Account row has no `key`: it keeps its
// older `account-settings-link` (carried by the Status landing's Account
// section), so minting a second one here would duplicate the id.
//
// Flat rail, one entry per page (settings.md § Navigation model). `id` is the
// sub-page slug = the e2e two-element nav id (`{"view":"settings","id":<id>}`),
// which the web test agent maps to `/app/settings/<id>`. The Status entry is
// the default (no slug) — the former standalone status page, folded in first.
// Labels come from the shared i18n strings (en.yaml), mirroring the exact key
// each native app already uses for the same settings-shell nav entry
// (apple `Core/SettingsPage.swift` label switch; windows `SettingsShellPage.xaml`;
// android settings nav) so all 7 apps render the same text off the same keys
// (priority #1/#3). No web-only keys are minted — every key already exists. The
// five mail entries deliberately drop web's former "Mail " label prefix to match
// the canonical native labels (Aliases / Spam / Export mailbox / Lists / Members).
export const SETTINGS_RAIL: readonly SettingsRailEntry[] = [
  { id: '', key: 'status', label: t.common.status },
  { id: 'account', label: t.common.account },
  // Members To Review — the permanent post-succession unattested-member
  // review page (succession-aftermath.md § Propagation item (iv); rail
  // slot user-approved 2026-08-16, directly after Account — mirrors
  // tui/linux/android). Holds whatever a review sweep left unanswered;
  // no sweep gate of its own.
  { id: 'member-review', key: 'member_review', label: t.settings.member_review_page.title },
  { id: 'privacy', key: 'privacy', label: t.settings.privacy },
  // Muted words (moderation.md § Muted keywords; settings.md § Navigation
  // model line 17 — rail order: right after Privacy). Sealed client-side
  // user-global keyword list; the collapse render lives on the Conversations
  // page, this rail entry is only the CRUD sub-page.
  { id: 'muted-words', key: 'muted-words', label: t.muted_words.title },
  // Personalization home + Community-labelers catalog
  // (content-moderation-and-ranking.md § Composition + § Tier-3) — right
  // after Muted words, its sibling personal-filtering surface.
  { id: 'personalization', key: 'personalization', label: t.personalization.title },
  { id: 'labeler-catalog', key: 'labeler-catalog', label: t.labeler_catalog.title },
  { id: 'general', key: 'general', label: t.settings.general },
  { id: 'encryption', key: 'encryption', label: t.settings.encryption_page.title },
  // Devices (roster) + Folders (control plane) — the 2026-06-28 sync/folder
  // UI unification moved the former top-level Devices/Peers page into the
  // Settings shell and renamed the former `sync` sub-page to `folders`
  // (devices.md / folders.md). `t.folders.title` = "Folders".
  { id: 'devices', key: 'devices', label: t.common.devices },
  // Sessions — directly after Devices (settings.md § Navigation model):
  // "machines enrolled" beside "sign-ins live now" (ui/sessions.md).
  { id: 'sessions', key: 'sessions', label: t.sessions.title },
  { id: 'folders', key: 'folders', label: t.folders.title },
  { id: 'p2p', key: 'p2p', label: t.status.p2p.title },
  { id: 'nostr', key: 'nostr', label: t.nostr.title },
  // Bluesky — the ATProto login-plane settings page, right after Nostr
  // (settings.md § Navigation model — the sibling federation-protocol
  // bridge settings page; atproto-pds-full.md § App surface).
  { id: 'atproto', key: 'atproto', label: t.atproto_settings.title },
  { id: 'subscription-settings', key: 'subscription-settings', label: t.subscriptions.title },
  { id: 'web', key: 'web-settings', label: t.web_settings.title },
  { id: 'mail-settings', key: 'mail-settings', label: t.mail_settings.title },
  { id: 'mail-aliases', key: 'mail-aliases', label: t.mail_aliases.title },
  { id: 'mail-spam', key: 'mail-spam', label: t.mail_spam.title },
  { id: 'mail-export', key: 'mail-export', label: t.mail_export.title },
  { id: 'mail-import', key: 'mail-import', label: t.mail_import.title },
  // Import from other services — directly after Import mailbox (tui.md's rail order).
  { id: 'archive-import', key: 'archive-import', label: t.archive_import.title },
  { id: 'mail-lists', key: 'mail-lists', label: t.mail_lists.title },
  { id: 'mail-list-members', key: 'mail-list-members', label: t.mail_lists.members_title },
  { id: 'nests', key: 'nests', label: t.nests.title },
  // After Nests — the cross-participant capstone (settings.md § Navigation model).
  { id: 'task-delegation', key: 'task-delegation', label: t.task_delegation.title },
  // Right after Task delegation (settings.md § Navigation model): the one
  // roster of everything acting for the user from outside the apps.
  { id: 'connected-apps', key: 'connected-apps', label: t.connected_apps.title },
  { id: 'logs', key: 'settings-logs', label: t.logs.title },
];

/** A row's paint: the six mail sub-page rows follow the shared mail-usable
 *  answer (`ui/mail-settings.md` § Errors & edge cases); every other row is
 *  shown and live. */
export function settingsRailRowGate(
  id: string,
  mailUsable: Possibility | null,
): { shown: boolean; disabled: boolean; reason: LocalizedText | null } {
  if (!isMailSubpage(id)) return { shown: true, disabled: false, reason: null };
  return railRowGate(mailUsable);
}

/** The nav slugs of the rows the rail shows live — the Settings search's
 *  `offeredNavs` (the landing's slug is `status`). A hidden or disabled row is
 *  not offered: its sub-page cannot be opened from here now. */
export function offeredSettingsNavs(mailUsable: Possibility | null): string[] {
  return SETTINGS_RAIL.filter((e) => {
    const gate = settingsRailRowGate(e.id, mailUsable);
    return gate.shown && !gate.disabled;
  }).map((e) => e.id || 'status');
}
