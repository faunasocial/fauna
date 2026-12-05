/**
 * The app shell's primary destinations and how each layout class carries them
 * (`docs/goal/ui/README.md` § Navigation model → *Navigation shape per
 * class*): every class but `compact` paints them all in the sidebar (labelled
 * in `expanded` and `large`, an icon rail in `medium`); `compact` paints the
 * bar's three — Conversations / Feed / Contacts — plus `more-tab`, and the More
 * hub (`/app/more`, `more-view`) carries every other one. The gated `admin-tab`
 * and `family-tab` sit in the sidebar wider than compact and on the Settings
 * root in compact (ui.yaml `navigation.gated_tabs`) — the shell decides their
 * gates and publishes them here so the Settings rail reads the same answer.
 *
 * Nav labels come from the shared i18n strings (priority #1/#3 — "all apps
 * share the same strings"), mirroring linux's sidebar.rs::label() map.
 */
import { t } from '#lib/i18n/strings';

export type NavTab = { path: string; label: string; icon: string; testid: string; bar: boolean };

export const NAV_TABS: readonly NavTab[] = [
  { path: '/app/conversations', label: t.conversations.list.title, icon: '💬', testid: 'conversations-tab', bar: true },
  { path: '/app/search', label: t.common.search, icon: '🔍', testid: 'search-tab', bar: false },
  { path: '/app/events', label: t.events.title, icon: '📅', testid: 'events-tab', bar: false },
  { path: '/app/contacts', label: t.common.contacts, icon: '👤', testid: 'contacts-tab', bar: true },
  { path: '/app/profile', label: t.profile.title, icon: '🪪', testid: 'profile-tab', bar: false },
  { path: '/app/feed', label: t.common.feed, icon: '📡', testid: 'feed-tab', bar: true },
  { path: '/app/media', label: t.media.title, icon: '📁', testid: 'media-tab', bar: false },
  { path: '/app/backups', label: t.backups.title, icon: '💾', testid: 'backups-tab', bar: false },
  // Devices is no longer a top-level nav item (sync-file-set-ui-unification,
  // 2026-06-28): the device roster + folder control plane moved into the
  // Settings shell (Settings → Devices / Settings → Folders). ui.yaml drops
  // `devices` from top-level `navigation.pages`. /app/devices redirects there.
  { path: '/app/nostr', label: t.nostr.title, icon: '\u{1F5DD}', testid: 'nostr-tab', bar: false },
  { path: '/app/bridges', label: t.common.bridges, icon: '\u{1F517}', testid: 'bridges-tab', bar: false },
  { path: '/app/notifications', label: t.common.notifications, icon: '\u{1F514}', testid: 'notifications-tab', bar: false },
  { path: '/app/settings', label: t.common.settings, icon: '⚙️', testid: 'settings-tab', bar: false },
];

/** The compact bar's own three, in the reference order (Conversations / Feed
 *  / Contacts; `more-tab` follows them). */
export const BAR_TABS: readonly NavTab[] = ['conversations-tab', 'feed-tab', 'contacts-tab'].map(
  (id) => NAV_TABS.find((tab) => tab.testid === id)!,
);

/** The More hub's rows, in sidebar order. */
export const MORE_TABS: readonly NavTab[] = NAV_TABS.filter((tab) => !tab.bar);

/** The More hub's own route. */
export const MORE_PATH = '/app/more';

/** Whether `path` is a destination the compact bar carries itself. */
export function onBar(path: string): boolean {
  return BAR_TABS.some((tab) => path.startsWith(tab.path));
}

/** The gated tabs' answers, written by the app shell (RootShell) and read by
 *  the Settings rail in compact. */
export const gatedTabs = $state<{ admin: boolean; family: boolean }>({ admin: false, family: false });
