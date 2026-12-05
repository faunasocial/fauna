<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { goto } from '$app/navigation';
  import { identity, reconnectTick, familyTabGated } from '#lib/store';
  import { t } from '#lib/i18n/strings';
  import { clearNotifications, clearUpTo, dismissNotification, getNotifications, isNotificationMuted, markNotificationsRead, navigableDestination, notificationRowText, notificationTypeGlyph, type UnifiedNotification } from '#lib/notifications';
  import { contactsRevision } from '#lib/conversations';
  import type { NotificationDestination } from '#lib/wasm';
  import { setPendingSearchNav } from '#lib/search';
  import { isSafeNavUrl } from '#lib/safe-url';
  import { onPushEvent, staleSurfacesForPushKind, type MutedKeyword } from '#lib/rpc';
  import { loadMutedWords } from '#lib/muted-words';
  import { relativeTime } from '#lib/value-format';
  import MessageBanner from '#lib/components/MessageBanner.svelte';
  import { IDS } from '#lib/generated/uiIds';
  import { ensureWasm, notificationsClearAllPossibility, notificationsMarkAllReadPossibility, presentationOf } from '#lib/wasm';
  import { askPossibility, formGate, formRefusal } from '#lib/form-gate';
  import { presentPage, type Presented } from '#lib/presentation';
  import type { Possibility } from '#lib/possibility';
  import PageOverflow from '#lib/components/PageOverflow.svelte';
  import { readFailed, type ReadWord } from '#lib/read-gate';
  import { endsTextSelection } from '#lib/selection-click';

  let error = $state('');
  let notifications: UnifiedNotification[] = $state([]);
  let loading = $state(true);
  let unreadCount = $derived(notifications.filter(n => !n.is_read).length);

  // Where the page's list read stands (`notifications.md` § Errors & edge
  // cases, *The page-wide actions wait on the first read*): *Mark all read*
  // and *Clear all* are blocked still loading before the first read answers,
  // with its failure after a failed one; once read, *Clear all* is blocked
  // while the page shows no row. The answers are shared Rust
  // (`fauna_client_notifications::{mark_all_read_possibility,
  // clear_all_possibility}`), painted here and asked again by each handler.
  let listRead = $state<ReadWord>('pending');
  let wasmUp = $state(false);
  function markReadAnswer() {
    return notificationsMarkAllReadPossibility(listRead, unreadCount);
  }
  function clearAnswer() {
    return notificationsClearAllPossibility(listRead, notifications.length);
  }
  const markReadGate = $derived(formGate(wasmUp ? askPossibility(() => markReadAnswer()) : null));
  const clearGate = $derived(formGate(wasmUp ? askPossibility(() => clearAnswer()) : null));

  // The presentation seam (`ui/README.md` § Offer only what is possible → *The
  // presentation answer*): the page declares its elements in one list and
  // names no tier; each element's answer (`presentationOf`, over the
  // placement table's row) sorts it into the primary area, the overflow or
  // the Settings entry. Before wasm answers, every element is first-view —
  // the default for an element with no row, and this page's layout today.
  const ELEMENTS = [
    IDS.PAGE_HEADING,
    IDS.ERROR_MESSAGE,
    IDS.NOTIFICATION_COUNT_BADGE,
    IDS.NOTIFICATION_MARK_READ,
    IDS.NOTIFICATION_CLEAR,
  ];
  const POSSIBLE: Possibility = { state: 'possible' };
  function elementPossibility(id: string): Possibility {
    if (id === IDS.NOTIFICATION_MARK_READ) return askPossibility(() => markReadAnswer()) ?? POSSIBLE;
    if (id === IDS.NOTIFICATION_CLEAR) return askPossibility(() => clearAnswer()) ?? POSSIBLE;
    return POSSIBLE;
  }
  const presented: Presented<string> = $derived(
    wasmUp
      ? presentPage(ELEMENTS, (id) => presentationOf('notifications', id, elementPossibility(id)))
      : { primary: [...ELEMENTS], overflow: [], settings_entry: [] },
  );
  const firstView = $derived(new Set(presented.primary));

  // The muted-word collapse (`notifications.md` § Muted words): the shared
  // decision at render, over the list the conversation collapse reads — loaded
  // on mount, so returning from the Settings muted-words sub-page picks up the
  // latest list (the conversations page's shape). The reveal is per-row and
  // session-local; the mute stays.
  let mutedKeywords = $state<MutedKeyword[]>([]);
  let revealedMuted = $state<Set<number>>(new Set());

  async function loadMutedKeywords() {
    const id = $identity;
    if (!id) return;
    try {
      mutedKeywords = await loadMutedWords(id.secretHex);
    } catch {
      // Not readable yet — leave the list empty (nothing collapses).
    }
  }

  // The row's sentence names a fauna-native sender through the overlay
  // projection (`notifications.md` § Localized body → *The sender arg*), so it
  // is re-read whenever that projection moves (`$contactsRevision`).
  function rowText(n: UnifiedNotification): string {
    void $contactsRevision;
    return notificationRowText(n);
  }

  function collapsed(n: UnifiedNotification): boolean {
    return !revealedMuted.has(n.id) && isNotificationMuted(n, mutedKeywords);
  }

  function revealMuted(id: number): void {
    revealedMuted = new Set(revealedMuted).add(id);
  }

  let unsubPush: (() => void) | null = null;
  let unsubReconnect: (() => void) | null = null;

  /** The page's one fetch path. Called on mount, on a `fauna.notification` push,
   *  and on reconnect — a push is a hint, never the only path to a value
   *  (`transport.md` § Push events), so the fetch has to stay reachable from all
   *  three. Errors surface in the shared `error-message` banner. */
  async function load() {
    const id = $identity;
    if (!id) { loading = false; return; }
    try {
      const resp = await getNotifications(id.secretHex);
      notifications = resp.notifications;
      listRead = 'resolved';
    } catch (e: any) {
      // A failure after an answered read keeps the rows shown actionable.
      listRead = readFailed(listRead);
      error = e.message || t.common.load_failed;
    } finally {
      loading = false;
    }
  }

  onMount(async () => {
    void ensureWasm().then(
      () => { wasmUp = true; },
      (e: any) => { error = e?.message ?? String(e); },
    );
    await Promise.all([loadMutedKeywords(), load()]);

    // Live refresh — the web twin of linux's central push dispatch
    // (`app.rs`: `PushEvent::Notification` → `fetch_notifications()`). Before
    // this, a notification arriving while the user sat on this page stayed
    // invisible until they navigated away and back: the page had no poll and no
    // push, so mount was its only fetch. Checked through the shared classifier
    // (`transport.md` § Which surfaces a push invalidates) rather than matching
    // `kind` by hand — this also makes `fauna.protocol.resync_required` refresh
    // this page, which the old exact-match check never did.
    unsubPush = onPushEvent((kind) => {
      if (!staleSurfacesForPushKind(kind).notifications) return;
      void load();
    });

    // Reconnect backstop: pushes fired while the socket was down are never
    // replayed, so a page that stayed mounted across the gap must re-pull. Linux
    // sweeps notifications on both `Reconnected` and `ResyncRequired` for exactly
    // this reason. `reconnectTick` is a `writable(0)` — it fires once on
    // subscribe, so skip that seed value (the feed page's idiom).
    let firstTick = true;
    unsubReconnect = reconnectTick.subscribe(() => {
      if (firstTick) { firstTick = false; return; }
      void load();
    });
  });

  onDestroy(() => {
    unsubPush?.();
    unsubReconnect?.();
  });

  /** Open a row's destination as a direct click on that page would — the Post
   *  arm through the same cross-page deep-link slot a search result uses (the
   *  feed's own `openPostDetail` resolves a post its window never loaded), Knock
   *  into Contacts (its People segment lists pending knocks), Family into the
   *  Family page, External in a new tab through the ordinary external-link guard
   *  (`notifications.md` § Deep-link destinations). */
  function openDestination(dest: NotificationDestination): void {
    if (dest === 'Family') {
      void goto('/app/family');
    } else if ('Post' in dest) {
      setPendingSearchNav({ kind: 'post', postId: dest.Post.post_id });
      void goto('/app/feed');
    } else if ('Knock' in dest) {
      void goto('/app/contacts');
    } else if (isSafeNavUrl(dest.External.url)) {
      window.open(dest.External.url, '_blank', 'noopener,noreferrer');
    }
  }

  async function markAllRead() {
    const id = $identity;
    if (!id) return;
    const refusal = formRefusal(askPossibility(() => markReadAnswer()));
    if (refusal !== null) { error = refusal; return; }
    try {
      await markNotificationsRead(id.secretHex);
      notifications = notifications.map(n => ({ ...n, is_read: true }));
    } catch (e: any) {
      error = e.message;
    }
  }
  /** `notification-dismiss` — delete this row, then refetch (the reply is a bare
   *  echo; the fresh list is the observable effect). A `retained` refusal at the
   *  window's edge lands on `error-message`. */
  async function dismiss(rowId: number) {
    const id = $identity;
    if (!id) return;
    try {
      await dismissNotification(id.secretHex, rowId);
      await load();
    } catch (e: any) {
      error = e.message;
    }
  }

  /** `notification-clear` — delete every row up to the newest one loaded, so a
   *  row that arrived after the user looked survives; then refetch. */
  async function clearAll() {
    const id = $identity;
    if (!id) return;
    const refusal = formRefusal(askPossibility(() => clearAnswer()));
    if (refusal !== null) { error = refusal; return; }
    const upTo = clearUpTo(notifications);
    if (upTo === null) return;
    try {
      await clearNotifications(id.secretHex, upTo);
      await load();
    } catch (e: any) {
      error = e.message;
    }
  }

</script>

<!-- One element as the page declares it, in whichever container the seam put
     it (the primary area below, or the overflow at the end), keeping its id. -->
{#snippet element(id: string)}
  {#if id === IDS.PAGE_HEADING}
    <h1 data-testid={IDS.PAGE_HEADING}>{t.common.notifications}</h1>
  {:else if id === IDS.ERROR_MESSAGE}
    <MessageBanner bind:error />
  {:else if id === IDS.NOTIFICATION_COUNT_BADGE}
    {#if $identity && !loading}
      <span data-testid={IDS.NOTIFICATION_COUNT_BADGE} class="badge">{unreadCount} unread</span>
    {/if}
  {:else if id === IDS.NOTIFICATION_MARK_READ}
    {#if $identity}
      <button
        data-testid={IDS.NOTIFICATION_MARK_READ} class="btn" onclick={markAllRead}
        disabled={markReadGate.disabled} title={markReadGate.reason || undefined}
      >{t.bridges.mark_all_read}</button>
    {/if}
  {:else if id === IDS.NOTIFICATION_CLEAR}
    {#if $identity}
      <button
        data-testid={IDS.NOTIFICATION_CLEAR} class="btn" onclick={clearAll}
        disabled={clearGate.disabled} title={clearGate.reason || undefined}
      >{t.notifications.clear_all}</button>
    {/if}
  {/if}
{/snippet}

{#if firstView.has(IDS.PAGE_HEADING)}{@render element(IDS.PAGE_HEADING)}{/if}

{#if firstView.has(IDS.ERROR_MESSAGE)}{@render element(IDS.ERROR_MESSAGE)}{/if}

{#if !$identity}
  <p class="muted">{t.common.sign_in_required}</p>
{:else}
  <!-- The page-wide actions are on screen from the first paint, blocked with
       their reason (on `title`) until the first list read answers. -->
  <div class="notifications-header">
    {#each [IDS.NOTIFICATION_COUNT_BADGE, IDS.NOTIFICATION_MARK_READ, IDS.NOTIFICATION_CLEAR] as id}
      {#if firstView.has(id)}{@render element(id)}{/if}
    {/each}
  </div>

  {#if loading}
  <p class="muted">{t.common.loading}</p>
  {:else}

  {#if notifications.length === 0}
    <p class="muted">No notifications yet.</p>
  {:else}
    {#each notifications as notif}
      {@const dest = navigableDestination(notif, $familyTabGated)}
      {#snippet rowBody()}
        <span data-testid={IDS.NOTIFICATION_TYPE_ICON} class="type-icon">{notificationTypeGlyph(notif.type)}</span>
        <div class="notif-content">
          <span class="notif-summary">{rowText(notif)}</span>
          <!-- notif.created_at is epoch micros (NotifItem) → ms -->
          <span class="notif-meta muted">{notif.source} · {relativeTime(notif.created_at / 1000)}</span>
        </div>
      {/snippet}
      {#if collapsed(notif)}
        <!-- Muted-word collapse (§ Muted words rule 3): the type icon, the
             placeholder in place of the sentence, the timestamp and the reveal —
             no tap target, so a muted sender's name never paints as a control.
             The unread badge still counts it (rule 4). -->
        <div class="notification-item" class:unread={!notif.is_read}>
          <span data-testid={IDS.NOTIFICATION_TYPE_ICON} class="type-icon">{notificationTypeGlyph(notif.type)}</span>
          <div class="notif-content">
            <span data-testid={IDS.NOTIFICATION_MUTED} class="notif-summary muted">{t.muted_words.collapsed}</span>
            <span class="notif-meta muted">{relativeTime(notif.created_at / 1000)}</span>
          </div>
          <button
            data-testid={IDS.NOTIFICATION_MUTED_REVEAL_BUTTON}
            class="btn-secondary small"
            onclick={() => revealMuted(notif.id)}
          >{t.muted_words.reveal}</button>
        </div>
      {:else if dest}
        <!-- Navigable — a real interactive control (static role/tabindex so the
             a11y linter can verify it). -->
        <div
          data-testid={IDS.NOTIFICATION_ITEM}
          class="notification-item clickable"
          class:unread={!notif.is_read}
          role="button"
          tabindex="0"
          onclick={(e) => { if (!endsTextSelection(e.currentTarget)) openDestination(dest); }}
          onkeydown={(e) => { if (e.key === 'Enter') openDestination(dest); }}
        >
          {@render rowBody()}
        </div>
      {:else}
        <!-- Inert — the shared decision has no destination: plain text, never a
             control that silently does nothing. -->
        <div data-testid={IDS.NOTIFICATION_ITEM} class="notification-item" class:unread={!notif.is_read}>
          {@render rowBody()}
        </div>
      {/if}
      <button data-testid={IDS.NOTIFICATION_DISMISS} class="btn" disabled={notif.retained} onclick={() => dismiss(notif.id)}>{t.notifications.dismiss}</button>
    {/each}
  {/if}
  {/if}
{/if}

<PageOverflow overflow={presented.overflow} item={element} />

<style>
  .notifications-header { display: flex; align-items: center; gap: 1rem; margin-bottom: 1rem; }
  .badge { background: var(--accent); color: white; padding: 0.25rem 0.75rem; border-radius: 1rem; font-size: 0.8rem; }
  .muted { color: var(--text-muted); }
  .notification-item { display: flex; align-items: flex-start; gap: 0.75rem; padding: 0.75rem; border-bottom: 1px solid var(--border); }
  .notification-item.clickable { cursor: pointer; }
  .notification-item.unread { font-weight: 600; background: var(--bg-surface); }
  .type-icon { font-size: 1.2rem; flex-shrink: 0; width: 1.5rem; text-align: center; }
  .notif-content { display: flex; flex-direction: column; gap: 0.15rem; }
  .notif-summary { font-size: 0.875rem; }
  .notif-meta { font-size: 0.75rem; }
</style>
