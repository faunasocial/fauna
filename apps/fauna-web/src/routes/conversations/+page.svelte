<script lang="ts">
  // Unified Conversations page (web) — one surface for every DM rail, rendered
  // entirely off the shared (wasm) `ConversationsManager` snapshot. The browser
  // twin of linux `src/views/conversations/` (list + detail + compose + picker +
  // overlays). Observer-driven off the snapshot — no client-side state machine,
  // never branches on `rail`, only on `capabilities.*`
  // (`docs/goal/ui/conversations.md` § Architectural rules).
  //
  // The manager singleton + reactive stores + the SMTP receive poll live in
  // `#lib/conversations`; this file is pure rendering + event→mutator glue.

  import { onMount, onDestroy } from 'svelte';
  import { connectionStatus, identity, onActorChange } from '#lib/store';
  import { registerActorScopedReset } from '#lib/actorScope';
  import C2paImage from '#lib/components/C2paImage.svelte';
  import Lightbox from '#lib/components/Lightbox.svelte';
  import {
    ensureWasm,
    legalTakedownTombstone,
    adminBlockNotice,
    matchesMutedKeywords,
    backupAuditObserve,
  } from '#lib/wasm';
  import { type MutedKeyword } from '#lib/rpc';
  import { loadMutedWords } from '#lib/muted-words';
  import { contentRender, guardianReasonOf, hydrateContentPolicy, showAgain, showAgainFor } from '#lib/contentPolicy.svelte';
  import { registerRegionBlockCounter } from '#lib/region.svelte';
  import { registerNestBlockCounter } from '#lib/nestRules.svelte';
  import RegionPlaceholder from '#lib/components/RegionPlaceholder.svelte';
  import ReportHost from '#lib/components/ReportHost.svelte';
  import { reportMessageTarget, type ReportTarget } from '#lib/wasm';
  import { actorHex } from '#lib/hex';
  import { regionSealedNote, type ContentRender, type ItemPlaceholder as RegionPlaceholderValue } from '#lib/wasm';
  import { notifyBuffer } from '#lib/familyNotify';
  import {
    getConversationsManager,
    refreshArchiveThreadsIfReady,
    refreshConversations,
    conversationsSnapshot,
    scheduleDraftSave,
    markMessageSpam,
    memberReviewKeep,
    engineRoleDenied,
    receiveRailStalled,
    unopenableMailCount,
  } from '#lib/conversations';
  import { conversationsDisplayError } from '#lib/conversations-display-error';
  import { showEmptyState } from '#lib/conversations-empty-state';
  import { memberReviewRoster, refreshMemberReviewRoster } from '#lib/member-reviews';
  import { consumePendingSearchNav, setPendingSearchNav } from '#lib/search';
  import { t } from '#lib/i18n/strings';
  import { adminBlockPaint, withheldCarriesBlockNotice } from '#lib/admin-block-paint';
  import { setPendingAppeal } from '#lib/pending-appeal';
  import { goto } from '$app/navigation';
  import { documentToHtml, documentHasBlockedRemoteImages, attachmentBlocks, quotedMessageBlock, resolvingLinkPreviewUrls, resolvedLinkPreviews } from '#lib/document';
  import { nodeUrl } from '#lib/api';
  import LinkPreviewCard from '#lib/components/LinkPreviewCard.svelte';
  import ContentLabelBadge from '#lib/components/ContentLabelBadge.svelte';
  import { typedAddressDisplay, warmupDeferredText, threadLabelDisplay, recipientResolveStatus, nextSortOrder, sortOrderLabel, quicksetEmojis, moreGridEmojis, contentLabelBadgeFor } from '#lib/wasm';
  // The room model's render mappings — the wasm twins of the same
  // `fauna_conversations::room` helpers tui and linux call directly and the
  // UniFFI apps reach through their own twins, so this page hand-types no
  // token, label or choice list (`ui/conversations.md` § Element IDs).
  import {
    roomClassLabel,
    roomClassAttrToken,
    guardianStateLabel,
    guardianStateAttrToken,
    roomRoleAttrToken,
    roomMemberChipText,
    roomJoinRuleEditorChoices,
    roomHistoryPolicyEditorChoices,
    roomJoinRuleToken,
    roomHistoryPolicyToken,
    roomProspectiveClass,
    roomNoticeFor,
    roomNoticeLabel,
    roomNoticeAttrToken,
    roomInvitationText,
    roomPendingInviteText,
    offlinePossibility,
    threadControlPossibility,
    threadSendPossibility,
    newThreadControlPossibility,
    type ThreadControl,
    type NewThreadControl,
  } from '#lib/wasm';
  import { paintPossibility, type Possibility } from '#lib/possibility';
  import { makeOfflineGate } from '#lib/offline-gate';
  import RoomLabelerRows from '#lib/components/RoomLabelerRows.svelte';
  import { resolveLocalized, resolveLocalizedNested, type LocalizedText } from '#lib/i18n/localized';
  import { conversationTimestamp, byteSize } from '#lib/value-format';
  import { sourceGlyphEmoji } from '#lib/source-glyph';
  import { toArrayBufferView } from '#lib/bytes';
  import { startUnsentTick } from '#lib/unsent-changes';
  import MarkdownToolbar from '#lib/components/MarkdownToolbar.svelte';
  import MarkdownEditor from '#lib/components/MarkdownEditor.svelte';
  import type { WasmConversationsManager } from '../../../static/fauna_wasm.js';
  import { IDS } from '#lib/generated/uiIds';

  let manager: WasmConversationsManager | null = $state(null);
  let ready = $state(false);
  // The declared text of the placeholder picture whose lightbox is open, or '' —
  // a picture without its bytes still opens `image-lightbox` (conversations.md
  // § User actions, the `dm-attachment-image[i]` row).
  let placeholderLightbox = $state('');
  // Unregisters the actor-scope reset + change handler this page installs in
  // `onMount` (see there). Held so `onDestroy` can drop both — a component-local
  // closure that outlived its component would keep clearing state that no longer
  // has a page behind it.
  let cleanupActorScope: (() => void) | null = null;
  let pageError = $state('');
  // The compose editor's toolbar splice hook, bound out of `MarkdownEditor` once it
  // mounts (replaces the old `textarea` ref the toolbar drove directly).
  let editorWrap = $state<((prefix: string, suffix: string) => void) | null>(null);
  // Per-editor marker-visibility toggle:
  // compose hides inline markers by default; this flips to the all-dimmed live-preview. Client-local,
  // no persistence (the user chose a per-editor inline toggle, not a global setting).
  let composeMarkersShown = $state(false);

  // Rename overlay is client-local UI state (the manager has no "renaming" flag).
  let renaming = $state(false);
  let renameValue = $state('');
  // The room policy editor's staged draft — an OPAQUE value owned by shared
  // Rust (`fauna_conversations::RoomSettingsDraft`). The SPA hands it back and
  // forth across the wasm staging calls and never reads a field of it, so the
  // editor's rules stay decided in exactly one place for all seven apps.
  let roomSettingsOpen = $state(false);
  // `room-leave-button` has opened `room-leave-confirm` (client-local, like the
  // rename overlay): leaving is an immediate act, not a staged policy edit.
  let roomLeaveConfirm = $state(false);
  // `room-remove-button` → `room-remove-confirm` — the walk-out's twin, the
  // nest's local remove of a whole bridged conversation (`bridged-adapter.md`
  // § Removing bridged rows, rule 6). Immediate, never staged through Save.
  let roomRemoveConfirm = $state(false);
  let roomDraft: unknown = $state(null);
  // Reply "To" line add-input buffer (client-local; the committed recipients
  // live in the shared `compose.reply_recipients`).
  let replyRecipientInput = $state('');

  // ── reactive snapshot ───────────────────────────────────────────────
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let snap = $derived($conversationsSnapshot as any);
  let threads = $derived(snap?.threads ?? []);
  let selectedId = $derived(snap?.selected_thread_id ?? null);
  let newCompose = $derived(snap?.new_thread_compose ?? null);
  let addPart = $derived(snap?.add_participant ?? null);

  // New-thread compose takes the detail pane over a selected thread (mirrors
  // linux `detail.rs::render`'s stack-page precedence).
  let mode = $derived(newCompose ? 'new' : selectedId ? 'thread' : 'empty');

  // Detail of the selected thread — re-read on every snapshot refresh
  // (`refreshConversations` sets a fresh snapshot object each tick, so reading
  // `snap` here makes this re-derive). `threadDetail` is a plain wasm getter.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let detail = $derived.by<any>(() => {
    void snap;
    if (!manager || !selectedId) return null; // manager-gate-ok: $derived.by read, not a user action
    try {
      return manager.threadDetail(selectedId);
    } catch {
      return null;
    }
  });

  // ── Post-succession member review (succession-aftermath.md § Propagation →
  // *MLS groups*, item 3a) ────────────────────────────────────────────────────
  //
  // The review mark each member chip carries, **index-parallel with
  // `participant_displays`** — so `memberMarks[i]` answers for
  // `thread-member-chip[i]` and nothing here has to predict which chip a
  // flagged person landed on. Each slot is that person's actor id (hex) or
  // `null`: the id is what *Keep* is keyed on, so answering both halves at once
  // is what keeps identity mapping out of this file — an actor id crosses the
  // wasm boundary as a 32-number array while the roster crosses as hex.
  //
  // The decision is Rust's (`memberReviewMarksForThread` →
  // `fauna_conversations::member_review_flags` → `fauna_core::data::is_under_review`,
  // the same projection tui asks per row). Re-derives on a roster change or a
  // snapshot tick (via `detail`), and the roster itself is a cache refreshed at
  // exactly the two ratified points — see `#lib/member-reviews`.
  let memberMarks = $derived.by<(string | null)[]>(() => {
    const roster = $memberReviewRoster;
    if (!manager || !selectedId || roster.length === 0) return []; // manager-gate-ok: $derived.by read, not a user action
    void detail;
    try {
      return (
        (manager.memberReviewMarksForThread(selectedId, roster) as (string | null)[] | null) ?? []
      );
    } catch {
      return [];
    }
  });

  // Each chip's participant actor id (hex), **index-parallel with
  // `participant_displays`** exactly as `memberMarks` is — so
  // `participantActorIds[i]` answers for `thread-member-chip[i]` and nothing
  // here predicts which chip a person landed on. `null` on a rail that carries
  // no actor id (mail membership is immutable, so there is nothing to remove).
  //
  // The mapping is Rust's (`participantActorIdsForThread` →
  // `TypedAddress::person_actor_id`, the same projection the thread-list column
  // and tui's member-chip join ask): an `ActorId` reaches JS as a 32-number
  // array, and hex-encoding it here is the identity mapping that boundary
  // exists to keep out of this file. Re-derives on a roster change or a
  // snapshot tick (via `detail`).
  let participantActorIds = $derived.by<(string | null)[]>(() => {
    if (!manager || !selectedId) return []; // manager-gate-ok: $derived.by read, not a user action
    void detail;
    try {
      return (
        (manager.participantActorIdsForThread(selectedId) as (string | null)[] | null) ?? []
      );
    } catch {
      return [];
    }
  });

  // Record **Keep** for the person chip `index` names, then re-read the roster —
  // the second of the two ratified refresh points. Remove has no twin here: the
  // chip itself already is it, exactly as `nest-trust-grant-revoke` is the grant
  // plane's Remove half (§ Propagation → *Removing a flagged member*).
  //
  // A `false` result is a success no-op, not a rejection: a peer device may have
  // already answered, and an adjudicated item is kept at rest carrying its
  // verdict either way — so the re-read is what clears the mark, in both cases.
  async function keepMember(person: string) {
    const id = $identity;
    if (!id) return;
    try {
      await memberReviewKeep(person);
      await refreshMemberReviewRoster();
    } catch (e) {
      // A Keep that did not land says so — the person stays listed until it
      // does — never only the console (`ui/README.md` § Offer only what is
      // possible, rule 7).
      pageError = t.settings.recovery_kit.review_keep_failed({
        reason: e instanceof Error ? e.message : String(e),
      });
    }
  }

  // The member chip **is** Remove on a membership-change-capable thread
  // (`conversations.md` § the `thread-member-chip[i]` row) — the affordance tui,
  // linux and apple have carried all along and web rendered an inert `<span>`
  // for until 2026-09-01, because no test had ever clicked it here (the
  // mock-backed membership suite covers only add).
  //
  // The identity comes from the zip captured at PAINT, never from the index at
  // click time — the same reason tui's chip carries the row's own address
  // instead of its position. `removeParticipant` keys both of its halves on the
  // actor id, so a roster that shifted between paint and tap still removes the
  // person this chip named rather than whoever now stands in that slot; picking
  // by index is the wrong-person removal this shape makes unrepresentable.
  //
  // The handle half is `participant_displays[index]` — a Fauna address's
  // `display()` IS its handle — and is cosmetic to the removal itself (an MLS
  // roster's handles are empty by construction and attacker-chosen by threat
  // model). It matters only because a REFUSED removal puts the row back, and it
  // should go back reading the way it did.
  function removeMember(index: number) {
    const id = selectedId;
    const actorIdHex = participantActorIds[index];
    // No actor id means a rail with no removable identity beneath the address;
    // the chip is not a control there and the capability gate already hid it.
    if (!id || !actorIdHex) return;
    // The same answer the chip painted: an inert chip removes nobody.
    if (!controlPossible('remove_member')) return;
    const handle = detail?.participant_displays?.[index] ?? '';
    run(async () => {
      await manager?.removeParticipant(id, handle, actorIdHex);
    });
  }

  // og:image preview blobs are served by the user's OWN nest (the nest fetched +
  // stored the content-addressed image at resolve time — render-model.md § D4); the
  // card loads it from `/api/v1/blob/<hash>` exactly as the feed does, gated on the
  // shared `revealed` flag the D3 reveal walk projects.
  function previewBlobUrl(hash: string): string {
    return `${nodeUrl()}/api/v1/blob/${hash}`;
  }

  // Resolved link-preview cards for a bubble's document — the conversations twin of
  // feed `PostCard`'s `previewCards`, now the same one-line read of the shared
  // projection. `Resolving`/`Failed` paint no card (the producer's inline body link
  // already shows the URL — render-model.md § D4); that state match is shared Rust's.
  const previewCards = resolvedLinkPreviews;

  // Fire `fauna.linkpreview.resolve` once per bare-url `LinkPreview { Resolving }`
  // block in the open thread — the conversations twin of the feed's augmentPost
  // trigger (`manager.resolveLinkPreview`). The manager caches + folds the terminal
  // state; `refreshConversations` pulls it into the next `threadDetail`. Dedup by url
  // so a notify-driven re-render never re-fires (Resolved blocks aren't `Resolving`).
  const previewResolving = new Set<string>();
  $effect(() => {
    const d = detail;
    if (!manager || !d) return; // manager-gate-ok: $effect ordering guard, not a user action
    for (const msg of d.messages) {
      for (const url of resolvingLinkPreviewUrls(msg.document)) {
        if (!previewResolving.has(url)) {
          previewResolving.add(url);
          void manager.resolveLinkPreview(url).then(() => refreshConversations());
        }
      }
    }
  });

  // ── the backup audit's observation feed (backups.md § Audit-alert surface) ──
  //
  // The conversation list is where this client shows the user what it knows about
  // the nest-originated message kinds, so it is the honest place to say "I have
  // seen a record this new". Freshness compares the destination against **this**
  // observation, never against a live read of the source nest — a hostile or
  // lagging source answering "nothing new" would otherwise make freshness
  // unfailable forever, and what this device saw with its own eyes it cannot be
  // argued out of afterwards.
  //
  // ⚠ This is the load-bearing half of the audit. A client that renders the
  // Backups page's audit elements but never feeds this ships a permanently-passing
  // audit, and nothing about it looks broken.
  //
  // The in-memory high-water skips the `localStorage` round trip on the common
  // no-op (the shared `observe_local_record` is monotonic, so a repeat render of
  // the same threads would write nothing anyway). **Keyed by actor** because web
  // switches accounts in-process: a process-global cache would let one account's
  // observation silently suppress another's.
  let observed: { actor: string; highWaterMs: number } | null = null;
  $effect(() => {
    const id = $identity;
    if (!id || threads.length === 0) return;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const newest = threads.reduce((m: number, t: any) => Math.max(m, t.last_activity_ms ?? 0), 0);
    if (newest <= 0) return;
    if (observed?.actor === id.actorId && observed.highWaterMs >= newest) return;
    observed = { actor: id.actorId, highWaterMs: newest };
    // Never surfaced: a missed observation costs at most a weaker freshness
    // comparison until the next render, and there is nothing a user could do.
    try {
      backupAuditObserve(id.actorId, newest);
    } catch {
      /* best-effort, exactly like the native shells' logged-and-dropped failure */
    }
  });

  // Compose state + capabilities for the active compose bar. In new-thread mode
  // there's no rail yet, so caps is null → every affordance enabled (linux
  // renders the new-thread compose bar with `caps = None`).
  let activeCompose = $derived(mode === 'new' ? newCompose : detail?.compose ?? null);
  // What `dm-reply-preview` says: the shared `ConversationsManager::reply_preview`
  // (the answered message's sender + plain-text excerpt), rendered as tui and
  // linux render it and never derived here. It painted the bare message id until
  // 2026-09-24; an answered message outside the fetched window previews empty
  // rather than stale or wrong. Re-read with `detail`, which re-derives per snapshot.
  let replyPreviewText = $derived.by<string>(() => {
    void detail;
    if (!manager || !selectedId || mode !== 'thread') return ''; // manager-gate-ok: $derived.by read, not a user action
    try {
      const p = manager.replyPreview(selectedId) as { sender_display: string; excerpt: string } | null;
      return p ? `${p.sender_display}: ${p.excerpt}` : '';
    } catch {
      return '';
    }
  });
  let caps = $derived(mode === 'thread' ? detail?.capabilities ?? null : null);
  // Inline markdown styling + the toolbar are active only on rails that support
  // markdown (new-thread mode has no rail yet → enabled, matching the toolbar's
  // historical `caps ? supports_markdown === false : false` disabled rule).
  let markdownEnabled = $derived(caps ? caps.supports_markdown !== false : true);
  // Add-participant overlay picker takes priority over the new-thread picker.
  let activePicker = $derived(addPart?.picker ?? newCompose?.recipient_picker ?? null);

  // Page-level error surface (conversations.md § Errors & edge cases). Two
  // manager-owned truths feed the one `error-message` element, and they do not
  // overlap: `snap.error` carries the **membership/label** wire ops
  // (confirm_add_participant / remove_participant / rename_thread);
  // `send_state` carries **sends**. Read the page error FIRST — not because it
  // matters more, but because it is always the more recent of the two BY
  // CONSTRUCTION (every producer clears it on entry, send/send_new_thread
  // included, so a stale membership failure can never mask a fresh send
  // failure). Mirrors tui's `sync_page_error` / linux's `page_error_text` —
  // read either's doc comment before touching this precedence.
  let membershipError = $derived.by<string | null>(() => {
    const err = snap?.error as LocalizedText | null | undefined;
    return err ? resolveLocalized(err) : null;
  });
  // A failed compose-send is the shared `ComposeState.send_state == Failed {
  // reason }` on the active compose (serializes to `{ Failed: { reason } }`;
  // Idle/Sending are plain strings). Mirrors linux `detail.rs::render`'s
  // active-compose read — no client-side state machine. `reason` is a
  // `LocalizedText` (key + `{message}` args), same as the page error, so it
  // resolves through the same pipeline — never painted raw.
  let sendFailure = $derived.by<string | null>(() => {
    const ss = (activeCompose as { send_state?: unknown } | null)?.send_state;
    return ss && typeof ss === 'object' && 'Failed' in ss
      ? resolveLocalized((ss as { Failed: { reason: LocalizedText } }).Failed.reason)
      : null;
  });
  // `pageError` is a THIRD, web-specific channel — a JS exception `run()`
  // itself caught (not a manager-tracked failure) — kept as the last-resort
  // fallback; it never overlaps with the two manager-owned truths above.
  //
  // The engine-role refusal OUTRANKS all three, exactly as linux's
  // `page_error_text` and apple's `ConversationsVM.pageErrorText` rank their
  // `engine_served_elsewhere` / `engineServedElsewhere` read first, and for the
  // same reason those two state: with no engine there is no wire op to fail, so
  // the honest standing "served elsewhere" must never be masked by an unrelated
  // gesture's outcome. Web reaches the same truth by a different route — a
  // refused Web Locks acquire rather than a manager field — because web's losing
  // tab builds no manager to ask (`#lib/conversations`'s `engineRoleDenied`,
  // `account-scoping.md` § Concurrent instances → *Web*). Same string as every
  // other app: `t.conversations.errors.served_elsewhere`, which reads correctly
  // for a tab as it does for a native instance.
  let roleRefusal = $derived($engineRoleDenied ? t.conversations.errors.served_elsewhere : null);
  // A stalled receive pump (`#lib/receive-pump`) — a pass that never finished,
  // web's shape of a receive loop that died — is the second standing truth, and
  // ranks directly under the role refusal for the same reason: an unrelated
  // gesture's outcome must never mask it (`ui/conversations.md` § Errors & edge
  // cases). Same string as every app's dead-rail notice.
  let receiveStopped = $derived(
    $receiveRailStalled ? t.conversations.errors.receive_stopped : null,
  );
  // The floor of the stack (`ui/conversations.md` § Errors & edge cases → *A
  // fifth truth*): received mail this run that could not open under the
  // account's key set, ranked below every other truth here so a fresh failure
  // of any of them outranks it, and cleared only as records retire their own
  // entry (never by an unrelated success fold).
  let unopenableMail = $derived(
    $unopenableMailCount > 0
      ? t.conversations.errors.mail_unopenable({ count: String($unopenableMailCount) })
      : null,
  );
  // The shared report sheet (`report-sheet`), opened by `dm-message-report-button`;
  // its failure line paints on the page's `error-message` through `displayError`.
  let reportTarget = $state<ReportTarget | null>(null);
  let reportError = $state('');
  let displayError = $derived(
    conversationsDisplayError({
      roleRefusal,
      receiveStopped,
      membershipError,
      sendFailure,
      pageError: pageError || reportError,
      unopenableMail,
    }),
  );

  /** Drop this page's actor-scoped caches (`#lib/actorScope`).
   *
   *  Registered rather than tied to the component lifecycle because an in-app
   *  actor switch is a same-route `goto`, which does NOT remount this component —
   *  see the `onActorChange` note below. Everything here is one identity's
   *  content: `previewResolving` doubles as the resolve-once guard (so a stale
   *  entry suppresses the incoming actor's resolve forever, the feed page's bug), and `attachmentUrls` holds blob URLs over DECRYPTED attachment
   *  bytes, which the isolation contract forbids the next account reaching at all.
   *
   *  The blob URLs are revoked, not merely dropped: releasing the reference is
   *  what actually frees the decrypted bytes, and an un-revoked URL stays fetchable
   *  from the document for as long as it lives. */
  function resetActorScopedCaches(): void {
    previewResolving.clear();
    for (const url of attachmentUrls.values()) URL.revokeObjectURL(url);
    attachmentUrls.clear();
    mutedKeywords = [];
    revealedMuted = new Set();
    revealedContent = new Set();
  }

  onMount(async () => {
    // REGISTERED BEFORE THE FIRST AWAIT, deliberately. `onActorChange` also
    // fires the handler immediately when an identity is already present, and
    // that fallback is what made a late registration look correct — but it
    // only ever covers "the identity was already there", never "the identity
    // arrived while I was booting". Awaiting first opens a window the width of
    // a whole wasm module instantiation, in which an identity change fires no
    // drop and no rebuild for this page and NOTHING says so — the silent-by-
    // construction outcome `account-scoping.md` § The scoping taxonomy bans.
    // `media/+page.svelte` and `+layout.svelte` already register this early;
    // this page is held to the same shape by
    // `#lib/actor-scope-registration-contract.test.ts`. Nothing below needs
    // wasm to REGISTER — the handlers await it themselves where they need it.
    identity.init();

    const offReset = registerActorScopedReset(resetActorScopedCaches);

    // Rebuild for whoever is signed in, now and on every later actor CHANGE.
    //
    // This used to be a one-shot build in `onMount`, which is correct only while
    // the component is guaranteed to unmount between actors. It is not: an in-app
    // switch navigates to the route it is already on, and SvelteKit resolves that
    // same-route `goto` without remounting — so `onMount` never ran again and the
    // page kept driving the OUTGOING actor's manager. The thread LIST still looked
    // right (it renders from the module-level snapshot store, which follows the
    // correctly-rebuilt singleton), so the only symptom was threads that open
    // empty with no error. The page's own comment below asserting it "remounts on
    // re-navigation" is true and was exactly the blind spot: re-navigation is not
    // the case that breaks, a same-route switch is.
    //
    // `onActorChange` runs after every registered reset, so the caches above are
    // already clear here (account-scoping.md § The scoping taxonomy, in-memory
    // corollary).
    const offActor = onActorChange(async () => {
      try {
        manager = await getConversationsManager();
        refreshConversations();
        // The `Archive` rail, re-read on every visit (`#lib/conversations`).
        refreshArchiveThreadsIfReady();
        // A `SearchNav::Draft`/`SearchNav::Mail` deep-link left by the Search
        // page (`#lib/search`'s `consumePendingSearchNav`,
        // `../search/+page.svelte`'s `openResult`) — routed through the SAME
        // local gestures a direct `conversation-item` click / "new
        // conversation" button use, so this is not a second mutation path
        // (`ui/search.md` § Where logic lives → *Result navigation*).
        // `Mail` lands the thread jump only — no wasm export for the
        // message-select half of its contract yet (see search page's
        // `navigableTarget` doc comment).
        const pendingNav = consumePendingSearchNav();
        if (pendingNav?.kind === 'thread') selectThread(pendingNav.threadId);
        else if (pendingNav?.kind === 'compose') newConversation();
      } catch {
        // Not logged in / not connected yet — the page shows the identity hint;
        // the layout's poll builds the manager once an identity appears.
      }
      // Re-read the incoming actor's own muted words + content policy: both are
      // account-scoped, and both are read here rather than inherited.
      void loadMutedKeywords();
      void loadContentPolicy();
    });

    cleanupActorScope = () => { offReset(); offActor(); };

    // Only now the module itself: the seam above is live, so an identity that
    // lands during this instantiation is already heard.
    await ensureWasm();
    quickSetEmoji = quicksetEmojis();
    moreGridEmoji = moreGridEmojis();
    ready = true;
  });

  // ── Muted words apply (moderation.md § Muted keywords; content-moderation-
  // and-ranking.md § Q3) — Option A (per-app, at-render, session-local
  // reveal; NOT a shared-Rust change, NOT a spam-queue flag). The muted list
  // is loaded once when this view mounts (SvelteKit remounts this component on
  // re-navigation to /app/conversations, so returning from the Settings
  // muted-words sub-page picks up the latest saved list). `isMuted` matches at
  // RENDER time via the shared `matchesMutedKeywords`, over the CURRENT list —
  // edits are reflected immediately for any not-yet-revealed message.
  let mutedKeywords = $state<MutedKeyword[]>([]);
  let revealedMuted = $state<Set<string>>(new Set());

  async function loadMutedKeywords() {
    const id = $identity;
    if (!id) return;
    try {
      // The collapse wants only the terms; the record's `loaded` bit belongs to
      // the Settings page's empty state, and there is no empty state here.
      mutedKeywords = await loadMutedWords(id.secretHex);
    } catch {
      // No identity / not reachable yet — leave the list empty (no collapse).
    }
  }

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function isMuted(msg: any): boolean {
    if (mutedKeywords.length === 0) return false;
    return matchesMutedKeywords(msg.body ?? '', mutedKeywords);
  }

  function revealMuted(messageId: string): void {
    revealedMuted = new Set(revealedMuted).add(messageId);
  }

  // ── Content policy (family-safety.md § Content policy) — the shared render
  // verdict over the message's own `labels`, composing the viewer's spam/phishing
  // thresholds with any guardian floor (strictest-wins, in Rust). The hydration
  // mirrors `loadMutedKeywords`; a late-landing read re-renders via the module
  // `$state`. A `block` floor renders ahead of the muted arm (absolute); a
  // `collapse` (own threshold or guardian `collapse`) renders after it, revealable.
  async function loadContentPolicy() {
    const id = $identity;
    if (!id) return;
    await hydrateContentPolicy(id.secretHex);
    notifyBuffer.setIdentity(id.secretHex);
  }
  let revealedContent = $state<Set<string>>(new Set());
  function revealContent(messageId: string): void {
    revealedContent = new Set(revealedContent).add(messageId);
  }
  // The shared render for a message — the region, the guardian floor and the
  // viewer's own thresholds composed in Rust (`contentRender`), over the
  // post-decrypt body (the zero author, as on tui/linux). A REGION placeholder
  // paints ahead of every other arm; its collapse shares the family reveal set.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function msgRender(msg: any): ContentRender {
    return contentRender(msg.labels, msgItem(msg));
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function msgItem(msg: any) {
    return {
      contentIdHex: msg.message_id,
      authorHex: null,
      // The viewer's own reports key a message by its plane record digest and
      // its sender's actor id (`moderation.md` § App surface), not `message_id`.
      reportIdHex: msg.plane_ref?.record_digest ?? null,
      reportAuthorHex: senderActorHex(msg.sender),
      text: msg.body ?? '',
      hashtags: [],
      hasMedia: false,
    };
  }
  // The reporter's show-again beside the bubble's reported placeholder
  // (`moderation.md` § Corollary — the reporter's hide is theirs to undo): the
  // shared fold's ids + label over the keys the render matched; `null` on any
  // other placeholder.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function showAgainForMsg(msg: any) {
    return msgRender(msg).reported ? showAgainFor(msgItem(msg)) : null;
  }
  /** The show-again press — the un-hide per matched id; a failure goes to
   *  `error-message`, and the report itself is never withdrawn. */
  async function showAgainMsg(ids: string[]): Promise<void> {
    const id = $identity;
    if (!id) return;
    reportError = '';
    try {
      await showAgain(id.secretHex, ids);
    } catch (e) {
      reportError = e instanceof Error ? e.message : String(e);
    }
  }
  // The sender's hex actor id for a Fauna-rail address (`{ Fauna: { actor_id } }`,
  // the id as raw bytes), else null — mail and bridged senders have none.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function senderActorHex(sender: any): string | null {
    const id = sender?.Fauna?.actor_id;
    return id ? actorHex(id) : null;
  }
  // The report target for a message, or null when it has no plane identity
  // (mail and bridged rails — nothing to report it against; no verb paints).
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function msgReportTarget(msg: any): ReportTarget | null {
    if (!msg.plane_ref) return null;
    return reportMessageTarget(
      msg.plane_ref.scope,
      msg.plane_ref.record_digest,
      senderActorHex(msg.sender),
      msg.body ?? '',
    );
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function openReport(msg: any): void {
    const target = msgReportTarget(msg);
    if (!target) return;
    reportError = '';
    closeMessageMenus();
    reportTarget = target;
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function regionPlaceholderMsg(msg: any): RegionPlaceholderValue | null {
    const placeholder = msgRender(msg).placeholder;
    if (!placeholder) return null;
    return placeholder.verb === 'block' || !revealedContent.has(msg.message_id) ? placeholder : null;
  }
  // The sealed-item sentence after the region frame — an end-to-end thread's
  // bubble only, never one Guardian Notify counted (`region-blocking.md`
  // § Implementation status today), decided in shared Rust.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function sealedNoteMsg(msg: any): boolean {
    const r = msgRender(msg);
    return regionSealedNote(
      !!r.placeholder && 'region' in r.placeholder && !r.reported,
      r.verdict,
      detail?.capabilities?.encryption,
      notifyBuffer.wouldCount(msg.labels),
    );
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function isContentBlockedMsg(msg: any): boolean {
    return msgRender(msg).verdict === 'block';
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function isContentCollapsedMsg(msg: any): boolean {
    return !revealedContent.has(msg.message_id) && msgRender(msg).verdict === 'collapse';
  }
  // Convention 17's verdict-side walk (`region-block-never-silent`): the open
  // thread's messages the region blocks — a deleted or legally withdrawn one
  // renders its own tombstone and carries no body to withhold (tui's walk).
  onMount(() =>
    registerRegionBlockCounter('conversations', () =>
      (detail?.messages ?? []).filter(
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        (m: any) => {
          const p = msgRender(m).placeholder;
          return !m.deleted && !m.legal_takedown_ref && !!p && 'region' in p && p.verb === 'block';
        },
      ).length,
    ),
  );
  // The nest's twin (`nest-block-never-silent`).
  onMount(() =>
    registerNestBlockCounter('conversations', () =>
      (detail?.messages ?? []).filter(
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        (m: any) => {
          const p = msgRender(m).placeholder;
          return !m.deleted && !m.legal_takedown_ref && !!p && 'domain' in p && p.verb === 'block';
        },
      ).length,
    ),
  );
  // Guardian Notify (family-safety.md § Guardian Notify): count each rendered DM
  // message whose guardian floor enforces — a no-op unless content_notify is on. The
  // buffer dedups per message per local day, so re-runs on any thread change are safe.
  $effect(() => {
    for (const msg of detail?.messages ?? []) notifyBuffer.record(msg.message_id, msg.labels);
  });

  // ── display helpers ─────────────────────────────────────────────────
  // The per-rail variant→display switch lives once in shared Rust
  // (`fauna_conversations::TypedAddress::display`, over wasm `typedAddressDisplay`) —
  // the wasm twin of the native FFI `typed_address_display` the other 5 clients
  // consume (conversations.md § Where logic lives). This wrapper only keeps the
  // non-object guard + a non-throwing contract (a malformed address → '', as the
  // old TS switch returned for an unknown variant).
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function addrDisplay(a: any): string {
    if (!a || typeof a !== 'object') return String(a ?? '');
    try {
      return typedAddressDisplay(a);
    } catch {
      return '';
    }
  }

  // ── bridged rooms (conversations.md § Where logic lives → The `Bridged`
  // adapter, ruling 2 (a)) ──
  // The glyph is the snapshot's — on a bridged room the one its bridge
  // declared, with the bridge's declared label beside it so two bridges sharing
  // a glyph still read apart. No app-side mapping: both come off the thread.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function protocolIconText(thread: any): string {
    const glyph = sourceGlyphEmoji(thread.glyph);
    return thread.bridge ? `${glyph} ${thread.bridge.label}` : glyph;
  }

  // The bridges serving the account, each by the label it declared — which far
  // networks a typed address may reach (ruling 2 (d): the nest matches an
  // address to its bridge; this is only the list).
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let bridgeLabels = $derived(((snap?.bridges ?? []) as any[]).map((b) => b.label).join(', '));

  // A bridged address reads with its bridge's declared label beside it, so the
  // user sees which network the nest resolved it to.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function chipDisplay(a: any): string {
    const shown = addrDisplay(a);
    const bridgeId = a?.Bridged?.bridge_id;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const bridge = bridgeId ? ((snap?.bridges ?? []) as any[]).find((b) => b.id === bridgeId) : null;
    return bridge ? `${shown} · ${bridge.label}` : shown;
  }

  // ── attachments (conversations.md § Attachments → Per-app render lift) ──
  // Per-attachment object-URL cache: built once per `blob_hash` off the bytes the
  // shared `attachmentBytes` loader returns, revoked on destroy — so a reactive
  // re-render doesn't leak a fresh blob URL each tick. `attachmentBytes` returns
  // `undefined` until the bytes are cached (inbound MIME parse / send echo /
  // FaunaMls blob fetch), so a miss isn't cached and the next render retries.
  // The browser twin of linux `message_bubble.rs build_attachment` (paint via
  // `attachment_bytes`, fall back to a generic affordance when not loaded).
  const attachmentUrls = new Map<string, string>();
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function attachmentUrl(att: any): string | null {
    const cached = attachmentUrls.get(att.blob_hash);
    // A blob URL outlives the bytes it was made from, so a cached one is only
    // served while the store still holds them: an evicted picture turns back into
    // its placeholder, and the miss below asks the receive loop to fetch it again
    // (conversations.md § Attachments → Retention).
    if (cached && manager?.attachmentResident(att.blob_hash)) return cached;
    if (cached) {
      URL.revokeObjectURL(cached);
      attachmentUrls.delete(att.blob_hash);
    }
    const bytes = manager?.attachmentBytes(att.blob_hash);
    if (!bytes || bytes.length === 0) return null;
    const url = URL.createObjectURL(new Blob([toArrayBufferView(bytes)], { type: att.mime_type || 'application/octet-stream' }));
    attachmentUrls.set(att.blob_hash, url);
    return url;
  }
  onDestroy(() => {
    cleanupActorScope?.();
    for (const u of attachmentUrls.values()) URL.revokeObjectURL(u);
    notifyBuffer.destroy();
  });

  // The `recipient-resolve-status` state→(token, label) map lives in shared Rust
  // (`fauna_conversations::compose::recipient_resolve_status_from_variant` over wasm), so the
  // two pickers below can't drift from each other or from the native apps — the twin
  // `resolveStateAttr`/`resolveStatusText` switches this replaced were exactly that drift.
  // `token` drives `data-state`; a null `label` is idle → empty text. Read only inside the
  // `mode === 'new'` / `addPart` blocks, i.e. once a snapshot (hence wasm) exists.
  let newComposeResolve = $derived(
    recipientResolveStatus(newCompose?.recipient_picker?.resolve_state),
  );
  let addPartResolve = $derived(recipientResolveStatus(addPart?.picker?.resolve_state));

  // The capability-gating contract: render every affordance, and signal the
  // gate via the real `disabled` attribute (the e2e bridge's `get_attr(...,
  // "disabled")` reads `Locator.is_disabled()`, a native-attribute check —
  // it does NOT fall back to `data-disabled`, unlike other attribute names).
  // `data-disabled`/`class:disabled` stay too, for CSS styling.
  // caps null (new-thread compose, no rail yet) = enabled.
  function isGated(supported: boolean | undefined): boolean {
    return !!caps && supported === false;
  }

  // The controls a role or the rail decides answer one shared predicate,
  // `ThreadCapabilities::possibility` over its wasm twin
  // (`ui/conversations.md` § Errors & edge cases → *Controls this person can
  // never use*): absent → not painted; blocked (the owner's walk-out alone) →
  // painted disabled with its reason; possible → live. The paint reads `ctl`,
  // and each handler asks `controlPossible` — the same answer — before it
  // acts, so a control that is not offered never acts for a driver either.
  // Never a role branch here (§ Architectural rules 5).
  function controlAnswer(control: ThreadControl): Possibility {
    return threadControlPossibility(detail?.capabilities, control, detail?.room?.my_role);
  }
  // A picker value's localized label, for the viewer who reads the policy as
  // a line: the same choice list the select offers, so the line and the
  // option never word one value two ways.
  function choiceLabel(choices: { token: string; label: string }[], token: string): string {
    return choices.find((choice) => choice.token === token)?.label ?? token;
  }
  function controlPossible(control: ThreadControl): boolean {
    return controlAnswer(control).state === 'possible';
  }
  let ctl = $derived.by(() => {
    const paint = (control: ThreadControl) => paintPossibility(controlAnswer(control));
    return {
      invite: paint('invite'),
      removeMember: paint('remove_member'),
      setPolicy: paint('set_policy'),
      appointAdmins: paint('appoint_admins'),
      transferOwnership: paint('transfer_ownership'),
      leaveRoom: paint('leave_room'),
      localRemove: paint('local_remove'),
      subject: paint('subject'),
    };
  });

  // The new-thread composer's Send, attach and topic answer one shared
  // predicate over the draft, `new_thread_possibility` over its wasm twin
  // (`ui/conversations.md` § Errors & edge cases → *The new-thread composer
  // offers only what it can send*): Send waits for anyone to send to, attach
  // and topic take a draft not yet addressed and then follow the recipient's
  // rail. The paint reads `ntc`; each handler asks `newThreadPossible` — the
  // same answer — and a refusal says why on `error-message`.
  function newThreadAnswer(control: NewThreadControl): Possibility {
    return newThreadControlPossibility(newCompose, control);
  }
  function newThreadPossible(control: NewThreadControl): boolean {
    const answer = newThreadAnswer(control);
    if (answer.state === 'blocked') pageError = resolveLocalized(answer.reason);
    return answer.state === 'possible';
  }
  let ntc = $derived.by(() => {
    const paint = (control: NewThreadControl) => paintPossibility(newThreadAnswer(control));
    return { send: paint('send'), attach: paint('attach'), topic: paint('topic') };
  });
  // The new-thread composer has no caps: its attach and Send paint from the
  // shared new-thread answer above; a thread's from its caps.
  let attachBlocked = $derived(mode === 'new' ? ntc.attach.disabled : isGated(caps?.supports_attachments));
  // A thread's reply bar (`dm-text-field`, `dm-send-button`) answers the shared
  // `ThreadCapabilities::send_possibility` (`threadSendPossibility`): blocked by
  // the room notice's own sentence when the rail cannot take a send — the
  // notice already says it, so the reason rides only Send's `title`. No caps
  // (no detail read yet) → nothing to gate on, as before. `send` asks the same
  // answer before it acts.
  function replySendAnswer(): Possibility | null {
    return caps ? threadSendPossibility(caps) : null;
  }
  let replySend = $derived.by(() => {
    const answer = replySendAnswer();
    return answer ? paintPossibility(answer) : null;
  });
  let sendBlocked = $derived(mode === 'new' ? ntc.send.disabled : (replySend?.disabled ?? false));

  // ── mutator glue (every handler refreshes the snapshot after) ────────
  async function run(fn: () => unknown | Promise<unknown>): Promise<void> {
    // Refuse while the wasm ConversationsManager is still building (it arrives
    // async after mount): every handler reaches it as `manager?.`, which would
    // no-op INVISIBLY in that window — a user action silently dropped, the
    // human half of e2e convention 11's "never silently drop a command". This
    // chokepoint guard covers every current and future handler by construction
    // (the same argument feed-refresh-contract.test.ts makes for the feed
    // page's per-site refresh); pinned by manager-gate-contract.test.ts. The
    // message clears on the next successful action (`pageError = ''` below).
    if (!manager) {
      pageError = t.common.still_loading;
      return;
    }
    try {
      pageError = '';
      await fn();
    } catch (e) {
      pageError = e instanceof Error ? e.message : String(e);
    } finally {
      refreshConversations();
      // Persist drafts after every compose mutation (debounced). run() is the
      // page's UI-action chokepoint — the receive poll refreshes directly, never
      // via run() — so this fires on the user's edits but not on inbound delivery
      // (file-sync.md § Drafts Sync). saveDrafts re-uploads idempotently, so a
      // non-compose action (select/sort) at worst re-puts the unchanged blob.
      scheduleDraftSave();
    }
  }

  // List pane.
  function newConversation() {
    run(async () => {
      manager?.startNewConversation();
      await manager?.refreshContactRoster();
    });
  }
  // Explicit discard of the new-thread composer. The draft now PERSISTS across
  // switching threads (shared ConversationsManager), so an explicit Cancel is the
  // only way (besides Send) to clear it. See conversations.md § Persistence.
  function cancelNewConversation() { run(() => manager?.cancelNewConversation()); }
  // compact's push stack (`docs/goal/ui/README.md` § Navigation model → *Page
  // shape per class*): the list is the root and the detail — a thread or the
  // new-thread compose — is pushed over it; back pops it to the list.
  function popDetail() {
    if (mode === 'new') cancelNewConversation();
    else run(() => manager?.clearSelection());
  }
  // Selecting a thread is what reads it — the shared manager decides that
  // (conversations.md § State & data shape → When a thread is read), so there
  // is no `markRead` here to keep in step.
  function selectThread(id: string) {
    run(async () => {
      manager?.selectThread(id);
      await manager?.refreshListSend(id);
      // Read each received mail message's scan verdict
      // (`dm-message-scan-result`; the snapshot notify repaints).
      await manager?.refreshMessageScanResults(id);
      // Read the alias rows behind each received mail message's
      // "Delivered to" tag (`dm-message-delivered-to-alias`).
      await manager?.refreshDeliveredAliases(id);
      // Read the account's queue rows each own withheld message's badge
      // (`dm-message-withheld-badge`) matches.
      await manager?.refreshWithheldMessages(id);
    });
  }
  // The badge's tap: the queue's own appeal on the matched row. The Privacy sub-page
  // reads the queue and opens the draft once it is loaded (`lib/pending-appeal.ts`).
  function appealWithheld(contentId: string) {
    setPendingAppeal(contentId);
    void goto('/app/settings/privacy');
  }
  function cycleSort() {
    run(() => manager?.setSort(nextSortOrder(snap?.sort)));
  }
  function onSearch(e: Event) {
    const v = (e.target as HTMLInputElement).value;
    run(() => manager?.setSearchQuery(v || undefined));
  }

  // Recipient picker (shared between new-thread compose + add-participant).
  let resolveTimer: ReturnType<typeof setTimeout> | null = null;
  function onRecipientInput(e: Event) {
    const v = (e.target as HTMLInputElement).value;
    if (addPart) manager?.setAddParticipantRecipientInput(v);
    else manager?.setNewThreadRecipientInput(v);
    refreshConversations();
    // Debounced async resolve so the picker reaches a terminal resolve state
    // without an explicit Enter (Playwright fill/type dispatches `input`); the
    // `resolve_recipient` e2e reads the status without sending.
    if (resolveTimer) clearTimeout(resolveTimer);
    resolveTimer = setTimeout(() => {
      run(async () => { await manager?.resolveRecipient(); });
    }, 30);
  }
  // Recipient suggestions (conversations.md § Where logic lives → *Recipient
  // suggestions*): the row paints the finished label the manager derived with the
  // address beside it when the two differ — the shape tui paints — and a click is
  // `accept_suggestion(i)`, the Enter path run over that row's spelling (never
  // `accept_current_recipient_chip`, which commits the *typed* text and ignores `i`).
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function suggestionText(picker: any, i: number): string {
    const address = chipDisplay(picker?.suggestions?.[i]);
    const label = picker?.suggestion_displays?.[i];
    return label && label !== address ? `${label} · ${address}` : address;
  }
  function acceptSuggestion(i: number) {
    run(async () => {
      if (await manager?.acceptSuggestion(i)) await manager?.refreshListSend();
    });
  }
  function removeChip(i: number) {
    run(() => manager?.removeRecipientChip(i));
  }
  function onRecipientKeydown(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    // Resolve, then commit the resolved chip — mirrors linux on_accept.
    run(async () => {
      await manager?.resolveRecipient();
      if (manager?.acceptCurrentRecipientChip()) await manager.refreshListSend();
    });
  }

  // Compose bar.
  function setBody(v: string) {
    if (mode === 'new') run(() => manager?.setNewThreadBody(v));
    else if (selectedId) run(() => manager?.setComposeBody(selectedId, v));
  }
  function onSubject(e: Event) {
    const v = (e.target as HTMLInputElement).value;
    if (mode === 'new') run(() => manager?.setNewThreadSubject(v));
    else if (selectedId) run(() => manager?.setComposeSubject(selectedId, v));
  }
  function toggleTopic() {
    if (mode === 'new') {
      if (!newThreadPossible('topic')) return;
      const cur = newCompose?.subject_draft;
      run(() => manager?.setNewThreadSubject(cur == null ? '' : undefined));
    } else if (selectedId && controlPossible('subject')) {
      run(() => manager?.toggleTopic(selectedId));
    }
  }
  function send() {
    // The send's returned error is never dropped: `run` puts it on
    // `error-message` (a refusal is also stamped on the draft's `send_state`).
    if (mode === 'new') {
      if (newThreadPossible('send')) run(async () => { await manager?.sendNewThread(); });
    }
    else if (selectedId) {
      const answer = replySendAnswer();
      if (answer && answer.state !== 'possible') {
        if (answer.state === 'blocked') pageError = resolveLocalized(answer.reason);
        return;
      }
      run(async () => { await manager?.send(selectedId); });
    }
  }
  // `attachment-button` (a real `<input type="file">`, not a dialog-opening
  // button — Playwright drives it directly via `set_input_files`, the same
  // shape `compose-file` on the feed composer already uses). Stage each picked
  // file's bytes on the active compose draft — new-thread vs reply mirrors
  // every other compose mutator's `mode` dispatch above (`docs/goal/ui/
  // conversations.md` § Attachments: `attachment-button` row).
  async function stageAttachments(fileList: FileList | null) {
    if (!fileList || fileList.length === 0) return;
    if (mode === 'new' && !newThreadPossible('attach')) return;
    const files = Array.from(fileList);
    await run(async () => {
      for (const file of files) {
        const buf = await file.arrayBuffer();
        const bytes = new Uint8Array(buf);
        const mimeType = file.type || 'application/octet-stream';
        if (mode === 'new') {
          manager?.addNewThreadAttachment(file.name, mimeType, bytes);
        } else if (selectedId) {
          manager?.addAttachment(selectedId, file.name, mimeType, bytes);
        }
      }
    });
  }
  // `dm-reply-button` seeds the reply To line with the message's sender;
  // `dm-reply-all-button` seeds every participant but self. Both go through the
  // shared `start_reply` (sets reply_to + seeds reply_recipients on mail), then
  // the To line is editable. Off mail, start_reply just sets reply_to.
  function replyTo(msgId: string) {
    if (selectedId) run(() => manager?.startReply(selectedId, msgId, false));
  }
  function replyAll(msgId: string) {
    if (selectedId) run(() => manager?.startReply(selectedId, msgId, true));
  }
  // Remote-image reveal is the MANAGER's (render-model.md § D3): `revealRemoteImages`
  // flips the manager-owned reveal set + re-emits, so the next `threadDetail` carries
  // `RemoteImage.revealed: true` for that message and the bubble re-paints it in fetch
  // mode (`<img src>`). The page keeps no reveal dictionary of its own — the document's
  // per-block `revealed` is the single source of truth.
  function cancelReply() {
    if (selectedId) run(() => manager?.setReplyTo(selectedId, undefined));
  }
  // Editable reply "To" line (mail only — supports_recipient_selection).
  function addReplyRecipient() {
    const v = replyRecipientInput.trim();
    if (v && selectedId) {
      run(() => manager?.addReplyRecipient(selectedId, v));
      replyRecipientInput = '';
    }
  }
  function onReplyRecipientKeydown(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    addReplyRecipient();
  }
  function removeReplyRecipient(addr: string) {
    if (selectedId) run(() => manager?.removeReplyRecipient(selectedId, addr));
  }
  function removeComposeAttachment(index: number) {
    if (mode === 'new') run(() => manager?.removeNewThreadAttachment(index));
    else if (selectedId) run(() => manager?.removeAttachment(selectedId, index));
  }

  // Add-participant overlay.
  function openAddParticipant() {
    // No picker opens for a viewer the control is absent for.
    if (selectedId && controlPossible('invite')) {
      run(async () => {
        manager?.openAddParticipant(selectedId);
        await manager?.refreshContactRoster();
      });
    }
  }
  function confirmAddParticipant() { run(async () => { await manager?.confirmAddParticipant(); }); }
  function cancelAddParticipant() { run(() => manager?.cancelAddParticipant()); }

  // `recipient-picker-class` — the class of the room the new-thread picker is
  // about to create, `null` before the first chip is committed. Derived in
  // shared Rust from the committed chips and the home-nest choice
  // (`fauna_conversations::room::prospective_room_class`), exactly as every
  // other app's picker derives it.
  let newComposeRoomClass = $derived.by(() => {
    const picker = newCompose?.recipient_picker;
    if (!picker) return null;
    return roomProspectiveClass(picker.chips ?? [], !!picker.include_home_nest);
  });

  // The two pickers' staged values, and the per-member row states the editor
  // paints. Every one of them is READ BACK OUT OF THE DRAFT after each staging
  // gesture rather than tracked alongside it, so the draft stays the single
  // authority — the at-most-one-staged hand-over rule in particular is only
  // ever observed, never re-implemented (`RoomSettingsDraft`; priority #2).
  // The two `join_rule` / `history_policy` field reads are the same reads a
  // UniFFI app makes on the record; the token mapping is shared Rust's.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let roomDraftJoinRule = $derived((roomDraft as any)?.join_rule ?? 'Invite');
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let roomDraftHistoryPolicy = $derived((roomDraft as any)?.history_policy ?? 'None');
  let roomSettingsRows = $derived.by(() => {
    const id = selectedId;
    const draft = roomDraft;
    const mgr = manager;
    if (!draft || !id || !mgr) return [];
    return (detail?.participant_displays ?? []).map((_: unknown, i: number) => ({
      admin: mgr.roomSettingsAdminAt(draft, id, i),
      transfer: mgr.roomSettingsTransferStagedAt(draft, id, i),
      eligible: mgr.roomSettingsIsEligible(draft, id, i),
    }));
  });

  // ── The room policy editor (`room_settings` sub-page) ────────────────
  //
  // A PAINTER and nothing more (`conversation-rooms.md` § Implementation
  // status today): the seed, which rows either control may act on, the
  // at-most-one-staged hand-over rule, the diff and the commit order all live
  // in `fauna_conversations::RoomSettingsDraft` +
  // ── The community room's search strip (`room-search.md` § The surface) ──
  //
  // The strip is VIEW STATE on the detail (`ThreadDetail.room.search`), owned
  // by the shared manager; this page paints it and runs the three verbs.
  // Only the field's draft is local, and it goes with the strip. The page
  // never names a kind, re-sorts a row or branches on the room's class
  // (`can_search_room` is the manager's derived capability).
  let roomSearchDraft = $state('');
  let roomSearch = $derived<any>(detail?.room?.search ?? null); // eslint-disable-line @typescript-eslint/no-explicit-any
  $effect(() => {
    void selectedId;
    roomSearchDraft = '';
  });

  function toggleRoomSearch() {
    const id = selectedId;
    if (!id) return;
    roomSearchDraft = '';
    run(() => (roomSearch ? manager?.closeRoomSearch(id) : manager?.openRoomSearch(id)));
  }
  function closeRoomSearch() {
    const id = selectedId;
    if (!id || !roomSearch) return;
    roomSearchDraft = '';
    run(() => manager?.closeRoomSearch(id));
  }
  // Enter and the submit button run this one verb. A blank query is dropped by
  // the manager without a round trip; a refusal lands on `error-message`.
  function submitRoomSearch() {
    const id = selectedId;
    if (!id) return;
    const query = roomSearchDraft;
    run(async () => {
      try {
        await manager?.roomSearch(id, query);
      } catch (e) {
        pageError = t.conversations.unified.error_room_search({
          message: e instanceof Error ? e.message : String(e),
        });
      }
    });
  }
  // A hit opens through its typed `navigation` target: a message hit selects
  // the message in its stream; a post hit goes through the feed's deep-link
  // door with the room's recorded home (`resolve_post_from` on the feed page).
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  function openRoomSearchHit(hit: any) {
    const nav = hit?.navigation;
    if (nav?.Message) {
      const { thread_id, message_id } = nav.Message;
      run(() => manager?.selectThreadAndMessage(thread_id, message_id));
    } else if (nav?.Post) {
      setPendingSearchNav({
        kind: 'post',
        postId: nav.Post.post_id,
        home: nav.Post.home_nest_url ?? null,
      });
      void goto('/app/feed');
    }
  }
  // The selected message (`ThreadDetail.selected_message_id`) comes into view
  // once its bubble paints — a late arrival lights up by itself.
  $effect(() => {
    const sel = detail?.selected_message_id;
    if (!sel || typeof document === 'undefined') return;
    void detail?.messages;
    queueMicrotask(() => {
      document.querySelector('.bubble.selected')?.scrollIntoView?.({ block: 'center' });
    });
  });

  // `ConversationsManager::apply_room_settings`, reached over the wasm twins.
  // Nothing below re-derives a role rule.
  function openRoomSettings() {
    if (!selectedId) return;
    // The same refusal `run()` makes, for the same reason: seeding is a
    // snapshot READ so it needs no `run()` round trip, but a `manager?.` here
    // would no-op INVISIBLY during the manager's build window — the user
    // presses the editor's door and nothing at all happens (convention 11).
    if (!manager) {
      pageError = t.common.still_loading;
      return;
    }
    // A thread with no policy to edit seeds `null`, and the editor stays shut.
    roomDraft = manager.roomSettingsSeed(selectedId) ?? null;
    roomSettingsOpen = roomDraft !== null;
  }
  function cancelRoomSettings() {
    roomSettingsOpen = false;
    roomDraft = null;
    roomLeaveConfirm = false;
    roomRemoveConfirm = false;
  }
  // The walk-out. `room-leave-button` paints the `leave_room` answer (blocked
  // for the owner, with the hand-over as its reason); the same answer is
  // RE-ASKED here at open, not only at paint, so a dead control a driver
  // clicks anyway opens nothing.
  function openRoomLeave() {
    if (!controlPossible('leave_room')) return;
    roomLeaveConfirm = true;
  }
  function confirmRoomLeave() {
    const id = selectedId;
    cancelRoomSettings();
    // One verb; the class picks the door inside the backend. The thread stays
    // in the leaver's list, and a refusal rides the page's `error-message`.
    if (id) run(async () => { await manager?.leaveRoom(id); });
  }
  // The local remove. Absent off a rail without it (the `local_remove`
  // answer), and re-asked here at open like the walk-out. The confirm is one verb: the
  // thread leaves the manager — and the selection with it, so the page goes
  // back to the list — only once the nest answered; a refusal rides the
  // page's `error-message` and the thread stays open.
  function openRoomRemove() {
    if (!controlPossible('local_remove')) return;
    roomRemoveConfirm = true;
  }
  function confirmRoomRemove() {
    const id = selectedId;
    if (!roomRemoveConfirm) return;
    cancelRoomSettings();
    if (id) run(async () => { await manager?.removeThread(id); });
  }
  // The four staging gestures below carry no manager guard on purpose: they
  // are reachable only from inside an OPEN editor, and the editor opens only
  // where `openRoomSettings` found a manager — so `manager?.` here cannot be
  // the invisible no-op the guard above exists for. Each asks its control's
  // answer, the one its paint read.
  function stageJoinRule(e: Event) {
    const token = (e.target as HTMLSelectElement).value;
    if (roomDraft && controlPossible('set_policy')) roomDraft = manager?.roomSettingsSetJoinRule(roomDraft, token) ?? roomDraft;
  }
  function stageHistoryPolicy(e: Event) {
    const token = (e.target as HTMLSelectElement).value;
    if (roomDraft && controlPossible('set_policy'))
      roomDraft = manager?.roomSettingsSetHistoryPolicy(roomDraft, token) ?? roomDraft;
  }
  function stageAdmin(i: number) {
    const id = selectedId;
    if (roomDraft && id && controlPossible('appoint_admins'))
      roomDraft = manager?.roomSettingsToggleAdmin(roomDraft, id, i) ?? roomDraft;
  }
  function stageTransfer(i: number) {
    const id = selectedId;
    if (roomDraft && id && controlPossible('transfer_ownership'))
      roomDraft = manager?.roomSettingsToggleTransfer(roomDraft, id, i) ?? roomDraft;
  }
  // Save is ONE call. The editor must OUTLIVE it — `apply_room_settings` stops
  // at the first refusal and returns whether every edit landed, and the
  // contract is "closes only when all landed" (`ui/conversations.md`
  // § Element IDs), so a `false` leaves the editor open over the page error
  // the refusing call already painted.
  function saveRoomSettings() {
    const id = selectedId;
    const draft = roomDraft;
    if (!id || !draft || !controlPossible('set_policy')) return;
    run(async () => {
      const edits = manager?.roomSettingsEdits(draft, id);
      const allLanded = await manager?.applyRoomSettings(id, edits);
      if (allLanded) {
        roomSettingsOpen = false;
        roomDraft = null;
      }
    });
  }

  // ── The community room's controls (`ui/conversations.md` § Element IDs →
  // *The community room's three controls*, *Pending invitations*, *The room's
  // labeler set*). Painters over the shared manager: every choice, gate and
  // sentence below is a wasm twin of the Rust the other six apps call.
  const offlineGate = makeOfflineGate(offlinePossibility, connectionStatus.subscribe);

  // `room-invitation[i]` rows atop the list — absent while none stands.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let roomInvitations = $derived<any[]>(snap?.room_invitations ?? []);
  function acceptInvitation(id: number) {
    // The manager selects the room's thread on success, so the page follows it.
    run(async () => { await manager?.acceptRoomInvitation(id); });
  }
  function declineInvitation(id: number) {
    run(async () => { await manager?.declineRoomInvitation(id); });
  }

  // `recipient-picker-home-nest-toggle`: the composer's choice, read back off
  // the draft. A send founds a community room — the `room.create` ceremony,
  // never a queued append — exactly when the toggle is on and the prospective
  // class is community, so only then does the send need a nest.
  let newComposeHomeNest = $derived(!!newCompose?.recipient_picker?.include_home_nest);
  let newComposeFoundsRoom = $derived(newComposeHomeNest && newComposeRoomClass === 'Community');
  function toggleHomeNest() {
    const next = !newComposeHomeNest;
    run(() => manager?.setNewThreadHomeNest(next));
  }

  // The room's standing notice on the thread header, off the four projected
  // facts (which one speaks is decided in shared Rust).
  let roomNotice = $derived.by(() => {
    const room = detail?.room;
    if (!room) return null;
    return roomNoticeFor(
      !!room.awaiting_key,
      !!room.severance_owed,
      !!room.moderation_unverified,
      !!room.bridge_disconnected,
    );
  });

  // The editor's home-nest read, pending invitations and labeler set — each
  // painted only where the seeded draft / projected room carries it.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let roomDraftNestRead = $derived<boolean | null>((roomDraft as any)?.nest_read ?? null);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let roomDraftHasLabelers = $derived(((roomDraft as any)?.labelers ?? null) !== null);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let pendingInvites = $derived<any[]>(detail?.room?.pending_invites ?? []);
  function stageNestRead() {
    if (roomDraft && controlPossible('set_policy')) roomDraft = manager?.roomSettingsToggleNestRead(roomDraft) ?? roomDraft;
  }
  function stageLabeler(labelerId: string) {
    if (roomDraft && controlPossible('set_policy')) roomDraft = manager?.roomSettingsToggleLabeler(roomDraft, labelerId) ?? roomDraft;
  }
  // Withdrawing acts AT ONCE, outside Save's staged set (like leaving); the
  // editor stays open and the manager re-lists on success.
  function withdrawInvite(inviteeActorHex: string) {
    const id = selectedId;
    if (!id) return;
    run(async () => { await manager?.withdrawRoomInvite(id, inviteeActorHex); });
  }

  // Rename overlay.
  function openRename() {
    renameValue = detail?.label ?? '';
    renaming = true;
  }
  function confirmRename() {
    const id = selectedId;
    const v = renameValue;
    renaming = false;
    if (id) run(async () => { await manager?.renameThread(id, v); });
  }
  function cancelRename() { renaming = false; }

  // ── reactions & message delete (conversations.md § Reactions & message delete) ──
  // FaunaMls-only, capability-gated like every other affordance (never branch on
  // rail). The DOM twin of windows `DmMessageBubble` / apple's inline @State menu.
  //
  // The fixed quick-set, in the canonical order shared with every app (the e2e
  // indexes `dm-reaction-option` in THIS order) — READ FROM SHARED RUST, never re-typed
  // here: `fauna_conversations::QUICKSET_EMOJIS` over the `quicksetEmojis` wasm face, the
  // twin of the UniFFI face apple and android read (priority #2/#4 — four hand-kept copies
  // of an order that is a cross-app contract had nothing to catch them drifting; windows'
  // is the last one left, and only because its C# needs a Windows machine to compile).
  // Filled in `onMount` after `ensureWasm()`, because `wasm()` throws before then; the
  // menu that renders these is unreachable until the snapshot exists, so the empty
  // starting value is never painted.
  //
  // The fuller "more" picker is a free-entry single-emoji field (§ Rendering / picker
  // glue): "more" swaps the menu's button in place for an <input> under the SAME
  // `dm-reaction-more-button` id (*entry mode*), so any emoji is reachable — typed,
  // pasted, or from the browser's / OS's own emoji panel. The twenty-emoji shortcut grid
  // beneath it reads `fauna_conversations::MORE_GRID_EMOJIS` (filled in `onMount` like the
  // quick-set); its buttons carry NO `dm-reaction-option` id so they never inflate the
  // fixed-6 quick-set count the e2e relies on. Same toggle path for all three.
  let quickSetEmoji = $state<string[]>([]);
  let moreGridEmoji = $state<string[]>([]);

  // Per-bubble flyout state — client-local UI (the manager has no "menu open" flag),
  // keyed by `message_id` so a snapshot refresh (a fresh object each tick) doesn't
  // reset it. Only one menu open at a time (the inline `@State` shape apple uses).
  let openActionsFor = $state<string | null>(null);
  let openMoreFor = $state<string | null>(null);
  let openDeleteConfirmFor = $state<string | null>(null);
  let openRemoveConfirmFor = $state<string | null>(null);
  let openDiscardConfirmFor = $state<string | null>(null);

  function closeMessageMenus() {
    openActionsFor = null;
    openMoreFor = null;
    openDeleteConfirmFor = null;
    openRemoveConfirmFor = null;
    openDiscardConfirmFor = null;
  }
  function toggleMessageActions(msgId: string) {
    if (openActionsFor === msgId) { closeMessageMenus(); return; }
    closeMessageMenus();
    openActionsFor = msgId;
  }
  // Entry mode keeps the actions menu open — the field takes the button's place in it.
  function openMoreReactions(msgId: string) {
    openDeleteConfirmFor = null;
    openMoreFor = msgId;
  }
  // The field's first grapheme (`Intl.Segmenter`, so a ZWJ sequence or a flag is never
  // split), and whether it is an emoji — the windows field's `FirstCompleteEmoji` rule: a
  // pictograph, a regional-indicator flag or a keycap commits by itself; a letter, digit
  // or punctuation waits for Enter, so typing a word does not commit its first letter.
  const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' });
  function firstGrapheme(text: string): string | null {
    const first = graphemes.segment(text.trim())[Symbol.iterator]().next();
    return first.done ? null : first.value.segment;
  }
  function isCompleteEmoji(g: string): boolean {
    return /\p{Extended_Pictographic}|\p{Regional_Indicator}|\u20E3/u.test(g);
  }
  // `input` commits as soon as one complete emoji is in the field — the one gesture an
  // emoji panel makes. Keystrokes arrive one at a time, so a multi-code-point emoji typed
  // scalar by scalar (❤ then VS16) commits on its first scalar; Enter commits whatever
  // whole grapheme the field holds. Esc goes back to the menu.
  function commitMoreEntry(msgId: string, text: string, onEnter: boolean) {
    const first = firstGrapheme(text);
    if (first && (onEnter || isCompleteEmoji(first))) pickReaction(msgId, first);
  }
  function onMoreEntryKeydown(msgId: string, e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      commitMoreEntry(msgId, (e.currentTarget as HTMLInputElement).value, true);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      openMoreFor = null;
    }
  }
  function focusField(node: HTMLInputElement) { node.focus(); }
  function openDeleteConfirm(msgId: string) {
    closeMessageMenus();
    openDeleteConfirmFor = msgId;
  }
  function openRemoveConfirm(msgId: string) {
    closeMessageMenus();
    openRemoveConfirmFor = msgId;
  }
  function openDiscardConfirm(msgId: string) {
    closeMessageMenus();
    openDiscardConfirmFor = msgId;
  }
  // An unsent own copy (`queued_send.state == 'unsent'`; account-offline-mutation.md
  // § The unsent-changes surface, point 2) offers retry and discard in its ⋯ menu,
  // so `showUnsent` opens the ⋯ on it whatever else is offered (tui's `|| unsent`).
  // `dm-message-retry-button` — re-arm the unsent own copy through the shared
  // manager's queued-send door (a local outbox write; works with the nest down).
  // The manager re-reads the outbox itself, so the copy repaints queued.
  function retryQueuedSend(msgId: string) {
    closeMessageMenus();
    run(async () => { await manager?.retryQueuedSend(msgId); });
  }
  // `dm-message-discard-confirm-button` — delete the unsent own copy's intent
  // and take the copy out of the thread (`discard_queued_send`).
  function confirmDiscardQueuedSend(msgId: string) {
    closeMessageMenus();
    run(async () => { await manager?.discardQueuedSend(msgId); });
  }
  // The re-read edge (account-offline-mutation.md § The unsent-changes surface):
  // the generic drain tells the app nothing when it parks or sends a queued
  // message, so while a thread is open its queued own copies are re-read from
  // this device's outbox on the shared unsent tick (tui's
  // `spawn_unsent_refresh`), and the detail repaints. Stops on unmount.
  onMount(() =>
    startUnsentTick(async () => {
      if (!manager || !selectedId) return; // manager-gate-ok: background re-read tick, not a user action
      await manager.refreshUnsentSends();
      refreshConversations();
    }),
  );
  // Pick an emoji (quick-set or grid) → toggle the reaction through the shared
  // manager (resolves Add vs Remove against self for that emoji), then close. The
  // optimistic aggregate update + the wire Reaction op both live in Rust; the page
  // only supplies the picked emoji string (§ Rendering / picker glue).
  function pickReaction(msgId: string, emoji: string) {
    const id = selectedId;
    closeMessageMenus();
    if (id) run(async () => { await manager?.toggleReaction(id, msgId, emoji); });
  }
  // Tap an existing pill to toggle that reaction off/on — the same shared path.
  function togglePill(msgId: string, emoji: string) {
    const id = selectedId;
    if (id) run(async () => { await manager?.toggleReaction(id, msgId, emoji); });
  }
  // Confirm sender-only delete → the manager optimistically marks the target
  // `deleted` (the wire `Delete` op is best-effort after) and the bubble re-paints
  // the localized tombstone. Manager rejects a non-own target (defence-in-depth).
  function confirmDelete(msgId: string) {
    const id = selectedId;
    closeMessageMenus();
    if (id) run(async () => { await manager?.deleteMessage(id, msgId); });
  }
  // Confirm the local remove → the nest's copy only, never the far side's
  // (`bridged-adapter.md` § Removing bridged rows, rule 1). The bubble leaves
  // the snapshot once the nest answers; the manager refuses a message whose
  // snapshot does not say `can_remove`.
  function confirmRemove(msgId: string) {
    const id = selectedId;
    closeMessageMenus();
    if (id) run(async () => { await manager?.removeMessage(id, msgId); });
  }
  // Mark-as-spam — the live `Insert` consumer (mail-spam.md § Wire shapes). Fire-and-forget:
  // trains the sealed tier-1 model over the retained decrypted body + writes a sealed
  // training-history row (renders on the mail-spam page with per-row undo); silently
  // no-ops when the nest lacks `spam-model-sealed-at-rest` or mail isn't enabled — a
  // conversation message is client-only encrypted content the nest cannot read, so there
  // is no server-train fallback (unlike the moderation-queue server-row correction).
  function markAsSpam(msgId: string, body: string, subjectLine: string | undefined) {
    closeMessageMenus();
    run(async () => { await markMessageSpam(msgId, body, subjectLine ?? ''); });
  }
</script>

<div class="conversations" class:pushed={mode !== 'empty'}>
  <!-- ── list pane ──────────────────────────────────────────────── -->
  <section class="list-pane">
    <div class="list-top">
      <h1 data-testid={IDS.PAGE_HEADING}>{t.conversations.list.title}</h1>
      <button data-testid={IDS.NEW_CONVERSATION_BUTTON} class="icon-btn" title={t.conversations.list.new_conversation} disabled={!manager} onclick={newConversation}>+</button>
      <!-- `sortOrderLabel` is a synchronous wasm read and this button paints on the first frame, ahead of `ensureWasm()` on a reload landing here: `ready` holds it back, or `wasm()` throws in the render effect. -->
      <button data-testid={IDS.CONVERSATION_SORT} class="icon-btn" title={ready ? resolveLocalized(sortOrderLabel(snap?.sort)) : undefined} data-value={snap?.sort ?? 'LatestActivity'} onclick={cycleSort}>{'↕'}</button>
    </div>
    <input
      data-testid={IDS.CONVERSATION_SEARCH_BOX}
      class="search"
      type="text"
      placeholder={t.conversations.list.search_placeholder}
      value={snap?.search_query ?? ''}
      oninput={onSearch}
    />

    {#if !ready}
      <p class="muted">{t.common.loading}</p>
    {:else if !$identity}
      <p class="muted">{t.common.identity_required}</p>
    {:else if showEmptyState(snap?.loaded, threads.length)}
      <p class="muted">{t.conversations.list.no_conversations}</p>
    {/if}

    <!-- Pending community-room invitations, atop the conversation list below
         its own controls and ABSENT while none stands. The sentence is the
         shared `RoomInvitationSnapshot::text` (no app composes it); `role`
         rides `data-role` for the same reason the member chip's does. Accept
         is `room.accept_invite` (the manager selects the room's thread, which
         the page then shows); decline acknowledges the inbox item. -->
    {#if roomInvitations.length > 0}
      <div class="room-invitations">
        <!-- eslint-disable-next-line -->
        {#each roomInvitations as invitation, i (invitation.id)}
          <div
            data-testid={IDS.ROOM_INVITATION}
            class="room-invitation"
            data-role={roomRoleAttrToken(invitation.role)}
          >
            <span>{roomInvitationText(invitation)}</span>
            <button
              data-testid={IDS.ROOM_INVITATION_ACCEPT_BUTTON}
              class="action-btn primary"
              use:offlineGate={{ kind: 'fauna.conversations.room.accept_invite' }}
              onclick={() => acceptInvitation(invitation.id)}>{t.common.accept}</button
            >
            <button
              data-testid={IDS.ROOM_INVITATION_DECLINE_BUTTON}
              class="action-btn"
              onclick={() => declineInvitation(invitation.id)}>{t.common.decline}</button
            >
          </div>
        {/each}
      </div>
    {/if}

    <div class="rows">
      <!-- eslint-disable-next-line -->
      {#each threads as thread, i (thread.thread_id)}
        <button
          data-testid={IDS.CONVERSATION_ITEM}
          class="row"
          class:selected={thread.thread_id === selectedId}
          onclick={() => selectThread(thread.thread_id)}
        >
          {#if thread.unread_count > 0}
            <span data-testid={IDS.DM_UNREAD_INDICATOR} class="unread-dot"></span>
          {/if}
          <span data-testid={IDS.PROTOCOL_ICON} class="protocol-icon" data-bridge={thread.bridge?.id}>{protocolIconText(thread)}</span>
          <!-- The family gate's marker, only while the nest reports one for
               this room's peer (`family-safety.md` § The bridge-DM gate → *App
               affordance*): computed there, painted here, and the row still
               opens. -->
          {#if thread.guardian_state}
            <span
              data-testid={IDS.CONVERSATION_GUARDIAN_STATE}
              class="guardian-state"
              data-state={guardianStateAttrToken(thread.guardian_state)}
              >{guardianStateLabel(thread.guardian_state)}</span
            >
          {/if}
          <span class="row-text">
            <!-- Top: participant label (no testid). Bottom: the snippet preview
                 carries `dm-subject` (ui.yaml "subject display in list"), matching
                 linux list.rs — the snippet is markdown-stripped to plaintext in
                 shared `summarize`, so `**bold**` previews as `bold`, never raw. -->
            <span class="row-label">{resolveLocalized(threadLabelDisplay(thread.label))}</span>
            <span data-testid={IDS.DM_SUBJECT} class="row-snippet">{thread.snippet}</span>
          </span>
          <!-- Shared contextual last-activity formatter (today → local clock /
               Yesterday / weekday / older → date). Plain row text, no testid —
               value-formatting.md § Conversation timestamp; conversations.md
               list-row "clients must not hand-roll it"). Tagged
               `conversation-item-timestamp`, and absent while the thread has
               no activity time (`last_activity_ms` = 0, ui.yaml). -->
          {#if thread.last_activity_ms > 0}
            <span data-testid={IDS.CONVERSATION_ITEM_TIMESTAMP} class="row-time"
              >{conversationTimestamp(thread.last_activity_ms)}</span
            >
          {/if}
        </button>
      {/each}
    </div>
  </section>

  <!-- ── detail pane ────────────────────────────────────────────── -->
  <section class="detail-pane">
    {#if mode !== 'empty'}
      <button type="button" class="push-back" data-testid={IDS.CONVERSATION_DETAIL_BACK} onclick={popDetail}>‹ {t.common.back}</button>
    {/if}
    {#if displayError}<p data-testid={IDS.ERROR_MESSAGE} class="error">{displayError}</p>{/if}
    <ReportHost bind:target={reportTarget} onerror={(m) => (reportError = m)} />

    {#if mode === 'empty'}
      <p class="muted hint">{t.conversations.list.select_conversation}</p>
    {/if}

    {#if mode === 'thread' && detail}
      <!-- thread header -->
      <div data-testid={IDS.THREAD_HEADER} class="thread-header">
        <span class="thread-title">{resolveLocalized(threadLabelDisplay(detail.label))}</span>
        <span data-testid={IDS.PROTOCOL_ICON} class="protocol-icon" data-bridge={detail.bridge?.id}>{protocolIconText(detail)}</span>
        <!-- The room's class statement, read off the projected room and never
             computed here — the class is a pure function of the member set,
             derived in shared Rust (`conversation-rooms.md` § The three
             classes). ABSENT (not hidden) where the rail models no room,
             which is the goal doc's own word for it and what a driver's
             subtree prune reads.

             The driver-facing token rides `data-class`, not the CSS `class`
             attribute the cross-app contract names: on web that name is
             already the style class list. The bridge resolves `class` to
             `data-class` for exactly this reason
             (`tests/e2e-unified/web-bridge/server.py`'s `/element/attr` —
             the prefixed name wins over a same-named real attribute), so
             `get_attr("thread-room-class", "class")` reads the token here as
             it does on every other app. -->
        {#if detail.room}
          <span
            data-testid={IDS.THREAD_ROOM_CLASS}
            class="room-class"
            data-class={roomClassAttrToken(detail.room.class)}
            >{roomClassLabel(detail.room.class)}</span
          >
        {/if}
        <!-- The room's standing notice, iff one holds: which of the two facts
             speaks (awaiting-key wins), its text and its `state` token are all
             the shared `RoomNotice`'s. The token rides `data-state` like the
             guardian marker's. Never a mark on a bubble a parked record
             targets (`conversation-rooms.md` § Members verify what they paint). -->
        {#if roomNotice}
          <span
            data-testid={IDS.THREAD_ROOM_NOTICE}
            class="room-class"
            data-state={roomNoticeAttrToken(roomNotice)}
            >{roomNoticeLabel(roomNotice)}</span
          >
        {/if}
        <!-- The family gate's marker in the detail, the row's twin — the
             thread below it stays fully readable. -->
        {#if detail.guardian_state}
          <span
            data-testid={IDS.CONVERSATION_GUARDIAN_STATE}
            class="guardian-state"
            data-state={guardianStateAttrToken(detail.guardian_state)}
            >{guardianStateLabel(detail.guardian_state)}</span
          >
        {/if}
        <div class="members">
          <!-- eslint-disable-next-line -->
          {#each detail.participant_displays ?? [] as disp, i}
            <!-- The post-succession review pair renders INSIDE the chip, never
                 beside it (succession-aftermath.md § Propagation → MLS groups).
                 The pair renders only on FLAGGED members, so a flat list would
                 index marks 0..n over chips 0..m: a driver reading
                 `thread-member-unattested-mark[0]` would get the first flagged
                 member while `thread-member-chip[0]` is the first member, and
                 the two would silently disagree about who is being asked about.
                 Nesting makes a scoped read resolve as a descendant match.
                 ⚠ Remove is deliberately NOT re-rendered as its own button:
                 the chip itself IS it, exactly as `nest-trust-grant-revoke` is
                 the grant plane's Remove half. Gated on
                 `supports_membership_change` like tui's own branch — Keep
                 beside a chip that cannot remove anyone is half a ratified
                 pair. The chip carries the remove only where the shared
                 `remove_member` answer is possible — the rail models
                 membership AND the viewer's role may remove, the roles table
                 applied in shared Rust (`ThreadCapabilities::possibility`),
                 never re-derived here (`ui/conversations.md` § Errors & edge
                 cases → *Controls this person can never use*). Everywhere
                 else the remove is absent and the chip is the inert roster —
                 a label, no role, no tab stop, no handler — as a mail
                 thread's always was; the chip itself is never absent. -->
            {@const removable = ctl.removeMember.shown && !ctl.removeMember.disabled}
            <!-- The member's role on a governed room: the `role` attribute a
                 driver reads off the chip, and the localized owner/admin mark
                 in its text. `null` on a policy-less room and on every non-room
                 thread, where the chip is the bare display name. Both come
                 from shared Rust — `role` is index-parallel with the chips by
                 construction — `RoomSnapshot::members` is index-parallel with
                 `ThreadDetail::participants`, and so with these chips. -->
            {@const memberRole = (detail.room?.members ?? [])[i]?.role ?? null}
            <!-- Two branches, never one span with conditional handlers: Svelte
                 hangs a dispatching wrapper on the element for
                 `onclick={cond ? fn : undefined}` whatever `cond` says, so the
                 inert roster chip would still CARRY a click handler, and the
                 automation gate (convention 11 — `e2e-conventions.md` §
                 Implementation status today, web) would drive it as live. The
                 inert chip is a bare label with no role, tab stop or handler;
                 the removable one carries all three together. -->
            {#if removable}
            <span
              data-testid={IDS.THREAD_MEMBER_CHIP}
              class="chip removable"
              data-role={memberRole ? roomRoleAttrToken(memberRole) : undefined}
              role="button"
              tabindex="0"
              onclick={() => removeMember(i)}
              onkeydown={(e: KeyboardEvent) => {
                if (e.key !== 'Enter' && e.key !== ' ') return;
                e.preventDefault();
                removeMember(i);
              }}
            >
              {roomMemberChipText(disp, memberRole)}
              {#if memberMarks[i]}
                <span data-testid={IDS.THREAD_MEMBER_UNATTESTED_MARK} class="chip-mark"
                  >{t.conversations.detail.member_unattested_mark}</span
                >
                <!-- Keep sits INSIDE the chip (so a scoped read resolves as a
                     descendant match) and the chip is now Remove, so Keep must
                     stop the click from reaching it — otherwise answering
                     "keep this member" would also evict them, which is the
                     exact inverse of the verdict pressed. -->
                <button
                  data-testid={IDS.THREAD_MEMBER_KEEP_BUTTON}
                  class="chip-keep"
                  onclick={(e) => {
                    e.stopPropagation();
                    keepMember(memberMarks[i] as string);
                  }}
                  >{t.conversations.detail.member_keep}</button
                >
              {/if}
            </span>
            {:else}
            <span
              data-testid={IDS.THREAD_MEMBER_CHIP}
              class="chip"
              data-role={memberRole ? roomRoleAttrToken(memberRole) : undefined}
              >{roomMemberChipText(disp, memberRole)}</span
            >
            {/if}
          {/each}
        </div>
        <!-- Painted only where the viewer may add someone: the rail's
             membership is mutable AND the viewer's role may invite — the
             shared `invite` answer (`ui/conversations.md` § Errors & edge
             cases → *Controls this person can never use*); a plain member of
             a governed room is offered no Add the room would refuse. -->
        {#if ctl.invite.shown}
          <button
            data-testid={IDS.THREAD_ADD_PARTICIPANT_BUTTON}
            class="hdr-btn"
            disabled={ctl.invite.disabled}
            onclick={openAddParticipant}
          >
            {t.conversations.unified.thread_add_participant}
          </button>
        {/if}
        <!-- The policy editor's door: painted AND LIVE whenever the thread is a
             room — the walk-out lives inside it and is a plain member's verb,
             so the greying moves inside, per control (`ui/conversations.md`
             § Element IDs). Absent, like the class statement, where the rail
             models no room. -->
        {#if detail.room}
          <button
            data-testid={IDS.THREAD_ROOM_SETTINGS_BUTTON}
            class="hdr-btn"
            onclick={openRoomSettings}
          >
            {t.conversations.unified.thread_room_settings}
          </button>
        {/if}
        <!-- Painted AND LIVE iff the manager's derived `can_search_room` (a
             community-class room whose floor seats this account) — no class
             branch here (`room-search.md` § The surface). -->
        {#if detail.capabilities?.can_search_room}
          <button data-testid={IDS.ROOM_SEARCH_BUTTON} class="hdr-btn" onclick={toggleRoomSearch}>
            {t.conversations.unified.room_search}
          </button>
        {/if}
        {#if detail.capabilities?.supports_rename}
          <button data-testid={IDS.THREAD_RENAME_BUTTON} class="hdr-btn" onclick={openRename}>
            {t.conversations.unified.thread_rename}
          </button>
        {/if}
      </div>

      <!-- The room's search strip, between the header and the stream — present
           only while open (`room-search.md` § The surface). Esc closes it. -->
      {#if roomSearch}
        <div class="room-search-strip">
          <input
            data-testid={IDS.ROOM_SEARCH_FIELD}
            type="text"
            placeholder={t.conversations.unified.room_search_placeholder}
            bind:value={roomSearchDraft}
            onkeydown={(e) => {
              if (e.key === 'Enter') submitRoomSearch();
              else if (e.key === 'Escape') closeRoomSearch();
            }}
          />
          <button data-testid={IDS.ROOM_SEARCH_SUBMIT_BUTTON} class="hdr-btn" onclick={submitRoomSearch}>
            {t.common.search}
          </button>
        </div>
      {/if}

      <!-- messages stream — replaced by the result list while a submitted
           query stands (Idle = strip open, nothing submitted). Between submit
           and reply, and after a failure, the result region is blank: no
           "searching" element, no empty state (convention 14). -->
      {#if roomSearch && roomSearch.status !== 'Idle'}
        <div class="messages room-search-results">
          {#if roomSearch.status === 'Done'}
            {#if roomSearch.results.length === 0}
              <p data-testid={IDS.ROOM_SEARCH_NO_RESULTS} class="muted">{t.conversations.unified.room_search_no_results}</p>
            {/if}
            {#each roomSearch.results as hit, hi (hi)}
              <button
                data-testid={IDS.ROOM_SEARCH_RESULT_ITEM}
                data-kind={hit.kind === 'Post' ? 'post' : 'message'}
                class="bubble room-search-hit"
                onclick={() => openRoomSearchHit(hit)}
              >
                <span class="sender">{hit.pending ? t.conversations.unified.room_search_hit_pending : (hit.sender_display ?? '')}</span>
                {#if hit.sent_at_ms != null}<span class="bubble-time">{conversationTimestamp(hit.sent_at_ms)}</span>{/if}
                {#if !hit.pending}<span class="bubble-body">{hit.text}</span>{/if}
              </button>
            {/each}
          {/if}
        </div>
      {:else}
      <div class="messages">
        <!-- eslint-disable-next-line -->
        {#each detail.messages ?? [] as msg, i (msg.message_id)}
          {@const quote = quotedMessageBlock(msg.document)}
          {@const showReactions = !!caps?.supports_reactions}
          {@const showDelete = !!msg.can_delete}
          {@const showRemove = !!msg.can_remove}
          {@const showFlagSpam = !msg.is_own}
          {@const showReport = !msg.is_own && msgReportTarget(msg) !== null}
          {@const showUnsent = !!msg.is_own && msg.queued_send?.state === 'unsent'}
          {@const showActions = showReactions || showDelete || showRemove || showFlagSpam || showReport || showUnsent}
          {#if msg.subject_line}
            <div data-testid={IDS.SUBJECT_DIVIDER} class="subject-divider">{msg.subject_line}</div>
          {/if}
          <div
            data-testid={IDS.DM_MESSAGE_BUBBLE}
            class="bubble"
            class:selected={detail.selected_message_id === msg.message_id}
          >
            {#if msg.deleted}
              <!-- Tombstone (conversations.md § Reactions & message delete): a deleted
                   message collapses to a localized placeholder — body/attachments/quote/
                   reactions/⋯-actions all hidden. Mirrors windows `DmMessageBubble`'s
                   deleted bind + apple's early-return. -->
              <div data-testid={IDS.DM_MESSAGE_DELETED} class="message-deleted">{t.conversations.detail.message_deleted}</div>
              <!-- Every collapsed arm keeps the bubble's timestamp (tui's
                   `conversations/mod.rs` arms: the placeholder plus the timestamp). -->
              <span data-testid={IDS.DM_MESSAGE_TIMESTAMP} data-selected={detail.selected_message_id === msg.message_id ? 'true' : undefined} class="bubble-time">{conversationTimestamp(msg.timestamp_ms)}</span>
            {:else if msg.legal_takedown_ref}
              <!-- Legal-takedown tombstone (moderation.md § Categories & enforcement item 1):
                   the nest withheld the sealed envelope under a legal obligation, so the bubble
                   collapses (like `deleted`) to the shared localized tombstone rendered in place
                   of the (empty) body — never a blank/failed-decrypt bubble. ui.yaml
                   `dm-message-legal-takedown`, the twin of `dm-message-deleted`. Twin of
                   linux `message_bubble.rs`'s early-return + the post `QuotedPost.svelte` paint. -->
              <div data-testid={IDS.DM_MESSAGE_LEGAL_TAKEDOWN} class="message-deleted message-legal-takedown">{resolveLocalized(legalTakedownTombstone(msg.legal_takedown_ref))}</div>
              <span data-testid={IDS.DM_MESSAGE_TIMESTAMP} data-selected={detail.selected_message_id === msg.message_id ? 'true' : undefined} class="bubble-time">{conversationTimestamp(msg.timestamp_ms)}</span>
            {:else if adminBlockPaint(msg.admin_block_reason, msg.document) === 'in-place'}
              <!-- Admin-block notice (moderation.md § Admin block of a reported item):
                   the relay withheld the envelope after the admin blocked the record
                   (an empty document), so the bubble collapses (like the legal-takedown
                   tombstone above) to the shared notice. The author's own blocked message
                   keeps its body and paints the notice beside it, below the body.
                   Presentation only, no dedicated e2e id. -->
              <div class="message-deleted message-legal-takedown">{resolveLocalizedNested(adminBlockNotice(msg.admin_block_reason))}</div>
              <span data-testid={IDS.DM_MESSAGE_TIMESTAMP} data-selected={detail.selected_message_id === msg.message_id ? 'true' : undefined} class="bubble-time">{conversationTimestamp(msg.timestamp_ms)}</span>
            {:else if regionPlaceholderMsg(msg)}
              <!-- A REGION verdict (`region-blocking.md` § The blocked render): the
                   placeholder in place of the body, ahead of the family arm (tui's
                   `conversations/mod.rs` order). -->
              <RegionPlaceholder
                class="message-deleted"
                placeholder={regionPlaceholderMsg(msg)!}
                sealedNote={sealedNoteMsg(msg)}
                onreveal={() => revealContent(msg.message_id)}
              />
            {:else if isContentBlockedMsg(msg)}
              <!-- Content-policy BLOCK (a guardian floor) — a policy-naming notice
                   in place of the (sealed) body, NO reveal (family-safety.md
                   § Content policy). Checked AHEAD of the muted arm (absolute) — the
                   twin of linux `message_bubble.rs`'s early-return; renders the one
                   ui.yaml ID this pillar surfaces on the bubble. -->
              <div
                data-testid={IDS.CONTENT_POLICY_BLOCKED_NOTICE}
                data-state="blocked"
                data-source={msgRender(msg).reported ? 'reported' : undefined}
                class="message-deleted message-content-blocked"
              >{msgRender(msg).reported ? t.moderation.report.hidden_placeholder : t.family.content_blocked_notice}</div>
              {#if showAgainForMsg(msg)}
                {#each [showAgainForMsg(msg)!] as again}
                  <button
                    type="button"
                    data-testid={IDS.CONTENT_POLICY_SHOW_AGAIN_BUTTON}
                    class="message-show-again"
                    onclick={() => showAgainMsg(again.ids)}
                  >{resolveLocalized(again.label)}</button>
                {/each}
              {/if}
              {#if guardianReasonOf(msgRender(msg))}
                <!-- The guardian rule's reason, verbatim beside the frame
                     (`nest-rules.md` § The shared rule editor → *The reason is
                     the member's to read*). -->
                <div data-testid={IDS.CONTENT_POLICY_BLOCKED_REASON} class="message-deleted message-content-blocked">{guardianReasonOf(msgRender(msg))}</div>
              {/if}
            {:else if isMuted(msg) && !revealedMuted.has(msg.message_id)}
              <!-- Muted-keyword collapse (moderation.md § Muted keywords;
                   content-moderation-and-ranking.md § Q3 — Option A, per-app,
                   at-render, session-local reveal): a decrypted message whose body
                   matches the user's muted list is collapsed behind a placeholder
                   with a one-tap reveal — a hide/collapse, NOT a spam-queue flag
                   (does not touch LocalDetectionStore / merge_queue). Mirrors the
                   deleted/legal-takedown tombstone early-returns above and the
                   `load-remote-content-button` reveal gesture below. -->
              <div data-testid={IDS.DM_MESSAGE_MUTED} class="message-deleted message-muted">{t.muted_words.collapsed}</div>
              <button
                data-testid={IDS.DM_MESSAGE_MUTED_REVEAL_BUTTON}
                class="reply-btn load-remote-btn"
                onclick={() => revealMuted(msg.message_id)}
              >{t.muted_words.reveal}</button>
            {:else if isContentCollapsedMsg(msg)}
              <!-- Content-policy COLLAPSE (a viewer's own threshold, or a guardian
                   `collapse` floor) — a one-tap reveal, session-local; the floor
                   persists. The block arm's notice in `state="collapsed"` beside
                   `content-policy-collapsed-reveal-button` (ids user-approved
                   2026-10-16), the feed's twin. -->
              <div
                data-testid={IDS.CONTENT_POLICY_BLOCKED_NOTICE}
                data-state="collapsed"
                class="message-deleted message-content-collapsed"
              >{t.family.content_collapsed_notice}</div>
              {#if guardianReasonOf(msgRender(msg))}
                <div data-testid={IDS.CONTENT_POLICY_BLOCKED_REASON} class="message-deleted message-content-collapsed">{guardianReasonOf(msgRender(msg))}</div>
              {/if}
              <button
                data-testid={IDS.CONTENT_POLICY_COLLAPSED_REVEAL_BUTTON}
                class="reply-btn load-remote-btn"
                onclick={() => revealContent(msg.message_id)}
              >{t.family.content_reveal_button}</button>
            {:else}
            <div class="bubble-head">
              <span data-testid={IDS.DM_SENDER} class="sender">{msg.sender_display || addrDisplay(msg.sender)}</span>
              {#if msg.badges?.encrypted}<span data-testid={IDS.ENCRYPTED_BADGE} class="badge">{t.conversations.compose.encrypted}</span>{/if}
              {#if msg.badges?.signed}<span data-testid={IDS.SIGNED_BADGE} class="badge">{t.conversations.message.signed}</span>{/if}
              {#if msg.badges?.verified}<span data-testid={IDS.VERIFIED_BADGE} class="badge">{t.common.verified}</span>{/if}
              <!-- Per-message timestamp — the SAME shared contextual bucketer the list
                   row uses (today → local clock / Yesterday / weekday / older → date;
                   value-formatting.md § Conversation timestamp). Unifies with linux/apple's
                   bubble timestamp and adds it where web/windows/android showed none
                   (render-model.md § D5-adjacent; priorities #1/#4). -->
              <span data-testid={IDS.DM_MESSAGE_TIMESTAMP} data-selected={detail.selected_message_id === msg.message_id ? 'true' : undefined} class="bubble-time">{conversationTimestamp(msg.timestamp_ms)}</span>
              <button data-testid={IDS.DM_REPLY_BUTTON} class="reply-btn" disabled={isGated(caps?.can_send)} onclick={() => replyTo(msg.message_id)}>{t.common.reply}</button>
              {#if caps?.supports_recipient_selection}
                <button data-testid={IDS.DM_REPLY_ALL_BUTTON} class="reply-btn" onclick={() => replyAll(msg.message_id)}>{t.conversations.unified.reply_all}</button>
              {/if}
              <!-- Per-bubble ⋯ overflow — shown iff ≥1 action is available (react OR
                   own-deletable), keeping mail bubbles clean. Capability-gated, never on
                   rail (§ Architectural rules). Opens the inline dm-message-actions-menu. -->
              {#if showActions}
                <button
                  data-testid={IDS.DM_MESSAGE_ACTIONS_BUTTON}
                  class="actions-btn"
                  title={t.conversations.detail.message_actions}
                  aria-haspopup="menu"
                  aria-expanded={openActionsFor === msg.message_id}
                  onclick={() => toggleMessageActions(msg.message_id)}
                >⋯</button>
              {/if}
            </div>
            <!-- Inline ⋯ actions menu: the 6 quick-set dm-reaction-option (gated
                 supports_reactions) + dm-reaction-more-button, then the own-only
                 dm-message-delete-button. Inline (not an absolute flyout) so every id
                 attaches to a real element the Playwright driver counts — the apple
                 inline @State pattern. -->
            {#if openActionsFor === msg.message_id}
              <div data-testid={IDS.DM_MESSAGE_ACTIONS_MENU} class="actions-menu">
                {#if showUnsent}
                  <button data-testid={IDS.DM_MESSAGE_RETRY_BUTTON} class="delete-option" onclick={() => retryQueuedSend(msg.message_id)}>{t.conversations.detail.retry_send}</button>
                  <button data-testid={IDS.DM_MESSAGE_DISCARD_BUTTON} class="delete-option" onclick={() => openDiscardConfirm(msg.message_id)}>{t.conversations.detail.discard_message}</button>
                {/if}
                {#if showReactions}
                  <!-- eslint-disable-next-line -->
                  {#each quickSetEmoji as emoji, qi}
                    <button data-testid={IDS.DM_REACTION_OPTION} class="reaction-option" title={emoji} onclick={() => pickReaction(msg.message_id, emoji)}>{emoji}</button>
                  {/each}
                  {#if openMoreFor === msg.message_id}
                    <input
                      data-testid={IDS.DM_REACTION_MORE_BUTTON}
                      class="reaction-more-entry"
                      aria-label={t.conversations.detail.more_reactions}
                      placeholder={t.conversations.detail.more_reactions}
                      use:focusField
                      oninput={(e) => commitMoreEntry(msg.message_id, e.currentTarget.value, false)}
                      onkeydown={(e) => onMoreEntryKeydown(msg.message_id, e)}
                    />
                  {:else}
                    <button data-testid={IDS.DM_REACTION_MORE_BUTTON} class="reaction-more" onclick={() => openMoreReactions(msg.message_id)}>{t.conversations.detail.more_reactions}</button>
                  {/if}
                {/if}
                {#if showDelete}
                  <button data-testid={IDS.DM_MESSAGE_DELETE_BUTTON} class="delete-option" onclick={() => openDeleteConfirm(msg.message_id)}>{t.conversations.detail.delete_message}</button>
                {/if}
                {#if showRemove}
                  <button data-testid={IDS.DM_MESSAGE_REMOVE_BUTTON} class="delete-option" onclick={() => openRemoveConfirm(msg.message_id)}>{t.conversations.detail.remove_message}</button>
                {/if}
                {#if showReport}
                  <button data-testid={IDS.DM_MESSAGE_REPORT_BUTTON} class="delete-option" onclick={() => openReport(msg)}>{t.conversations.detail.report_message}</button>
                {/if}
                {#if showFlagSpam}
                  <button data-testid={IDS.DM_MESSAGE_MARK_AS_SPAM_BUTTON} class="delete-option" onclick={() => markAsSpam(msg.message_id, msg.body, msg.subject_line)}>{t.conversations.detail.mark_as_spam}</button>
                {/if}
              </div>
            {/if}
            <!-- The fuller picker's shortcut grid, beneath the entry-mode field (§ Rendering
                 / picker glue). Plain buttons WITHOUT the dm-reaction-option id so they
                 never inflate the fixed-6 quick-set count; same toggle path. -->
            {#if openActionsFor === msg.message_id && openMoreFor === msg.message_id}
              <div class="more-grid">
                <!-- eslint-disable-next-line -->
                {#each moreGridEmoji as emoji, mi}
                  <button class="grid-emoji" title={emoji} aria-label={emoji} onclick={() => pickReaction(msg.message_id, emoji)}>{emoji}</button>
                {/each}
              </div>
            {/if}
            <!-- Delete-confirm step (destructive-action gate): a title + the single
                 dm-message-delete-confirm-button. -->
            {#if openDeleteConfirmFor === msg.message_id}
              <div class="delete-confirm">
                <span class="confirm-title">{t.conversations.detail.delete_message_confirm_title}</span>
                <button data-testid={IDS.DM_MESSAGE_DELETE_CONFIRM_BUTTON} class="delete-confirm-btn" onclick={() => confirmDelete(msg.message_id)}>{t.conversations.detail.delete_message_confirm}</button>
              </div>
            {/if}
            <!-- The unsent own copy's discard confirm step: the delete two-step's shape. -->
            {#if openDiscardConfirmFor === msg.message_id}
              <div class="delete-confirm">
                <span class="confirm-title">{t.conversations.detail.discard_message_confirm_title}</span>
                <button data-testid={IDS.DM_MESSAGE_DISCARD_CONFIRM_BUTTON} class="delete-confirm-btn" onclick={() => confirmDiscardQueuedSend(msg.message_id)}>{t.conversations.detail.discard_message_confirm}</button>
              </div>
            {/if}
            <!-- The local remove's confirm step: the delete two-step's shape. -->
            {#if openRemoveConfirmFor === msg.message_id}
              <div class="delete-confirm">
                <span class="confirm-title">{t.conversations.detail.remove_message_confirm_title}</span>
                <button data-testid={IDS.DM_MESSAGE_REMOVE_CONFIRM_BUTTON} class="delete-confirm-btn" use:offlineGate={{ kind: 'fauna.bridges.conversation.messages.remove' }} onclick={() => confirmRemove(msg.message_id)}>{t.conversations.detail.remove_message_confirm}</button>
              </div>
            {/if}
            <!-- Walk the shared `RenderDocument` the conversations manager already built
                 (markdown / plaintext / inbound-HTML all collapse to one typed node tree —
                 render-model.md § D1); the body is no longer re-parsed at render time. The
                 DOM twin of linux `views/conversations/document.rs`.
                 ⚠ Inbound bodies are UNTRUSTED — remote `![]()` images render BLOCKED
                 (`<img data-remote-src… class="blocked-remote-image">`, no `src` → no network
                 fetch; html-mail.md § Security & privacy). The body paints each remote
                 image from its OWN `RemoteImage.revealed` field — the manager projects the
                 reveal set onto the document (render-model.md § D3); no per-call override. -->
            <!-- In-bubble reply-quote (render-model.md § D2 `QuotedMessage`): the manager
                 folds it into the document (prepended) when this message replies to a parent
                 loaded in the thread; hidden otherwise. Painted as a card ABOVE the body (its
                 own `dm-message-quote` element); the body `{@html}` no-ops the block. Author +
                 a parent snippet clamped to ≤ 2 lines (CSS line-clamp). DOM twin of linux
                 `document.rs build_reply_quote`. -->
            {#if quote}
              <div data-testid={IDS.DM_MESSAGE_QUOTE} class="dm-message-quote">
                <span class="quote-author">{quote.author_display}</span>
                <span class="quote-snippet">{quote.snippet}</span>
              </div>
            {/if}
            <!-- The message's content label (moderation.md § Per-row badge data path):
                 the highest-confidence of its `labels`, through the one shared pick the
                 feed card uses; an unlabeled message paints none. -->
            {#if contentLabelBadgeFor(msg.labels)}
              <ContentLabelBadge label={contentLabelBadgeFor(msg.labels) ?? ''} />
            {/if}
            <div data-testid={IDS.DM_MESSAGE_TEXT} class="bubble-body">
              {@html documentToHtml(msg.document)}
            </div>
            {#if adminBlockPaint(msg.admin_block_reason, msg.document) === 'beside' && msg.admin_block_reason && !withheldCarriesBlockNotice(msg.withheld)}
              <div class="message-deleted message-legal-takedown">{resolveLocalizedNested(adminBlockNotice(msg.admin_block_reason))}</div>
            {/if}
            <!-- The author's own message the nest withholds, matched to their queue row
                 (`MessageSnapshot.withheld`, the shared projection; moderation.md § Legal
                 takedown → App render, the fourth surface): the shared lines side by side,
                 resolved nested, and the tap opens that row's appeal in the queue. A badge
                 carrying the block notice replaces the beside-body line above. -->
            {#if msg.withheld}
              <button
                data-testid={IDS.DM_MESSAGE_WITHHELD_BADGE}
                class="reply-btn withheld-badge"
                onclick={() => appealWithheld(msg.withheld.content_id)}
              >{msg.withheld.lines.map((l: LocalizedText) => resolveLocalizedNested(l)).join(' · ')}</button>
            {/if}
            {#if documentHasBlockedRemoteImages(msg.document)}
              <button
                data-testid={IDS.LOAD_REMOTE_CONTENT_BUTTON}
                class="reply-btn load-remote-btn"
                onclick={() => { manager?.revealRemoteImages(msg.message_id); refreshConversations(); }}
              >{t.conversations.detail.load_remote_content}</button>
            {/if}
            <!-- Link-preview cards — the `LinkPreview` embed blocks the shared producer
                 appends after a bare-url paragraph (render-model.md § D4). The SAME
                 `link-preview-card` component the feed paints; the og:image loads from the
                 user's own nest blob, gated on the shared `revealed` flag (so the
                 `load-remote-content-button` above reveals body images + og:image together).
                 The fire-once resolve runs in the `$effect` above. -->
            <!-- eslint-disable-next-line -->
            {#each previewCards(msg.document) as lp (lp.url)}
              <LinkPreviewCard
                url={lp.url}
                title={lp.title}
                description={lp.description}
                imageUrl={lp.revealed && lp.image_hash ? previewBlobUrl(lp.image_hash) : null}
              />
            {/each}
            <!-- Attachments — the `Attachment` embed blocks the manager appended after the
                 body (render-model.md § D2: `attachmentBlocks(msg.document)`, no longer the
                 sibling `msg.attachments` field). Image: paint the bytes the shared
                 `attachmentBytes(blob_hash)` loader returns as an <img> from a blob URL (a
                 reactive blob URL `documentToHtml`'s `{@html}` can't produce, so it stays in
                 the template); until the bytes are loaded (a FaunaMls nest blob not yet
                 GET+decrypted, or evicted with nowhere to refill from) the DECLARED
                 placeholder under the same id — filename and size (conversations.md
                 § Attachments → Retention). `data-state` answers painted / placeholder.
                 Non-image: a file affordance carrying the filename + size, a download link
                 once the bytes resolve. Mirrors linux `document.rs build_attachment`. -->
            <!-- eslint-disable-next-line -->
            {#each attachmentBlocks(msg.document) as att, ai (att.blob_hash + ':' + ai)}
              {#if att.is_image}
                {@const url = attachmentUrl(att)}
                {#if url}
                  <!-- Provenance badge: web's own JS check over the DECRYPTED bytes
                       (media.md § C2PA provenance), the same `C2paImage` the feed paints;
                       `data-testid`/`data-state` ride `...rest` onto the <img>. -->
                  <C2paImage data-testid={IDS.DM_ATTACHMENT_IMAGE} data-state="painted" class="dm-attachment dm-attachment-image" src={url} bytes={manager?.attachmentBytes(att.blob_hash)} mimeType={att.mime_type} alt={att.filename} title={att.filename} />
                {:else}
                  <button type="button" data-testid={IDS.DM_ATTACHMENT_IMAGE} data-state="placeholder" class="dm-attachment dm-attachment-file dm-attachment-placeholder" title={att.filename} onclick={() => { placeholderLightbox = `${att.filename} · ${byteSize(att.size_bytes)}`; }}>🖼 {att.filename} · {byteSize(att.size_bytes)}</button>
                {/if}
              {:else}
                {@const url = attachmentUrl(att)}
                {#if url}
                  <a data-testid={IDS.DM_ATTACHMENT_FILE} class="dm-attachment dm-attachment-file" href={url} download={att.filename} title={att.filename}>📎 {att.filename} · {byteSize(att.size_bytes)}</a>
                {:else}
                  <span data-testid={IDS.DM_ATTACHMENT_FILE} class="dm-attachment dm-attachment-file" title={att.filename}>📎 {att.filename} · {byteSize(att.size_bytes)}</span>
                {/if}
              {/if}
            {/each}
            <!-- An own message its bridge never took (`MessageSnapshot.undelivered`, the
                 shared answer; apps/bridges.md § Phase G → When the bridge stops
                 serving): said in words under the body, which stays in view. Twin of
                 tui's `dm-message-undelivered` label (conversations.md § Element IDs). -->
            {#if msg.undelivered}
              <div data-testid={IDS.DM_MESSAGE_UNDELIVERED} class="message-undelivered">{t.conversations.unified.dm_message_undelivered}</div>
            {/if}
            <!-- An own copy of a message sent with no nest (`MessageSnapshot.queued_send`,
                 the shared projection; account-offline-mutation.md § The unsent-changes
                 surface, point 2): waiting, or not sent and why — the dm-message-undelivered
                 shape, the body still in view. Twin of tui's two labels. -->
            {#if msg.queued_send?.state === 'queued'}
              <div data-testid={IDS.DM_MESSAGE_QUEUED} class="message-undelivered">{t.conversations.unified.dm_message_queued}</div>
            {:else if msg.queued_send?.state === 'unsent'}
              <div data-testid={IDS.DM_MESSAGE_UNSENT} class="message-undelivered">{t.conversations.unified.dm_message_unsent({ reason: resolveLocalized(msg.queued_send.reason) })}</div>
            {/if}
            <!-- An own sent mail the fresh-IP warm-up is holding back
                 (`MessageSnapshot.warmup_hold`; mail-deliverability.md § Enforcement at
                 submission time): when it goes out and how many are ahead, in the shared
                 wording, which falls silent once the release has come. Twin of tui's
                 `dm-message-warmup-deferred` label. -->
            {#if msg.warmup_hold}
              {@const warmupLine = warmupDeferredText(msg.warmup_hold)}
              {#if warmupLine}
                <div data-testid={IDS.DM_MESSAGE_WARMUP_DEFERRED} class="message-undelivered">{warmupLine}</div>
              {/if}
            {/if}
            <!-- The alias a received mail message arrived on, and its label
                 (`MessageSnapshot.delivered_to`, the shared wording resolved when the
                 thread opened; mail-aliases.md § Label). Twin of tui's
                 `dm-message-delivered-to-alias` label. -->
            {#if msg.delivered_to}
              <div data-testid={IDS.DM_MESSAGE_DELIVERED_TO_ALIAS} class="message-scan-result">{msg.delivered_to}</div>
            {/if}
            <!-- A received mail message's own perimeter scan verdict
                 (`MessageSnapshot.scan_result_lines`, read when the thread opened):
                 one element, the shared lines in order. Twin of tui's
                 `dm-message-scan-result` label (mail-content-scanning.md § User
                 sees their own message's row). -->
            {#if (msg.scan_result_lines?.length ?? 0) > 0}
              <div data-testid={IDS.DM_MESSAGE_SCAN_RESULT} class="message-scan-result">{msg.scan_result_lines.map((l: LocalizedText) => resolveLocalized(l)).join(' · ')}</div>
            {/if}
            <!-- Aggregated reactions under the bubble (manager-folded
                 MessageSnapshot.reactions): emoji + count, own highlighted, tap-to-toggle
                 the same shared path. dm-reaction-pill is indexed (conversations.md
                 § Reactions & message delete). The pill round-trip is real-FaunaMls-only
                 (the mock backend sets no me_actor → toggle_reaction no-ops). -->
            {#if showReactions && (msg.reactions?.length ?? 0) > 0}
              <div class="reaction-pills">
                <!-- eslint-disable-next-line -->
                {#each msg.reactions as g, gi}
                  <button data-testid={IDS.DM_REACTION_PILL} class="reaction-pill" class:mine={g.reacted_by_me} title={`${g.emoji} ${g.count}`} onclick={() => togglePill(msg.message_id, g.emoji)}>{g.emoji} {g.count}</button>
                {/each}
              </div>
            {/if}
            {/if}
          </div>
        {/each}
      </div>
      {/if}
    {/if}

    {#if mode === 'new'}
      <!-- new-thread recipient picker -->
      <div class="recipient-picker">
        <div class="chips">
          <!-- eslint-disable-next-line -->
          {#each newCompose?.recipient_picker?.chips ?? [] as chip, i}
            <button data-testid={IDS.RECIPIENT_PICKER_CHIP} class="chip removable" onclick={() => removeChip(i)}>{chipDisplay(chip)} ×</button>
          {/each}
        </div>
        <input
          data-testid={IDS.RECIPIENT_PICKER_INPUT}
          class="input"
          type="text"
          placeholder={t.conversations.unified.recipient_picker_placeholder}
          value={newCompose?.recipient_picker?.raw_input ?? ''}
          oninput={onRecipientInput}
          onkeydown={onRecipientKeydown}
        />
        <!-- Chrome, like the empty-list line: ui.yaml gives it no id. -->
        {#if bridgeLabels}
          <p class="muted">{t.conversations.unified.recipient_picker_bridges({ bridges: bridgeLabels })}</p>
        {/if}
        <div class="suggestions">
          <!-- eslint-disable-next-line -->
          {#each newCompose?.recipient_picker?.suggestions ?? [] as _sug, i}
            <button data-testid={IDS.RECIPIENT_PICKER_SUGGESTION} class="suggestion" onclick={() => acceptSuggestion(i)}>{suggestionText(newCompose?.recipient_picker, i)}</button>
          {/each}
        </div>
        <span data-testid={IDS.RECIPIENT_RESOLVE_STATUS} data-state={newComposeResolve.token} class="resolve-status">
          {newComposeResolve.label ? resolveLocalized(newComposeResolve.label) : ''}
        </span>
        <!-- Whether the room's home nest joins it — the composer's choice,
             painted whether or not a chip is committed yet. `data-checked`
             carries the state (the `room-admin-toggle` shape); the choice
             itself is the shared draft's (`set_new_thread_home_nest`), and
             `recipient-picker-class` below follows it. -->
        <button
          data-testid={IDS.RECIPIENT_PICKER_HOME_NEST_TOGGLE}
          class="action-btn"
          data-checked={newComposeHomeNest ? 'true' : 'false'}
          onclick={toggleHomeNest}
        >
          {newComposeHomeNest
            ? t.conversations.unified.room_home_nest_yes
            : t.conversations.unified.room_home_nest_no}
        </button>
        <!-- The class of the room about to be created, stated once a chip is
             committed and before the first message goes out
             (`conversation-rooms.md` § The three classes). Derived in shared
             Rust from the committed chips and the home-nest choice — this
             only paints it. The token rides `data-class` for the same reason
             the thread header's does. -->
        {#if newComposeRoomClass}
          <span
            data-testid={IDS.RECIPIENT_PICKER_CLASS}
            class="room-class"
            data-class={roomClassAttrToken(newComposeRoomClass)}
            >{roomClassLabel(newComposeRoomClass)}</span
          >
        {/if}
        {#if (newCompose?.recipient_picker?.chips?.length ?? 0) >= 2}
          <span data-testid={IDS.GROUP_CONVERSATION_HINT} class="group-hint">{t.conversations.unified.group_conversation_hint}</span>
        {/if}
      </div>
    {/if}

    <!-- compose bar (thread + new-thread) -->
    {#if mode === 'new' || mode === 'thread'}
      {#if activeCompose}
        <div class="compose-bar">
          <!-- Editable reply "To" line — mail only (supports_recipient_selection);
               on FaunaMls the recipients ARE the group membership, so it's hidden.
               Always visible on mail (empty until a reply seeds it); removing a chip
               drops a recipient from THIS reply only. -->
          {#if mode === 'thread' && caps?.supports_recipient_selection}
            <div class="to-line">
              <span class="to-label">{t.conversations.unified.to_line_label}</span>
              <!-- eslint-disable-next-line -->
              {#each activeCompose.reply_recipients ?? [] as r, i}
                <span class="to-chip">
                  <span data-testid={IDS.DM_REPLY_RECIPIENT_CHIP}>{addrDisplay(r)}</span>
                  <button class="chip-x" data-testid={IDS.DM_REPLY_RECIPIENT_REMOVE} title={t.common.remove} onclick={() => removeReplyRecipient(addrDisplay(r))}>×</button>
                </span>
              {/each}
              <input
                data-testid={IDS.DM_REPLY_RECIPIENT_ADD}
                class="to-add"
                type="text"
                placeholder={t.conversations.unified.reply_recipient_add_placeholder}
                value={replyRecipientInput}
                oninput={(e) => (replyRecipientInput = (e.target as HTMLInputElement).value)}
                onkeydown={onReplyRecipientKeydown}
              />
            </div>
          {/if}
          {#if activeCompose.reply_to}
            <div class="reply-preview" data-testid={IDS.DM_REPLY_PREVIEW}>
              {replyPreviewText}
              <button class="link-btn" data-testid={IDS.DM_REPLY_CANCEL} onclick={cancelReply}>{t.common.cancel}</button>
            </div>
          {/if}
          <!-- eslint-disable-next-line -->
          {#each activeCompose.attachments ?? [] as att, i}
            <span class="to-chip">
              <span data-testid={IDS.DM_COMPOSE_ATTACHMENT_CHIP}>{att.filename} {byteSize(att.size_bytes)}</span>
              <button class="chip-x" data-testid={IDS.DM_COMPOSE_ATTACHMENT_REMOVE} title={t.common.remove} onclick={() => removeComposeAttachment(i)}>×</button>
            </span>
          {/each}
          {#if activeCompose.subject_draft != null}
            <input
              data-testid={IDS.SUBJECT_INPUT}
              class="input"
              type="text"
              placeholder={t.conversations.unified.topic_input_placeholder}
              value={activeCompose.subject_draft}
              oninput={onSubject}
            />
          {/if}
          <MarkdownToolbar
            value={activeCompose.body_draft ?? ''}
            onchange={setBody}
            disabled={!markdownEnabled}
            wrap={editorWrap ?? undefined}
            markersShown={composeMarkersShown}
            onToggleMarkers={() => (composeMarkersShown = !composeMarkersShown)}
          />
          <MarkdownEditor
            bind:wrapSelection={editorWrap}
            value={activeCompose.body_draft ?? ''}
            oninput={setBody}
            placeholder={t.conversations.compose.write_message}
            markdownEnabled={markdownEnabled}
            markersShown={composeMarkersShown}
            disabled={mode !== 'new' && sendBlocked}
          />
          <!-- List send (`mail-mass-mailing.md` § Composing a list message):
               present only while the compose's one mail recipient is one of the
               account's own lists. Every text is the shared manager's. -->
          {#if activeCompose.list_send}
            <div class="list-send">
              <p data-testid={IDS.DM_COMPOSE_LIST_SEND_WARNING} class="muted">{resolveLocalized(activeCompose.list_send.send_warning)}</p>
              {#if activeCompose.list_send.quota_warning}
                <p data-testid={IDS.DM_COMPOSE_LIST_QUOTA_WARNING} class="muted">{resolveLocalized(activeCompose.list_send.quota_warning)}</p>
              {/if}
              {#if activeCompose.list_send.progress}
                <p data-testid={IDS.DM_COMPOSE_LIST_SEND_PROGRESS} class="muted">{resolveLocalized(activeCompose.list_send.progress)}</p>
              {/if}
            </div>
          {/if}
          <div class="compose-actions">
            {#if mode === 'new'}
              <button data-testid={IDS.NEW_CONVERSATION_CANCEL} class="action-btn" onclick={cancelNewConversation}>{t.common.cancel}</button>
            {/if}
            <!-- A rail with no subject has no topic toggle at all (the shared
                 `subject` answer, absent there); the new-thread compose has no
                 rail yet and keeps it. -->
            {#if mode !== 'new' && (!caps || ctl.subject.shown)}
              <button data-testid={IDS.TOPIC_TOGGLE_BUTTON} class="action-btn" onclick={toggleTopic}>{t.conversations.unified.topic_toggle_add}</button>
            {:else if mode === 'new' && ntc.topic.shown}
              <!-- The new thread has no rail yet: its toggle answers the
                   shared new-thread predicate (`ntc`). -->
              <button
                data-testid={IDS.TOPIC_TOGGLE_BUTTON}
                class="action-btn"
                disabled={ntc.topic.disabled}
                title={ntc.topic.reason ? resolveLocalized(ntc.topic.reason) : undefined}
                onclick={toggleTopic}>{t.conversations.unified.topic_toggle_add}</button
              >
            {/if}
            <label
              class="action-btn attachment-field"
              class:disabled={attachBlocked}
              title={mode === 'new' && ntc.attach.reason ? resolveLocalized(ntc.attach.reason) : undefined}
            >
              {t.conversations.unified.attachment_button}{#if activeCompose.attachments?.length} ({activeCompose.attachments.length}){/if}
              <input
                data-testid={IDS.ATTACHMENT_BUTTON}
                class:disabled={attachBlocked}
                data-disabled={String(attachBlocked)}
                disabled={attachBlocked}
                title={mode === 'new' && ntc.attach.reason ? resolveLocalized(ntc.attach.reason) : undefined}
                type="file"
                multiple
                onchange={(e) => {
                  const input = e.currentTarget;
                  if (isGated(caps?.supports_attachments)) {
                    input.value = '';
                    return;
                  }
                  stageAttachments(input.files).then(() => { input.value = ''; });
                }}
              />
            </label>
            <!-- A send that founds a community room is the `room.create`
                 ceremony, so only that send needs a nest; every other send's
                 gate is the rail's own (null = no gate declared here). -->
            {#if mode === 'new' && newComposeFoundsRoom}
              <button
                data-testid={IDS.DM_SEND_BUTTON}
                class="action-btn primary"
                use:offlineGate={{ kind: 'fauna.conversations.room.create' }}
                disabled={ntc.send.disabled}
                title={ntc.send.reason ? resolveLocalized(ntc.send.reason) : undefined}
                onclick={send}>{t.common.send}</button
              >
            {:else}
              <button
                data-testid={IDS.DM_SEND_BUTTON}
                class="action-btn primary"
                class:disabled={sendBlocked}
                data-disabled={String(sendBlocked)}
                disabled={sendBlocked}
                title={mode === 'new'
                  ? (ntc.send.reason ? resolveLocalized(ntc.send.reason) : undefined)
                  : (replySend?.reason ? resolveLocalized(replySend.reason) : undefined)}
                onclick={send}>{t.common.send}</button
              >
            {/if}
          </div>
        </div>
      {/if}
    {/if}

    <!-- add-participant overlay -->
    {#if addPart}
      <div class="overlay">
        <div class="overlay-card">
          <h3>{t.conversations.unified.thread_add_participant}</h3>
          <div class="chips">
            <!-- eslint-disable-next-line -->
            {#each addPart.picker?.chips ?? [] as chip, i}
              <button data-testid={IDS.RECIPIENT_PICKER_CHIP} class="chip removable" onclick={() => removeChip(i)}>{chipDisplay(chip)} ×</button>
            {/each}
          </div>
          <input
            data-testid={IDS.RECIPIENT_PICKER_INPUT}
            class="input"
            type="text"
            placeholder={t.conversations.unified.recipient_picker_placeholder}
            value={addPart.picker?.raw_input ?? ''}
            oninput={onRecipientInput}
            onkeydown={onRecipientKeydown}
          />
          <div class="suggestions">
            <!-- eslint-disable-next-line -->
            {#each addPart.picker?.suggestions ?? [] as _sug, i}
              <button data-testid={IDS.RECIPIENT_PICKER_SUGGESTION} class="suggestion" onclick={() => acceptSuggestion(i)}>{suggestionText(addPart.picker, i)}</button>
            {/each}
          </div>
          <span data-testid={IDS.RECIPIENT_RESOLVE_STATUS} data-state={addPartResolve.token} class="resolve-status">
            {addPartResolve.label ? resolveLocalized(addPartResolve.label) : ''}
          </span>
          <div class="overlay-actions">
            <button class="action-btn" onclick={cancelAddParticipant}>{t.common.cancel}</button>
            <button data-testid={IDS.ADD_PARTICIPANT_CONFIRM} class="action-btn primary" onclick={confirmAddParticipant}>{t.common.add}</button>
          </div>
        </div>
      </div>
    {/if}

    <!-- room policy editor (`room_settings` sub-page) -->
    {#if roomSettingsOpen && roomDraft && detail}
      <!-- ⚠ This editor must OUTLIVE its own Save: the contract is "closes
           only when all landed", and `apply_room_settings` stops at the first
           refusal. A container that dismisses itself on any response is the
           wrong primitive (linux had to drop `adw::MessageDialog` for exactly
           this); the plain conditional block here closes only where
           `saveRoomSettings` says so. -->
      <div class="overlay">
        <!-- Esc cancels, like the rename overlay (no cancel id —
             `ui/conversations.md` § Element IDs). -->
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
        <div
          class="overlay-card"
          role="dialog"
          tabindex="-1"
          onkeydown={(e: KeyboardEvent) => {
            if (e.key === 'Escape') cancelRoomSettings();
          }}
        >
          <h3>{t.conversations.unified.thread_room_settings}</h3>

          <!-- A policy-less room (a bridged room) opens this editor only for
               its local remove (`RoomSettingsDraft::seed`): it has no policy,
               roles, read or labelers to show, greyed or otherwise, so only
               the walk-out and the remove are painted. -->
          {#if detail.room?.policy}
          <!-- A viewer the policy editor is absent for (the shared
               `set_policy` answer) reads the two values as plain lines where
               the pickers would sit (`ui/conversations.md` § Errors & edge
               cases → *Controls this person can never use*). -->
          {#if ctl.setPolicy.shown}
          <label class="room-row">
            <span>{t.conversations.unified.room_join_rule_label}</span>
            <select
              data-testid={IDS.ROOM_JOIN_RULE_SELECT}
              class="input"
              disabled={ctl.setPolicy.disabled}
              value={roomJoinRuleToken(roomDraftJoinRule)}
              onchange={stageJoinRule}
            >
              {#each roomJoinRuleEditorChoices() as choice}
                <option value={choice.token}>{choice.label}</option>
              {/each}
            </select>
          </label>

          <label class="room-row">
            <span>{t.conversations.unified.room_history_policy_label}</span>
            <select
              data-testid={IDS.ROOM_HISTORY_POLICY_SELECT}
              class="input"
              disabled={ctl.setPolicy.disabled}
              value={roomHistoryPolicyToken(roomDraftHistoryPolicy)}
              onchange={stageHistoryPolicy}
            >
              {#each roomHistoryPolicyEditorChoices() as choice}
                <option value={choice.token}>{choice.label}</option>
              {/each}
            </select>
          </label>
          {:else}
            <div class="room-row">
              <span>{t.conversations.unified.room_join_rule_label}</span>
              <span
                data-testid={IDS.ROOM_JOIN_RULE_LINE}
                data-value={roomJoinRuleToken(roomDraftJoinRule)}
                >{choiceLabel(roomJoinRuleEditorChoices(), roomJoinRuleToken(roomDraftJoinRule))}</span
              >
            </div>
            <div class="room-row">
              <span>{t.conversations.unified.room_history_policy_label}</span>
              <span
                data-testid={IDS.ROOM_HISTORY_POLICY_LINE}
                data-value={roomHistoryPolicyToken(roomDraftHistoryPolicy)}
                >{choiceLabel(roomHistoryPolicyEditorChoices(), roomHistoryPolicyToken(roomDraftHistoryPolicy))}</span
              >
            </div>
          {/if}

          <!-- One row per member, indexed exactly like `thread-member-chip[i]`
               so a driver's index means the same person on both. Every state
               below — staged admin, staged hand-over, and whether either
               control may act on this row at all — is READ FROM THE DRAFT
               (`roomSettingsRows`), never re-derived here: the owner's own row
               and a non-Fauna row are ineligible, and the at-most-one-staged
               hand-over rule lives in the draft too. Each list is painted only
               for a viewer whose role holds it (the shared `appoint_admins` /
               `transfer_ownership` answers); a shown list keeps one row per
               participant, the ineligible rows dead, so `[i]` stays the
               chip's index. -->
          {#if ctl.appointAdmins.shown || ctl.transferOwnership.shown}
          {#each detail.participant_displays ?? [] as disp, i}
            {@const row = roomSettingsRows[i]}
            <div class="room-row">
              <span>{disp}</span>
              {#if ctl.appointAdmins.shown}
              <button
                data-testid={IDS.ROOM_ADMIN_TOGGLE}
                class="action-btn"
                data-checked={row?.admin ? 'true' : 'false'}
                disabled={ctl.appointAdmins.disabled || !row?.eligible}
                onclick={() => stageAdmin(i)}
              >
                {row?.admin
                  ? t.conversations.unified.room_admin_yes
                  : t.conversations.unified.room_admin_no}
              </button>
              {/if}
              {#if ctl.transferOwnership.shown}
              <button
                data-testid={IDS.ROOM_OWNER_TRANSFER_BUTTON}
                class="action-btn"
                data-checked={row?.transfer ? 'true' : 'false'}
                disabled={ctl.transferOwnership.disabled || !row?.eligible}
                onclick={() => stageTransfer(i)}
              >
                {row?.transfer
                  ? t.conversations.unified.room_transfer_staged
                  : t.conversations.unified.room_transfer_mark}
              </button>
              {/if}
            </div>
          {/each}
          {/if}

          <!-- Whether the room's home nest reads it — painted only where the
               draft carries a value to stage (a community room), and STAGED:
               Save commits it as a rotation with the nest in or out. A viewer
               who may never set policy reads the same sentence as a line. -->
          {#if roomDraftNestRead !== null}
            <div class="room-row">
              {#if ctl.setPolicy.shown}
              <button
                data-testid={IDS.ROOM_NEST_READ_TOGGLE}
                class="action-btn"
                data-checked={roomDraftNestRead ? 'true' : 'false'}
                disabled={ctl.setPolicy.disabled}
                onclick={stageNestRead}
              >
                {roomDraftNestRead
                  ? t.conversations.unified.room_nest_read_yes
                  : t.conversations.unified.room_nest_read_no}
              </button>
              {:else}
              <span
                data-testid={IDS.ROOM_NEST_READ_LINE}
                data-checked={roomDraftNestRead ? 'true' : 'false'}
              >
                {roomDraftNestRead
                  ? t.conversations.unified.room_nest_read_yes
                  : t.conversations.unified.room_nest_read_no}
              </span>
              {/if}
            </div>
          {/if}

          <!-- Invitations still pending on the room, for a viewer who may
               withdraw them. The whole section is ABSENT while the nest served
               none (`pending_invites` null or empty). Text is the shared
               `RoomPendingInviteSnapshot::text`; `lapsed` rides `data-lapsed`
               (the `data-checked` shape). Withdraw is live on every row —
               serving the row IS the permission — and acts at once, outside
               Save's staged set, like leaving. -->
          {#if pendingInvites.length > 0}
            <span>{t.conversations.unified.room_pending_invites_label}</span>
            {#each pendingInvites as invite, i (invite.invitee_actor_hex)}
              <div class="room-row">
                <span
                  data-testid={IDS.ROOM_PENDING_INVITE}
                  data-lapsed={invite.lapsed ? 'true' : 'false'}
                  >{roomPendingInviteText(invite)}</span
                >
                <button
                  data-testid={IDS.ROOM_PENDING_INVITE_WITHDRAW_BUTTON}
                  class="action-btn"
                  use:offlineGate={{ kind: 'fauna.conversations.room.revoke_invite' }}
                  onclick={() => withdrawInvite(invite.invitee_actor_hex)}
                  >{t.conversations.unified.room_pending_invite_withdraw}</button
                >
              </div>
            {/each}
          {/if}

          <!-- The room's labeler set, painted only while the draft carries one
               (a community room). The rows, their staging and the in-place
               inspect view live in the component; the draft stays here. -->
          {#if roomDraftHasLabelers && manager}
            <RoomLabelerRows
              {manager}
              draft={roomDraft}
              setPolicy={ctl.setPolicy}
              ontoggle={stageLabeler}
            />
          {/if}

          <div class="overlay-actions">
            <button class="action-btn" onclick={cancelRoomSettings}>{t.common.cancel}</button>
            <!-- Absent for a member, who opens this editor to read it and to
                 leave: every staged edit behind Save is owner-or-admin work. -->
            {#if ctl.setPolicy.shown}
            <button
              data-testid={IDS.ROOM_SETTINGS_SAVE_BUTTON}
              class="action-btn primary"
              disabled={ctl.setPolicy.disabled}
              onclick={saveRoomSettings}>{t.common.save}</button
            >
            {/if}
          </div>
          {/if}

          <!-- The walk-out, below Save and OUTSIDE the staged set: the shared
               `leave_room` answer. Blocked for the owner — painted dead with
               the hand-over as its reason, the hand-over controls live above
               it — and absent where the room has no walk-out. -->
          {#if ctl.leaveRoom.shown}
          <div class="overlay-actions">
            <button
              data-testid={IDS.ROOM_LEAVE_BUTTON}
              class="action-btn"
              disabled={ctl.leaveRoom.disabled}
              title={ctl.leaveRoom.reason ? resolveLocalized(ctl.leaveRoom.reason) : undefined}
              onclick={openRoomLeave}>{t.conversations.unified.room_leave}</button
            >
            {#if ctl.leaveRoom.reason}
              <span class="muted">{resolveLocalized(ctl.leaveRoom.reason)}</span>
            {/if}
          </div>
          {/if}
          {#if roomLeaveConfirm}
            <div class="overlay-actions">
              <button class="action-btn" onclick={() => (roomLeaveConfirm = false)}
                >{t.common.cancel}</button
              >
              <button
                data-testid={IDS.ROOM_LEAVE_CONFIRM}
                class="action-btn primary"
                disabled={ctl.leaveRoom.disabled}
                use:offlineGate={{ kind: 'fauna.conversations.room.leave' }}
                onclick={confirmRoomLeave}>{t.common.leave}</button
              >
            </div>
          {/if}

          <!-- The local remove, beside the walk-out and outside the staged
               set: the shared `local_remove` answer — painted on a bridged
               room, absent on every rail without the act; its confirm is
               immediate. -->
          {#if ctl.localRemove.shown}
          <div class="overlay-actions">
            <button
              data-testid={IDS.ROOM_REMOVE_BUTTON}
              class="action-btn"
              disabled={ctl.localRemove.disabled}
              onclick={openRoomRemove}>{t.conversations.unified.room_remove}</button
            >
          </div>
          {/if}
          {#if roomRemoveConfirm && ctl.localRemove.shown}
            <div class="overlay-actions">
              <button class="action-btn" onclick={() => (roomRemoveConfirm = false)}
                >{t.common.cancel}</button
              >
              <button
                data-testid={IDS.ROOM_REMOVE_CONFIRM}
                class="action-btn primary"
                use:offlineGate={{
                  kind: 'fauna.bridges.conversation.rooms.remove',
                  disabled: ctl.localRemove.disabled,
                }}
                onclick={confirmRoomRemove}>{t.conversations.unified.room_remove_confirm}</button
              >
            </div>
          {/if}
        </div>
      </div>
    {/if}

    <!-- rename overlay -->
    {#if renaming}
      <div class="overlay">
        <div class="overlay-card">
          <h3>{t.conversations.unified.thread_rename}</h3>
          <input
            data-testid={IDS.THREAD_RENAME_FIELD}
            class="input"
            type="text"
            placeholder={t.conversations.unified.thread_rename_placeholder}
            bind:value={renameValue}
          />
          <div class="overlay-actions">
            <button class="action-btn" onclick={cancelRename}>{t.common.cancel}</button>
            <button data-testid={IDS.THREAD_RENAME_CONFIRM} class="action-btn primary" onclick={confirmRename}>{t.common.save}</button>
          </div>
        </div>
      </div>
    {/if}
  </section>
</div>

{#if placeholderLightbox}
  <Lightbox placeholder={placeholderLightbox} onclose={() => { placeholderLightbox = ''; }} />
{/if}

<style>
  .conversations { display: flex; height: calc(100vh - 3rem); gap: 0; }
  .list-pane {
    width: 320px; flex-shrink: 0; border-right: 1px solid var(--border);
    display: flex; flex-direction: column; overflow: hidden;
  }
  .list-top { display: flex; align-items: center; gap: 0.5rem; padding: 0.5rem 0.75rem; }
  .list-top h1 { font-size: 1.25rem; margin: 0; flex: 1; }
  .icon-btn {
    border: 1px solid var(--border); border-radius: 6px; background: var(--bg-surface);
    color: var(--text); cursor: pointer; padding: 0.25rem 0.6rem; font-size: 1rem;
  }
  .icon-btn:hover { background: var(--bg-hover); }
  .search {
    margin: 0 0.75rem 0.5rem; padding: 0.4rem 0.6rem; border: 1px solid var(--border);
    border-radius: 6px; background: var(--bg); color: var(--text); font-size: 0.85rem;
  }
  .rows { flex: 1; overflow-y: auto; }
  .row {
    display: flex; align-items: center; gap: 0.5rem; width: 100%; text-align: left;
    padding: 0.6rem 0.75rem; border: none; border-bottom: 1px solid var(--border);
    background: transparent; color: var(--text); cursor: pointer;
  }
  .row:hover { background: var(--bg-hover); }
  .row.selected { background: var(--bg-hover); }
  .row-text { display: flex; flex-direction: column; min-width: 0; flex: 1; }
  .row-label { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .row-snippet { font-size: 0.8rem; color: var(--text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .row-time { font-size: 0.75rem; color: var(--text-muted); flex-shrink: 0; white-space: nowrap; align-self: flex-start; }
  .unread-dot { width: 8px; height: 8px; border-radius: 50%; background: var(--accent); flex-shrink: 0; }
  .protocol-icon { flex-shrink: 0; }

  .detail-pane { flex: 1; display: flex; flex-direction: column; overflow: hidden; position: relative; padding: 0.75rem; }
  .error { color: var(--danger, #e74c3c); min-height: 1rem; font-size: 0.8rem; margin: 0 0 0.5rem; }
  .hint { margin: auto; }
  .thread-header {
    display: flex; align-items: center; gap: 0.5rem; flex-wrap: wrap;
    padding-bottom: 0.5rem; border-bottom: 1px solid var(--border); margin-bottom: 0.5rem;
  }
  .thread-title { font-weight: 700; font-size: 1.05rem; }
  .members { display: flex; gap: 0.25rem; flex-wrap: wrap; flex: 1; }
  .chip { background: var(--bg-hover); border-radius: 999px; padding: 0.1rem 0.5rem; font-size: 0.75rem; display: inline-flex; align-items: center; gap: 0.35rem; flex-wrap: wrap; }
  /* Only a membership-change-capable chip is Remove, so only that one points. */
  .chip.removable { cursor: pointer; border: none; color: inherit; font-family: inherit; }
  /* The room's class statement, on the thread header and on the new-thread
     picker alike — a quiet caption, like linux's dim caption label. */
  .room-class { font-size: 0.75rem; color: var(--text-muted); }
  .room-invitations { display: flex; flex-direction: column; gap: 0.4rem; padding: 0.4rem 0.5rem; }
  .room-invitation { display: flex; align-items: center; gap: 0.5rem; font-size: 0.85rem; }
  .room-invitation .action-btn.primary { margin-left: auto; }
  .guardian-state { font-size: 0.75rem; color: var(--text-muted); flex-shrink: 0; }
  /* One row of the room policy editor: the caption or member name takes the
     slack, the controls sit at the end. */
  .room-row { display: flex; align-items: center; gap: 0.5rem; }
  .room-row > span:first-child { flex: 1; }
  /* The post-succession review pair, INSIDE the chip it decides. The mark is a
     full sentence, so a flagged chip wraps rather than truncating the one
     explanation the owner has. */
  .chip-mark { color: var(--text-muted); }
  .chip-keep { border: 1px solid var(--border); border-radius: 6px; background: var(--bg-surface); color: var(--text); cursor: pointer; padding: 0 0.35rem; font-size: 0.75rem; }
  .hdr-btn { border: 1px solid var(--border); border-radius: 6px; background: var(--bg-surface); color: var(--text); cursor: pointer; padding: 0.2rem 0.5rem; font-size: 0.8rem; }
  .messages { flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 0.5rem; }
  .subject-divider { text-align: center; font-size: 0.75rem; color: var(--text-muted); border-top: 1px solid var(--border); padding-top: 0.4rem; }
  .bubble { background: var(--bg-surface); border: 1px solid var(--border); border-radius: 8px; padding: 0.5rem 0.6rem; }
  .bubble.selected { outline: 2px solid #f59e0b; }
  .room-search-strip { display: flex; gap: 0.4rem; padding: 0.4rem 0; }
  .room-search-strip input { flex: 1; }
  .room-search-hit { display: block; width: 100%; text-align: left; cursor: pointer; color: inherit; }
  .bubble-head { display: flex; align-items: center; gap: 0.4rem; flex-wrap: wrap; margin-bottom: 0.25rem; }
  .sender { font-family: monospace; font-size: 0.75rem; color: var(--text-muted); }
  .bubble-time { font-size: 0.75rem; color: var(--text-muted); white-space: nowrap; margin-left: auto; }
  .badge { font-size: 0.7rem; padding: 0.05rem 0.3rem; border: 1px solid var(--accent); border-radius: 4px; }
  .reply-btn { margin-left: auto; border: none; background: none; color: var(--accent); cursor: pointer; font-size: 0.75rem; }
  .bubble-body { font-size: 0.875rem; white-space: pre-wrap; }
  /* Reactions & message delete (conversations.md § Reactions & message delete). */
  .message-deleted { font-size: 0.85rem; font-style: italic; color: var(--text-muted); }
  .message-undelivered { font-size: 0.8rem; color: var(--text-muted); margin-top: 0.25rem; }
  .message-scan-result { font-size: 0.8rem; color: var(--text-muted); margin-top: 0.25rem; }
  .actions-btn {
    border: none; background: none; color: var(--text-muted); cursor: pointer;
    font-size: 1rem; line-height: 1; padding: 0 0.25rem;
  }
  .actions-btn:hover { color: var(--text); }
  /* Inline ⋯ flyout-equivalent (apple's inline @State pattern): a small bordered
     card under the bubble head with the quick-set row + more + delete. */
  .actions-menu {
    display: flex; flex-wrap: wrap; align-items: center; gap: 0.2rem;
    margin: 0.25rem 0; padding: 0.25rem 0.35rem;
    border: 1px solid var(--border); border-radius: 8px; background: var(--bg-surface);
    width: fit-content;
  }
  .reaction-option, .grid-emoji {
    border: none; background: none; cursor: pointer; font-size: 1.05rem;
    line-height: 1; padding: 0.15rem 0.25rem; border-radius: 6px;
  }
  .reaction-option:hover, .grid-emoji:hover { background: var(--bg-hover); }
  .reaction-more, .delete-option {
    border: 1px solid var(--border); border-radius: 6px; background: var(--bg);
    color: var(--text); cursor: pointer; font-size: 0.78rem; padding: 0.15rem 0.4rem;
  }
  .reaction-more:hover { background: var(--bg-hover); }
  .reaction-more-entry {
    border: 1px solid var(--accent); border-radius: 6px; background: var(--bg);
    color: var(--text); font-size: 0.9rem; padding: 0.1rem 0.4rem; width: 7rem;
  }
  .delete-option { color: var(--danger, #e74c3c); border-color: var(--danger, #e74c3c); }
  .delete-option:hover { background: rgba(231, 76, 60, 0.1); }
  .more-grid {
    display: grid; grid-template-columns: repeat(5, 1fr); gap: 0.2rem;
    margin: 0.25rem 0; padding: 0.35rem; max-width: 14rem;
    border: 1px solid var(--border); border-radius: 8px; background: var(--bg-surface);
  }
  .delete-confirm {
    display: flex; align-items: center; gap: 0.5rem;
    margin: 0.25rem 0; padding: 0.35rem 0.5rem;
    border: 1px solid var(--danger, #e74c3c); border-radius: 8px; background: var(--bg-surface);
    width: fit-content;
  }
  .confirm-title { font-size: 0.8rem; font-weight: 600; }
  .delete-confirm-btn {
    border: 1px solid var(--danger, #e74c3c); border-radius: 6px;
    background: var(--danger, #e74c3c); color: #fff; cursor: pointer;
    font-size: 0.78rem; padding: 0.2rem 0.6rem;
  }
  .reaction-pills { display: flex; flex-wrap: wrap; gap: 0.25rem; margin-top: 0.35rem; }
  .reaction-pill {
    border: 1px solid var(--border); border-radius: 999px; background: var(--bg-surface);
    color: var(--text); cursor: pointer; font-size: 0.75rem; padding: 0.1rem 0.5rem;
  }
  .reaction-pill:hover { background: var(--bg-hover); }
  .reaction-pill.mine { background: var(--accent); color: #fff; border-color: var(--accent); }
  /* In-bubble reply-quote (render-model.md § D2): an accent-bar card above the body
     with the parent author and a snippet clamped to ≤ 2 lines (the user-approved shape). */
  .dm-message-quote {
    display: flex; flex-direction: column; gap: 0.1rem;
    border-left: 3px solid var(--accent); padding: 0.15rem 0.5rem; margin-bottom: 0.3rem;
    background: var(--bg-muted, rgba(127,127,127,0.08)); border-radius: 0 4px 4px 0;
  }
  .quote-author { font-size: 0.72rem; font-weight: 600; color: var(--accent); }
  .quote-snippet {
    font-size: 0.8rem; color: var(--text-muted);
    display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-clamp: 2;
    overflow: hidden;
  }
  /* Blocked-by-default inbound remote image (no `src`): a dashed placeholder
     showing the alt text, never a fetched/broken image. The reveal button below
     loads it (html-mail.md § Rendering + § Security & privacy). */
  .bubble-body :global(img.blocked-remote-image) {
    display: inline-block; min-width: 6rem; min-height: 1.5rem; max-width: 100%;
    padding: 0.4rem 0.6rem; border: 1px dashed var(--border); border-radius: 6px;
    background: var(--bg); color: var(--text-muted); font-size: 0.78rem; font-style: italic;
  }
  .load-remote-btn { display: inline-block; margin: 0.25rem 0 0; }
  /* Rendered attachments — image painted from the shared `attachmentBytes`
     loader, or a file affordance carrying the filename + size. */
  .dm-attachment { display: block; margin-top: 0.35rem; }
  img.dm-attachment-image {
    max-width: 240px; max-height: 200px; border-radius: 6px;
    border: 1px solid var(--border); object-fit: contain;
  }
  .dm-attachment-file { font-size: 0.82rem; }
  a.dm-attachment-file { color: var(--accent); text-decoration: none; }
  a.dm-attachment-file:hover { text-decoration: underline; }
  span.dm-attachment-file { color: var(--text-muted); }
  button.dm-attachment-placeholder {
    color: var(--text-muted); background: none; border: none; padding: 0;
    font: inherit; font-size: 0.82rem; text-align: left; cursor: pointer;
  }

  .recipient-picker { display: flex; flex-direction: column; gap: 0.4rem; padding-bottom: 0.5rem; }
  .chips { display: flex; gap: 0.25rem; flex-wrap: wrap; }
  .suggestions { display: flex; flex-direction: column; }
  .suggestion { text-align: left; border: 1px solid var(--border); border-radius: 6px; background: var(--bg-surface); padding: 0.3rem 0.5rem; cursor: pointer; }
  .resolve-status { font-size: 0.78rem; color: var(--text-muted); }
  .group-hint { font-size: 0.78rem; color: var(--text-muted); }

  .compose-bar { display: flex; flex-direction: column; gap: 0.4rem; border-top: 1px solid var(--border); padding-top: 0.5rem; }
  .to-line { display: flex; align-items: center; gap: 0.3rem; flex-wrap: wrap; }
  .to-label { font-size: 0.78rem; color: var(--text-muted); font-weight: 600; }
  .to-chip { display: inline-flex; align-items: center; gap: 0.2rem; background: var(--bg-hover); border-radius: 999px; padding: 0.1rem 0.5rem; font-size: 0.75rem; }
  .chip-x { border: none; background: none; color: var(--text-muted); cursor: pointer; font-size: 0.85rem; line-height: 1; padding: 0; }
  .chip-x:hover { color: var(--danger, #e74c3c); }
  .to-add { flex: 1; min-width: 120px; padding: 0.25rem 0.5rem; border: 1px solid var(--border); border-radius: 6px; background: var(--bg); color: var(--text); font-size: 0.8rem; }
  .reply-preview { font-size: 0.78rem; color: var(--text-muted); }
  .link-btn { border: none; background: none; color: var(--accent); cursor: pointer; font-size: 0.75rem; }
  .input { padding: 0.45rem 0.6rem; border: 1px solid var(--border); border-radius: 6px; background: var(--bg); color: var(--text); font-size: 0.875rem; width: 100%; }
  .compose-actions { display: flex; gap: 0.5rem; align-items: center; }
  .action-btn { border: 1px solid var(--border); border-radius: 6px; background: var(--bg-surface); color: var(--text); cursor: pointer; padding: 0.35rem 0.7rem; font-size: 0.85rem; }
  .action-btn:hover:not(:disabled) { background: var(--bg-hover); }
  .action-btn:disabled, .action-btn.disabled { opacity: 0.45; cursor: not-allowed; pointer-events: none; }
  .action-btn.primary { background: var(--accent); color: #fff; border-color: var(--accent); margin-left: auto; }
  .attachment-field { position: relative; cursor: pointer; }
  /* Visually hidden, not display:none — stays focusable/reachable and
     Playwright's set_input_files (CDP-based) targets it regardless of
     visibility; the label wraps it so a real click anywhere on the pill
     forwards to the input natively (no JS ref/click() needed). */
  .attachment-field input[type='file'] {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    opacity: 0;
  }

  .overlay { position: absolute; inset: 0; background: rgba(0,0,0,0.35); display: flex; align-items: center; justify-content: center; }
  .overlay-card { background: var(--bg-surface); border: 1px solid var(--border); border-radius: 10px; padding: 1rem; width: 340px; max-width: 90%; display: flex; flex-direction: column; gap: 0.5rem; }
  .overlay-card h3 { margin: 0; font-size: 1rem; }
  .overlay-actions { display: flex; gap: 0.5rem; justify-content: flex-end; }

  .muted { color: var(--text-muted); padding: 0 0.75rem; }

  /* The detail's way back to the list paints only where the list is pushed
     away (compact). */
  .push-back { display: none; align-self: flex-start; margin-bottom: 0.5rem; background: none; border: none; color: var(--text-muted); cursor: pointer; padding: 0; }
  :global(html[data-layout-class='compact']) .list-pane { width: 100%; border-right: none; }
  :global(html[data-layout-class='compact']) .conversations.pushed .list-pane { display: none; }
  :global(html[data-layout-class='compact']) .conversations { flex-direction: column; }
  /* The list root keeps the detail pane's error line (convention 2), never
     its empty-state hint. */
  :global(html[data-layout-class='compact']) .conversations:not(.pushed) .detail-pane { flex: 0 0 auto; padding: 0; }
  :global(html[data-layout-class='compact']) .conversations:not(.pushed) .detail-pane .hint { display: none; }
  :global(html[data-layout-class='compact']) .push-back { display: inline-block; }
</style>
