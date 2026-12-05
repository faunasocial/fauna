// Conversations module (web) — the single SPA home for the shared (wasm)
// `ConversationsManager`. The browser twin of linux `src/conversations/`
// (`host.rs` singleton + `state.rs` thread-state serializer + `conv_backend.rs`
// inbound poll). Owns:
//
//   1. The process-wide manager singleton (`getConversationsManager`), built
//      once the actor secret is known — the secret seeds the FaunaMls
//      credential; the `<handle>@<domain>` SMTP From is a LIVE cell
//      (`setSelfAddress`, pushed by the identity-store subscription below)
//      read at send time, never baked at build (`conversations.md` § State &
//      data shape → *Self-address: live, never baked*). Both rails (SMTP
//      send+receive, FaunaMls E2E DMs) ride this one instance — one page,
//      every rail (`conversations.md` § Goal).
//   2. The reactive stores the page + e2e read off: `conversationsSnapshot`
//      (raw `manager.snapshot()` — list pane, compose, picker, add-participant)
//      and `conversationThreads` (the `data.conversation_threads` e2e rows,
//      mirroring linux `build_conversation_threads_state`).
//   3. The app-wide receive rail (`startReceivePoll`), both rails: the FaunaMls
//      (MLS DM) rail — `drainInbox` (durable inbox-apply, `api-layers.md` §
//      Inbox & Messaging layer 4) + `pollConversations` — and the SMTP receive
//      poll (`fauna.email.inbox.fetch` → client-side HPKE decrypt → ingest), the
//      web twin of `mail_sink.rs::start_inbound_poll`. The JS-side loop is forced
//      by the wasm `!Send` WS-RPC client (the async seams can't carry the
//      `Rc`-based client — `conversations.md` § Receiving into the conversations
//      view), which is also why web cannot run the shared
//      `ConversationsSession::start_receive_loop` (that `tokio::select!` loop is
//      `cfg(not(wasm32))`). So this module hand-mirrors the *arms* of that loop:
//      a 30s backstop ticker (native's `DEFAULT_CONV_POLL_SECS`) **plus** a push
//      arm off the one authenticated socket — `fauna.conversations.{channel.message,
//      welcome.received}` wake the conv rail, `fauna.mail.received` wakes the mail
//      rail — all funnelled through the one serialized receive pump (§ Receive pump).
//   4. The e2e command hook (`window.__fauna_callCommand`) routing the
//      `conversations_*` test commands to the manager's wasm test-helpers — the
//      browser twin of linux's `conversations_*` bridge commands. Inert in
//      production (only the Playwright bridge ever calls it).
//
// The mail receive cursor + dedup are session-local and the loop re-polls from
// uid 0 each launch: the manager's thread store is in-memory only, so a fresh
// launch rebuilds the mail threads by re-fetching (the manager's own seen-set
// guards double-ingest across overlapping pages). The fauna-native MLS rail does
// NOT re-walk its log that way — a sender cannot decrypt its own application
// messages, so `restoreMlsState()` (below) rehydrates the in-memory store from
// the sealed `__mls` replica before the first poll, which then resumes from the
// restored watermark. Build state: `docs/goal/behavior/devices.md`
// § Implementation status today.

import { get, writable, type Writable } from 'svelte/store';
import type { LocalizedText } from './i18n/localized';
import {
  connectionStatus,
  identity,
  onSignedInActorChange,
  reconnectTick,
  signedInIdentity,
} from './store';
import { guardSingletonBuild } from './singleton-build';
import { RestoreTails } from './restore-tail';
import { StageOneSlot, type StageOneEntry } from './stage-one';
import { registerActorScopedReset, sameActorSince } from './actorScope';
import { accountsList, accountsTabSessionMaterial } from './accounts';
import { ReceivePump, RECEIVE_PASS_CEILING_MS } from './receive-pump';
import { beginReceiveLoopForTest, markReceiveStoppedForTest } from './receive-rail-doors';
import {
  actorsServedByAnotherTab,
  draftSaveDebounceMs,
  contactOverlaysWithoutRuntime,
  ensureWasm,
  isConversationsEngineRoleRefusal,
  logMessage,
  releaseConversationsEngineRole,
  removeAccountBlock,
  setMlsResealSink,
  type LocalDetection,
  type RemoveAccountBlock,
} from './wasm';
import { recordAftermathLeg } from './succession-aftermath';
import { overlayFaces, type OverlayFace } from './contact-overlay';
import { raiseNewMessageBanners, resetMessageBanners } from './message-banner';
import {
  applySpamDisposition,
  conversationsManager,
  awaitNestConnection,
  emailInboxFetch,
  emailSentFetch,
  fetchSpamModel,
  getSpamScoringPolicy,
  mailSettingsMachine,
  onPushEvent,
  registerArchiveThreads,
  type InboxFetchReply,
} from './rpc';
import type {
  WasmConversationsManager,
  WasmFeedManager,
  WasmMailSettingsMachine,
} from '../../static/fauna_wasm.js';
// The `__fauna_callCommand` bridge below is the *single* global e2e command hook
// (one per window), so the feed-snapshot injection command rides it too — the feed
// logic stays in `./feed` (`getFeedManager` / `refreshFeed`), only its dispatch
// case lives here. Browser twin of linux's `feed_inject_posts` test-agent command.
import { feedManagerIfReady, getFeedManager, refreshFeed } from './feed';
import { registerE2eCommands } from './e2e-commands';
import { getDeviceId } from './device-id';
import {
  accountRuntimeSettled,
  accountRuntimeStarted,
  setAccountRuntimeStartExpected,
  startAccountRuntimeFor,
  stopAccountRuntime,
} from './account-runtime';
import { runAtLaterEdge } from './launch-pass';
import { countedFace, trackRpc } from './rpc-in-flight';
import { wireArchiveLinks } from './archive-links';

/** A row mirroring the manager snapshot's `ThreadSummary`, in the shape the e2e
 *  `data.conversation_threads` state reads. `message_count` / `channel_id_hex`
 *  come from `threadDetail`, mirroring linux `build_conversation_threads_state`. */
export interface ConversationThreadRow {
  thread_id: string;
  label: string;
  snippet: string;
  rail: string;
  flavor: string;
  unread_count: number;
  participant_count: number;
  message_count: number;
  participant_actor_ids: (string | null)[];
  channel_id_hex: string | null;
}

/** The `data.conversation_threads` e2e rows (the agent publishes this store). */
export const conversationThreads: Writable<ConversationThreadRow[]> = writable([]);

/** The `data.conversation_sort` e2e value: the active sort order as the bare
 *  shared-Rust spelling (`"LatestActivity"` / `"OldestFirst"` / `"Unread"`),
 *  or null before the manager exists. */
export const conversationSort: Writable<string | null> = writable(null);

/** The `data.succession_witness` report — the member side of a succession as
 *  this seat's driver saw it (what the inbound poll did with the statements it
 *  saw, what the peer-anchor harvest managed per peer, what the witness made of
 *  each identity). Rendered whole by shared Rust
 *  (`fauna_client_recovery::witness::state_json`, the same renderer tui, linux
 *  and the four FFI apps publish); the SPA neither derives the shape nor reads
 *  it. `null` until a conversations manager with a witness exists — which is
 *  what "this seat registered none" looks like on every app. */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export const successionWitness: Writable<any> = writable(null);

/** Whether the real FaunaMls backend is active (the tier_3 `test_fauna_mls_real_roundtrip`
 *  opt-in). Published as `data.conv_real_backend_active`; the action layer's
 *  `enable_real_faunamls` polls it. The browser twin of linux
 *  `conv_backend.rs::is_e2e_real_active`. */
export const convRealBackendActive: Writable<boolean> = writable(false);

/** The raw `manager.snapshot()` (threads + sort + selection + new-thread compose
 *  + add-participant overlay) the conversations page renders its list pane,
 *  compose bar, and recipient picker off — observer-driven off the snapshot, no
 *  client-side state machine (`conversations.md` § Architectural rules #1). `any`
 *  because the shape is the shared `ConversationsSnapshot` serde JSON. */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export const conversationsSnapshot: Writable<any> = writable(null);

/** How many received mail records this page's receive loop has skipped this
 *  run because they would not open under the account's current key set — the
 *  shared `ConversationsManager::unopenable_mail_count` (wasm twin
 *  `unopenableMailCount()`), read on the same refresh the snapshot rides
 *  (`refreshConversations` below). The floor arm of the page's `error-message`
 *  precedence — `ui/conversations.md` § Errors & edge cases → *A fifth truth*
 *  — ranked below every other truth and cleared only as records retire their
 *  own entry, never by an unrelated success. */
export const unopenableMailCount: Writable<number> = writable(0);

let manager: WasmConversationsManager | null = null;
let managerPromise: Promise<WasmConversationsManager> | null = null;

/** Each build's restore tail (`#lib/restore-tail`): the MLS restore and the
 *  passes ordered after it, which the build starts and does not await. */
const restoreTails = new RestoreTails<WasmConversationsManager>();

/** The conversations build's STAGE ONE, one account at a time
 *  (`account-client-lifecycle.md` § The client-side lifecycle → *The trigger
 *  fired*, decision (k); `#lib/stage-one`): the manager constructed and the
 *  account runtime asked for over it, with no connection wait. Memoized apart
 *  from `managerPromise`, because it outlives a build that fails at the
 *  connection wait — the next attempt waits again over the SAME manager and
 *  runtime, so no second engine is built in the tab. Dropped by the
 *  actor-scoped reset, by its own failure (the role's refusal included), and
 *  by any build failing AFTER the wait (`getConversationsManager`'s memo
 *  clear). */
type StageOne = StageOneEntry<WasmConversationsManager>;
const stageOne = new StageOneSlot<WasmConversationsManager>();

/** The manager this tab's local half holds — stage one's once built, which
 *  the nest may not have let the build vend yet. What the connection word and
 *  the self-address reach, so the outbox's lending stays current while the
 *  nest is away. */
function localManager(): WasmConversationsManager | null {
  return stageOne.built() ?? manager;
}

/** Whether another tab of this browser profile serves any account a sign-out
 *  would erase — every account in the registry plus the signed-in one, since
 *  `accountsClearAll` erases them all (`account-scoping.md` § Concurrent
 *  instances → *An erase refuses while a sibling serves the account*). Asked
 *  BEFORE `identity.logout()` is entered: `logout()` records the sign-out
 *  ahead of its first `await`, and a recorded sign-out is finished by the next
 *  load whatever this tab does, so a refusal has to be decided first.
 *
 *  This tab's own role is consulted, never probed (`actorsServedByAnotherTab`,
 *  over the role's holds in `fauna_mls::engine_role`, which registers a hold
 *  the moment it is granted). An unreadable registry degrades to the signed-in
 *  account alone, the same degrade-open posture the probe itself takes. */
export async function signOutBlockedByAnotherTab(): Promise<boolean> {
  const actorIds: string[] = [];
  const active = get(identity)?.actorId;
  if (active) actorIds.push(active);
  try {
    for (const entry of await accountsList()) actorIds.push(entry.actor_id);
  } catch (e) {
    logMessage('warn', 'fauna_web::conversations', `sign-out guard: account registry unreadable: ${e}`);
  }
  return (await actorsServedByAnotherTab(actorIds)).length > 0;
}

/** Whether a remove-account of `actorId` must refuse, and with which line —
 *  `'this_tab'` when it is the account this tab serves, `'other_tab'` when
 *  another tab holds its engine role, `'carry_owed'` when a retired identity's
 *  outbox is not carried to its successor yet (`fauna-wasm`'s
 *  `removeAccountBlock`).
 *  Asked before `accountsRemove`, which drops the account's secret slots. */
export async function removeAccountBlocked(actorId: string): Promise<RemoveAccountBlock> {
  return removeAccountBlock(actorId, get(identity)?.actorId);
}

/** True when this tab asked for the account's MLS-writing role and was refused —
 *  another tab of this browser profile holds it, or this embedding exposes no
 *  Web Locks manager and solitude cannot be proven (the role fails closed;
 *  `fauna_mls::engine_role` owns the posture, `conversationsManager` takes it).
 *
 *  The conversations page renders this through its `error-message` element: the
 *  losing tab must have a defined, *rendered* behaviour — never a crash, and
 *  never a silent second writer, which is the one outcome the device-owned-epoch
 *  invariant cannot survive (`account-scoping.md` § Concurrent instances →
 *  *Web*). Reusing the page's existing error element is deliberate: web owes no
 *  new surface here (as with the launch-collision chooser, "tabs *are* web's
 *  instance story"), so this needs no new ui.yaml id and no per-app divergence. */
export const engineRoleDenied: Writable<boolean> = writable(false);
// Built once and reused for the secret check — avoids churning a fresh
// wasm-bindgen machine every tick while waiting for mail to be enabled.
let settingsMachine: WasmMailSettingsMachine | null = null;
let pollStarted = false;
/** The receive poll's last manager-build failure, logged once per new reason. */
let lastPollBuildFailure: string | null = null;
// Independent paging cursors for the two server-side mailboxes the receive poll
// drains: INBOX (received) and Sent (the actor's own outbound copies, e.g. mail
// sent from an external MUA). The UIDs are per-mailbox sequences, so a shared
// cursor would skip/double-fetch — each tracks its own (mirrors linux
// `mail_sink.rs::start_inbound_poll`'s `after_uid` / `after_uid_sent`).
let afterUid = 0;
let afterUidSent = 0;

/** The logged-in user's SMTP From, `<handle>@<domain>` — empty when either
 *  isn't populated yet (the identity-refresh race right after `identity.login`,
 *  before `refreshFromServer` lands handle/domain), matching every native
 *  app's fallback (linux `app.rs`, android `ApiClient.kt`, apple
 *  `FaunaApp.swift`/`FaunaMacApp.swift`, windows `NestRpcClient.cs`) — never a
 *  synthesized `<actor-id prefix>@fauna.local` placeholder, which reads as a
 *  real (but wrong) address and previously got baked permanently into the
 *  cached `managerPromise`. `SmtpBackend::self_domain()` degrades an empty
 *  address to `"localhost"` for Message-ID composition — a safe, already-proven
 *  degenerate case (`libs/fauna-conversations/src/backends/smtp.rs`). */
function selfAddressFor(id: { handle?: string; domain?: string }): string {
  if (!id.handle || !id.domain) return '';
  return `${id.handle}@${id.domain}`;
}

/** The single shared send+receive `ConversationsManager` for the SPA. Built once
 *  the actor secret is known; the `<handle>@<domain>` SMTP From is seeded with
 *  whatever has resolved by then (possibly `''`) and kept current through the
 *  live cell (`setSelfAddress` — the identity subscription below pushes it), so
 *  a mid-race build heals instead of refusing sends until logout. Both the
 *  inbound poll below and the conversations page drive this one instance, so a
 *  composed thread and received threads share one snapshot. Rejects until an
 *  identity exists. */
/** The already-built manager, or `null` if the async build has not finished (or no
 *  identity exists yet) — the **synchronous** accessor for callers that cannot
 *  await. Today that is the Folders page's B3 join-filter (`MlsQuery`), which
 *  the folders wasm bundle calls back synchronously: with no manager yet it
 *  answers "not joined", the designed fail-safe (member rows stay hidden until
 *  the engine can actually confirm the join). Never build here — `null` is the
 *  honest answer, and the next 15s refresh re-asks. */
export function conversationsManagerIfReady(): WasmConversationsManager | null {
  // The same counted face in a test build as `getConversationsManager`'s.
  if (__FAUNA_E2E_AUTOMATION__ && manager) return countedFace(manager);
  return manager;
}

/** Re-read the `Archive` rail on the built manager — the conversations page
 *  calls it on every visit, so an import finished since login lists without a
 *  reload (`archive-import.md` § What each category becomes; tui's
 *  `App::set_page`). No manager yet, or no source registered yet, is a no-op;
 *  a failed read keeps what the last read listed. */
export function refreshArchiveThreadsIfReady(): void {
  const m = manager;
  if (!m) return;
  m.refreshArchiveThreads().then(
    () => refreshConversations(),
    (e: unknown) => logMessage('warn', 'fauna_web::conversations', `archive threads: ${e}`),
  );
}

/** Moves whenever the names a surface keyed on a person may have changed —
 *  the private contact overlay's projection moved, or the tab's manager was
 *  built or reset (`docs/goal/ui/contacts.md` § The private overlay). No
 *  observer reaches JS, so it is compared at every conversations re-read
 *  (`refreshConversations`). A page reads names inside a `$derived` that
 *  touches `$contactsRevision`. */
export const contactsRevision: Writable<number> = writable(0);
let seenOverlay: { face: OverlayFace; revision: number } | null = null;

const overlayFaceFor = overlayFaces<WasmConversationsManager>(
  (m) => m.contactOverlays() as unknown as OverlayFace,
  contactOverlaysWithoutRuntime,
);

/** The private contact overlay's face for this tab: the manager's projection,
 *  or — while the tab has no manager (still building, or it hosts no runtime:
 *  `engineRoleDenied`) — the runtime-less face, whose names are the public
 *  labels and whose Save is refused. Every surface keyed on a person reads its
 *  names here; member chips and message senders read the snapshot instead. */
export function contactOverlays(): OverlayFace {
  return overlayFaceFor(manager);
}

/** Whether a private-section editor built now is the one this tab keeps: the
 *  manager exists (this tab hosts the runtime), or the tab lost the
 *  MLS-writing role and never will (`engineRoleDenied` — the runtime-less
 *  face, whose Save is refused). Neither: the manager is still building, and
 *  an editor built on the runtime-less face now would refuse a Save this tab
 *  can make in a moment. */
export function contactOverlaysSettled(): boolean {
  return manager !== null || get(engineRoleDenied);
}

/** Bump `contactsRevision` when the face or its projection moved. */
function noteContactsRevision(): void {
  const face = contactOverlays();
  const revision = face.revision();
  if (seenOverlay?.face === face && seenOverlay.revision === revision) return;
  seenOverlay = { face, revision };
  contactsRevision.update((n) => n + 1);
}

/** Make sure this tab's account runtime is starting. It starts once the
 *  conversations build's local stage one has constructed the manager — with
 *  or without the nest (`#lib/account-runtime`, decision (k)) — and
 *  `startReceivePoll` calls this on every signed-in actor change, so a page
 *  that reads an account-plane kind (`fauna.state.backup` on the Backups page)
 *  but builds no manager itself never calls it. Fire-and-forget: the plane
 *  seams wait out the start themselves, and a tab that does not hold the
 *  MLS-writing role (the build refuses) simply stays without a runtime. */
function ensureAccountRuntime(): void {
  // Uncounted (`getConversationsManager` says why): no gesture awaits it.
  buildConversationsManager().catch(() => {});
}

// A page mounts before `startReceivePoll` first runs, so a port call can be
// ahead of the build that asks for the runtime. Until stage one has built its
// manager the signed-in account's runtime is still to come (decision (k)); a
// built stage one has asked already (`#lib/account-runtime` tracks that
// start), whether or not stage two ever reaches the nest, and a tab refused
// the role hosts none.
setAccountRuntimeStartExpected(
  (actorIdHex) =>
    stageOne.built() === null &&
    !get(engineRoleDenied) &&
    get(identity)?.actorId?.toLowerCase() === actorIdHex,
);

/** What a conversations build reads off the identity. */
type ConversationsIdentity = { secretHex: string; actorId: string; handle?: string; domain?: string };

/** Stage one's body: the wasm load, the leg-3 sink, the MLS-writing role, the
 *  manager's construction, the runtime's start and the connection word — every
 *  call local, so it runs with the nest unreachable (decision (k)). */
async function buildStageOne(
  id: ConversationsIdentity,
  entry: StageOne,
  stillThisActor: () => boolean,
  wanted: () => boolean,
): Promise<WasmConversationsManager> {
  await ensureWasm();
  // ⚠ BEFORE the manager is built, not after. Leg 3 of the succession
  // aftermath — the `__mls` re-seal — is a barrier inside the replica's own
  // `load()`, which this constructor kicks off, so a sink registered
  // afterwards would miss the pass entirely and the Recovery kit section
  // would render no leg-3 line. The other
  // five legs report through `runSuccessionAftermath`'s own callback; this is
  // the same callback, reaching the one leg that cannot be handed it.
  setMlsResealSink(recordAftermathLeg);
  // ⚠ THE MLS-WRITING ROLE, BEFORE ANY ENGINE EXISTS — taken INSIDE
  // `conversationsManager`, the wasm engine-construction path, for the same
  // reason the native role lock sits inside `SqliteStorage::open`: the role
  // must be held before anything can advance the leaf, and the shared
  // engine-construction path is the one place every writer passes through
  // (`fauna_mls::engine_role` owns the model and the fail-closed posture).
  //
  // It cannot be a gate on "sends" instead. The build ALONE writes MLS
  // state four times, most of them before returning a manager to anyone —
  // `restoreMlsState` rehydrates and re-seals the replica,
  // `foldersResumePendingRemovals` publishes crash-staged rotations (in the
  // build, or at the account runtime's edge when that comes later), and the
  // leg-3 re-seal barrier runs inside the replica's own
  // `load()`. A second tab reaching any of them has already forked the
  // ratchet, so the refusal has to land before the first of them.
  let built: WasmConversationsManager;
  try {
    built = await conversationsManager(id.secretHex, selfAddressFor(id));
  } catch (e) {
    if (!isConversationsEngineRoleRefusal(e)) throw e;
    if (!stillThisActor() || !wanted()) {
      throw new Error('conversations manager: superseded while taking the MLS-writing role');
    }
    // Log the TRANSITION, not the state: `startReceivePoll` re-attempts the
    // build on every tick (which is what lets this tab take over when the
    // holder closes), so logging unconditionally would emit one warning per
    // tick for as long as both tabs stay open.
    if (!get(engineRoleDenied)) {
      logMessage(
        'warn',
        'fauna_web::conversations',
        'MLS-writing role refused for this account (another tab holds it, or this ' +
          'embedding exposes no Web Locks manager) — running no engine in this tab',
      );
    }
    engineRoleDenied.set(true);
    // The memo clears with the rejection (the guard's `clearMemo`; this
    // entry drops itself in `StageOneSlot.enter`), so a later attempt — the
    // receive poll's next tick, or a reload after the holding tab closes —
    // can win the role instead of being served this same rejection forever.
    throw new Error('conversations manager: this account is served by another tab');
  }
  if (!stillThisActor()) {
    // The role is keyed per ACCOUNT, and the teardown released every one this
    // tab held — but a grant landing after it registered the DEPARTING
    // account's role again, locking other tabs out of an account this one has
    // left. Hand it back, unless the switch came round to this account again
    // (its build then serves under the same hold). An abandoned build (below)
    // keeps the role: it is the tab's, and its replacement writes under it.
    if (get(identity)?.actorId?.toLowerCase() !== id.actorId.toLowerCase()) {
      void releaseConversationsEngineRole(id.actorId);
    }
    // Deliberately does NOT null `managerPromise`: by now it may already hold
    // the INCOMING actor's build, and clearing it here would throw that away.
    throw new Error('conversations manager: actor changed while the manager was building');
  }
  engineRoleDenied.set(false);
  // The settle deadline's seam beside the identity one: an abandoned build
  // resolving after its replacement must not install itself over it
  // (`singleton-build.ts`).
  if (!wanted() || !stageOne.holds(entry)) {
    throw new Error('conversations manager: build abandoned by its settle deadline');
  }
  entry.built = built;
  // This tab's account runtime, over the manager just built — it registers
  // the account-plane seams on it at the store's ready edge
  // (`#lib/account-runtime`). Not awaited: the store opening must never
  // hold the conversations page back, and a failed start degrades to the
  // blob rail on its own. Asked here, in stage one, so a tab loaded with the
  // nest unreachable still hosts the runtime and its store-backed pages
  // answer from it (decision (k)).
  startAccountRuntimeFor(id.secretHex, id.actorId, built);
  // The offline outbox (`devices.md` § Offline compose): the first
  // connection word lends this tab's outbox to the manager, so a message
  // sent on a bound MLS group with no nest is queued as a plaintext intent
  // and drained — now, at the account store's ready edge and on every
  // reconnect. `connectionStatus`'s subscription below keeps it current.
  built.setConnectionState(get(connectionStatus));
  return built;
}

/** The conversations manager, for a caller that awaits it on a user's behalf
 *  — a page, a handler, a one-shot wrapper below. In a test build the await
 *  and every promise a method of the returned manager hands back are counted
 *  as in flight for the e2e barrier (`#lib/rpc-in-flight`): a handler that
 *  awaits the manager paints its outcome only once that work settles, and the
 *  work reaches the nest through wasm, never through `#lib/rpc`'s counted
 *  `call` (the web actuation sweep's `nostr-link-button` settle race,
 *  2026-11-20). The session-long loops — the receive poll and the account
 *  runtime's start — use `buildConversationsManager` and the raw `manager`
 *  instead, as `#lib/rpc`'s `callLoop` keeps the critical-alert sweep out: a
 *  counted loop would hold every barrier to its bound. A production build
 *  hands back the manager itself. */
export function getConversationsManager(): Promise<WasmConversationsManager> {
  if (!__FAUNA_E2E_AUTOMATION__) return buildRestoredConversationsManager();
  return trackRpc(() => buildRestoredConversationsManager()).then((m) => countedFace(m));
}

/** The build, then its restore tail: what every on-behalf caller is handed, so
 *  a send, a folder write or a key-package mint never seals on — or mints into
 *  — an engine whose replica has not been restored yet (`devices.md`
 *  § Cross-device MLS group-state sync, §5: a late restore clobbers
 *  post-launch engine state). While the replica read stays cut off the caller
 *  waits, as it waited on the build before the restore left it; the offline
 *  outbox's own sealing send answers retry instead
 *  (`WebMlsIntentSender::restore_settled`). */
function buildRestoredConversationsManager(): Promise<WasmConversationsManager> {
  return buildConversationsManager().then(async (m) => {
    await restoreTails.wait(m);
    // An actor switch or a memo clear inside the wait retired this build
    // (its tail returned, or its waiters were let go): never hand the
    // departing engine on — the rejection the build itself gave before the
    // restore left it.
    if (manager !== m) {
      throw new Error('conversations manager: superseded mid-restore (actor switch or retired build)');
    }
    return m;
  });
}

/** The restore tail of one conversations build (`#lib/restore-tail`): what the
 *  build used to await after installing its manager, in the same order. It
 *  works on `built` alone and re-checks `stillOurs` before each pass — a
 *  superseded build's tail returns instead of writing MLS state over its
 *  replacement's; the one call already in flight cannot be stopped.
 *
 *  Cross-device MLS group-state sync (devices.md § Cross-device MLS group-state
 *  sync): restore the openMLS `provider` + per-channel `history/<ch>` replicas and
 *  wire the device-owned-epoch gate/cursor BEFORE the first `pollConversations` —
 *  `startReceivePoll` waits on this tail before its first cycle, and the MLS pass
 *  (`pollFaunaMlsOnce`) skips while it is pending, so a push or reconnect wake
 *  cannot run it early either. So a second browser (same secret, empty local
 *  engine) reads its OWN pre-existing conversation history — which log replay can
 *  never reconstruct (own-leaf messages are not sender-decryptable) — and resumes
 *  each channel from its restored watermark. The wasm restore retries a transport
 *  fault with backoff, indefinitely (the *launch resilience* status entry), which
 *  is why this runs off the build: under the build it met the 45 s settle
 *  deadline, and a launch outage longer than that killed the build. A permanent
 *  failure is logged + swallowed, leaving the tab single-device; the wasm save
 *  gate stays closed until a restore *succeeds*, so a later `saveMlsState` can't
 *  clobber the real nest-stored replica. */
async function restoreTail(
  id: ConversationsIdentity,
  built: WasmConversationsManager,
  stillOurs: () => boolean,
): Promise<void> {
  try {
    await built.restoreMlsState();
    if (stillOurs()) refreshConversations();
  } catch (e) {
    logMessage('warn', 'fauna_web::conversations', `restore mls state failed: ${e}`);
  }
  if (!stillOurs()) return;
  // Launch-time crash recovery for interrupted folder member removals
  // (`FoldersAuthor::resume_pending_removals`) — web's leg of the same call linux
  // drives from `conv_backend.rs` and apple/android/windows inherit from the
  // `fauna-ffi` session factory. It makes rotate-on-removal's forward-secrecy
  // guarantee actually complete after a crash between the staged rotation and its
  // publish (`mls-group-key-material.md` § M2 Rotate-on-removal).
  //
  // Ordering is load-bearing: it runs AFTER `restoreMlsState`, because the removal
  // gate IS the backend and the restore is what injects its `CommitGate` — resuming
  // earlier would see `NoGate` and defer every gated sentinel to the next launch. A
  // tab reload between a sentinel write and its send is precisely how web poisons one
  // (`persist_group_state` is a no-op on wasm), so web is the plane that needs this
  // most. Logged + swallowed: a stuck removal must not stop the page opening.
  //
  // ⚠ And it needs a SECOND edge: the folder-key custody it reads rests in the
  // account runtime the build's stage one started, which nothing here awaits. So the pass
  // runs at whichever edge is later (`#lib/launch-pass`) — in line when the
  // runtime has started, else once its start settles, beside the receive
  // poll, without holding the manager back. It used to run here regardless,
  // fail "the account runtime is not running" on every launch the runtime
  // lost the race, and leave the removed member keyed until one that won. The
  // same wasm call re-runs the foreign-home seed `restoreMlsState` ran over
  // that same unreadable custody.
  //
  // The recording device (the same id `foldersServeSet` passes) also resumes an
  // interrupted served-set walk in the same pass (`webdav-server.md` § Key model (c)).
  await runAtLaterEdge({
    started: accountRuntimeStarted,
    settled: accountRuntimeSettled,
    stillWanted: stillOurs,
    pass: async () => {
      try {
        const resumed = await built.foldersResumePendingRemovals(
          id.secretHex,
          getDeviceId(id.actorId),
        );
        // Logged every launch, zero included: the line is the witness that
        // the pass ran at all, which a swallowed failure used to hide for
        // as long as nobody read the console (`test_web_boot_effect_loop.py`).
        logMessage(
          'info',
          'fauna_web::conversations',
          `folders: launch pass ran — ${resumed} crash-staged member removal(s) resumed`,
        );
      } catch (e) {
        logMessage(
          'warn',
          'fauna_web::conversations',
          `folders: resume pending removals failed at launch: ${e}`,
        );
      }
    },
    skipped: (why) =>
      logMessage('warn', 'fauna_web::conversations', `folders: launch pass skipped — ${why}`),
  });
  if (!stillOurs()) return;
  // The `Archive` rail (`archive-import.md` § What each category becomes):
  // the imported archives' threads, read from the archive folders whose keys
  // rest in the account runtime — so registered and first read at the later
  // of the two edges, like the folder pass above. The conversations page
  // re-reads on every visit (`refreshArchiveThreadsIfReady`). Not awaited: a
  // read failing must never hold the page back.
  void runAtLaterEdge({
    started: accountRuntimeStarted,
    settled: accountRuntimeSettled,
    stillWanted: stillOurs,
    pass: async () => {
      try {
        await registerArchiveThreads(id.secretHex, built, getDeviceId(id.actorId));
        await built.refreshArchiveThreads();
        refreshConversations();
      } catch (e) {
        logMessage('warn', 'fauna_web::conversations', `archive threads: ${e}`);
      }
      // Phase two's links (`archive-import.md` § Linking and merging): the
      // backend's archive-signal sink over the same seam, driven once and
      // then on `#lib/archive-links`' tick. Its own try: a failed link
      // wiring must not cost the rail, nor the rail the links.
      if (!stillOurs()) return;
      try {
        await wireArchiveLinks(id.secretHex, built, getDeviceId(id.actorId));
      } catch (e) {
        logMessage('warn', 'fauna_web::conversations', `archive links: ${e}`);
      }
    },
    skipped: (why) =>
      logMessage('warn', 'fauna_web::conversations', `archive threads skipped — ${why}`),
  });
  // Login-time key-package replenish (the one-time pool + the mandatory
  // last-resort KP), so peers can add us after the pool drains — the SAME
  // manager surface linux (`conv_backend.rs` login task) and windows
  // (`mgr.EnsureKeypackages`) drive; the settings page's manual "refresh keys"
  // reuses it (devices.md § Cross-device MLS group-state sync, slice 6 — the
  // legacy standalone `mls_init_engine` plane is retired). Best-effort +
  // idempotent, off the builder's critical path. Ordering matters twice on
  // web (in-memory engine, the nest replica IS the persistence): mint AFTER
  // the restore (into the restored provider, not a to-be-replaced one), and
  // schedule the replica save right after so the fresh private init keys
  // survive a reload — an unsaved mint would leave peers holding key packages
  // whose init keys no longer exist anywhere.
  // The chain outlives the tail, so it checks too — the build has settled by
  // then and stays wanted, but a switch can still land between the two mints.
  void built
    .ensureKeypackages(KEYPACKAGE_TARGET)
    .then(() => (stillOurs() ? built.ensureLastResortKeypackage() : undefined))
    .then(() => scheduleMlsSave())
    .catch((e) => {
      logMessage('warn', 'fauna_web::conversations', `login keypackage replenish failed: ${e}`);
    });
}

/** The memoized build behind `getConversationsManager`, uncounted — for the
 *  session-long callers named there. */
function buildConversationsManager(): Promise<WasmConversationsManager> {
  if (managerPromise) return managerPromise;
  const id = get(identity);
  if (!id?.secretHex) {
    return Promise.reject(new Error('conversations manager: no identity yet'));
  }
  // The identity seam ahead of the module-state write below (`actorScope.ts`):
  // this builder awaits the role lock, the wasm build and several MLS passes,
  // so a switch has plenty of room to land inside it — and
  // `resetConversationsManager`, which only nulls `manager`/`managerPromise`/`stageOne`,
  // cannot stop a build already in flight from assigning the departing actor's
  // manager over the incoming actor's.
  const stillThisActor = sameActorSince();
  // Set by the build once it has passed the connection wait: the memo clear
  // then retires stage one with it (decision (k): a failure AT the wait keeps
  // stage one, a failure after it retires the whole build).
  let pastTheWait = false;
  let ownStageOne: StageOne | null = null;
  const build = async (stillWanted: () => boolean): Promise<WasmConversationsManager> => {
    // STAGE ONE — local, never waits for the socket (`buildStageOne`): reused
    // when an earlier attempt for this account built it and failed only at
    // the connection wait.
    const local = stageOne.enter(id.actorId.toLowerCase(), (entry) =>
      buildStageOne(id, entry, stillThisActor, stillWanted),
    );
    ownStageOne = local;
    const built = await local.promise;
    // STAGE TWO opens with the connection wait. Its throw leaves stage one in
    // place for the receive poll's next tick.
    await awaitNestConnection(id.secretHex);
    if (!stillThisActor()) {
      throw new Error('conversations manager: actor changed while waiting for the nest');
    }
    if (!stillWanted()) {
      throw new Error('conversations manager: build abandoned by its settle deadline');
    }
    pastTheWait = true;
    // Installed ahead of the restore tail, which works on `built` alone. The
    // build itself resolves right after it STARTS that tail (below): the tail's
    // restore stays pending for as long as the replica read meets a transport
    // fault, which no settle deadline may cut short. Whoever needs a RESTORED
    // engine waits on the tail instead (`restoreTails`): the receive rail
    // before any MLS pass, and `getConversationsManager`, the getter every
    // caller acting on the user's behalf goes through.
    manager = built;
    // The private overlay's face is this manager's from now: open pages
    // re-read their names and build their editor over it.
    noteContactsRevision();
    // ⚠ FROM HERE ON THE BUILD WORKS ON `built`, NEVER ON `manager`, AND
    // RE-CHECKS BOTH SEAMS BEFORE EACH PASS. Every pass below writes MLS state —
    // the restore re-seals the replica, the folder passes publish, the mint
    // grows the key-package pool — and each is an await a switch or the settle
    // deadline can land inside. After either, the slot may hold ANOTHER build
    // (the incoming actor's, or this abandoned one's replacement), and a tail
    // reading `manager.` would run its passes on that one. Nor does this build
    // hold the role for them any more: a switch released it, and an abandonment
    // put a second engine for this account in this same tab. The one call
    // already in flight cannot be stopped; the next one can.
    const stillOurs = (): boolean => stillThisActor() && stillWanted();
    // Draft-persistence v2 (file-sync.md § Drafts Sync): restore the owner's
    // persisted conversations drafts once, before any save can run — so the
    // composer's in-progress drafts survive an app restart and appear on the
    // user's other devices. NOT awaited: the shared `DraftsSync` retries a
    // launch read lost to the transport for minutes (`conversation-drafts.md`
    // § Persistence, *A launch load lost to the transport is retried*), and a
    // build held that long would trip its settle deadline. Landing late is safe
    // on this rail because its restore FILLS — it never overwrites what the user
    // typed meanwhile — and a reply for a departed actor is dropped by the
    // manager's identity epoch. The save gate stays closed until a restore
    // *succeeds*, so no save can clobber an unread (incl. undecryptable) blob.
    built.restoreDrafts().then(
      () => refreshConversations(),
      (e: unknown) => logMessage('warn', 'fauna_web::conversations', `restore drafts failed: ${e}`),
    );
    // THE RESTORE TAIL — started here, NOT awaited by the build (`#lib/restore-tail`
    // says why). Its settling is what the receive rail and every on-behalf caller
    // wait for, so the order below is unchanged from when the build awaited it.
    void restoreTails.begin(built, () => restoreTail(id, built, stillOurs));
    return built;
  };
  // The engine-role refusal above already clears the memo, with the reasoning
  // that generalizes to EVERY way this build can fail: "so a later attempt can
  // win … instead of being served this same rejection forever". A promise memo
  // caches a rejection as durably as a value, and this builder has many more
  // failure paths than the role lock — `ensureWasm()`, the manager
  // construction, `restoreMlsState`, the folder passes. Without this any one of
  // them leaves conversations permanently unbuildable for the page's life, and
  // the actor-scoped drop cannot save it (it runs on an identity CHANGE, not on
  // the same actor re-entering the route). `=== guarded` is what keeps the
  // actor-changed throw from clearing a slot the drop has since refilled with
  // the INCOMING actor's build — the hazard that throw's own comment names,
  // and why it deliberately does not clear by hand. Pinned by
  // `singleton-build-memo-contract.test.ts`.
  //
  // ⚠ AND THE OTHER HALF, which none of the above reaches: a build that never
  // SETTLES is memoized exactly as durably as a rejected one, and `.catch`
  // never fires for a promise with no terminal state. This is among the longest
  // builds in the SPA — the role lock, the connection wait — so it has many wasm
  // task-deaths to lose its own deadlines to. (The MLS restore and the folder
  // passes no longer ride it: the restore stays pending through a replica
  // outage by design, so it runs as the restore tail, under no deadline.) `guardSingletonBuild`
  // adds the external 45 s settle deadline that survives the task's death and
  // routes into this same clear — and hands the build the `stillWanted` its
  // tail checks, because a deadline can abandon a build it cannot stop.
  const guarded = guardSingletonBuild('conversations manager', build, () => {
    // A build that failed AFTER the connection wait retires its stage one too
    // (decision (k)); one that failed at the wait or before keeps it, so the
    // next attempt reuses the same manager and runtime.
    if (pastTheWait) stageOne.retire(ownStageOne);
    if (managerPromise !== guarded) return;
    managerPromise = null;
    if (manager) restoreTails.abandon(manager);
    // Retract the slot with the memo (`feed.ts` says why) — and here it has
    // teeth: this build installs BEFORE its long tail, so it is the one most
    // likely abandoned after installing, and `startReceivePoll` rebuilds only
    // on an empty slot. Left filled, the receive rail would pump the abandoned
    // engine for the rest of the page's life. The role stays: it is the tab's
    // (`fauna_mls::engine_role`), and the replacement build writes under it.
    manager = null;
  });
  managerPromise = guarded;
  return guarded;
}

/** Tear down the singleton (`identity.logout()` calls this). Without it a
 *  soft-nav sign-out → sign-in-as-a-different-identity within one page load
 *  (module state survives; sign-out never reloads) keeps rendering the
 *  PREVIOUS actor's `ConversationsManager` — its threads, snippets, and MLS
 *  state — to the NEW actor, since `getConversationsManager` returns the built
 *  `managerPromise` unconditionally regardless of the identity that built it.
 *  `mocksInstalled` resets alongside since it tracks whether the e2e mock
 *  backends were installed on THIS singleton instance, not on identity. The
 *  session-lifetime `startReceivePoll` loop already re-checks `!manager` each
 *  tick and rebuilds against whatever identity is current, so no separate
 *  restart is needed. The next `getConversationsManager()` call builds fresh. */
export function resetConversationsManager(): void {
  // Release whoever waits on the departing build's restore tail: the tail
  // re-checks its actor before each pass and returns, but its in-flight
  // restore may stay pending for as long as the nest is unreachable.
  if (manager) restoreTails.abandon(manager);
  manager = null;
  managerPromise = null;
  stageOne.clear();
  mocksInstalled = false;
  conversationsSnapshot.set(null);
  conversationThreads.set([]);
  conversationSort.set(null);
  // The departing account's names: the next read takes the runtime-less face
  // until the incoming account's manager is built.
  seenOverlay = null;
  contactsRevision.update((n) => n + 1);
  // The rebuilt manager carries a fresh `MessageNotificationTracker`, so the
  // incoming identity's restored threads seed silently rather than raising a
  // banner apiece; the departing tracker's seed goes with it. The fired log
  // stays: it is the process's, append-only (`#lib/message-banner` says why).
  resetMessageBanners();
  // Hand the MLS-writing role back. Load-bearing on the actor-switch path this
  // function exists for: the role is keyed per account, so a tab that kept the
  // PREVIOUS actor's role would both hold a lock nothing in this tab still
  // writes under, and lock a second tab out of an account this one has left.
  // The browser also releases it for free if the tab simply closes.
  void releaseConversationsEngineRole();
  engineRoleDenied.set(false);
  // The account runtime is the departing account's too: its store and its
  // Web Lock go with the manager it registered its seams on. The plain stop —
  // this reset fires on every identity change and cannot know why; a sign-out
  // has already run its own stop (`identity.logout()`), so this one finds
  // nothing running.
  void stopAccountRuntime('account-switch');
}

// Self-registered, like the feed manager's — see `actorScope.ts` for why the
// registration lives beside the state instead of in the switch handlers.
registerActorScopedReset(resetConversationsManager);

// The offline composer reads the same connection word as the offline gate, so
// the send it keeps live is exactly the send that queues with no nest — and a
// word turning back to online drains the queue. A no-op until a manager is
// built — stage one's, so the word reaches a manager the nest has not let the
// build vend yet (decision (k)).
connectionStatus.subscribe((word) => localManager()?.setConnectionState(word));

// Self-address self-heal — the web leg of `conversations.md` § State & data
// shape → *Self-address: live, never baked*. The manager is built as soon as
// `secretHex` exists (MLS/DM delivery must not wait on identity resolution), so
// its SMTP From may still be `''` in the login race window — and a server-side
// handle rename changes the address mid-session. This one subscription pushes
// every identity-state landing (login `refreshFromServer`, background refresh,
// rename) into the manager's live cell, which both rails read at use time; a
// manager built mid-race therefore starts sending the moment the address lands,
// instead of refusing `no_handle` until the next full logout. While unresolved,
// `selfAddressFor` stays `''` and the § Errors & edge cases local refusal is
// the floor. A null identity is logout teardown — `resetConversationsManager`
// (above) owns that; nothing to push. Registered once, module-lifetime, same
// idiom as the reset registration.
identity.subscribe((id) => {
  const m = localManager();
  if (m && id?.secretHex) {
    m.setSelfAddress(selfAddressFor(id));
  }
});

const PROD_POLL_MS = 30_000;
const E2E_POLL_MS = 2_000;
const PAGE_LIMIT = 50;
// Login-time key-package pool target — the value linux (`KEYPACKAGE_TARGET`)
// and windows (`EnsureKeypackages(20)`) replenish to. Exported for the settings
// page's manual "refresh keys", which drives the same manager surface.
export const KEYPACKAGE_TARGET = 20n;

/** An explicit e2e cadence override, in milliseconds — `null` when unset. The web
 *  twin of native's `FAUNA_CONV_POLL_SECS` env var (`transport.md` § Push events →
 *  the conv-rail probe note), and the reason it exists: the agent cadence below
 *  makes the backstop ticker deliver within any generous budget, so a *push*-arm
 *  test on this rail passes whether or not the push arm is alive. Muting the
 *  ticker (a huge interval) leaves the push arm as the only trigger, which is what
 *  makes such a test able to fail. Written only by `setConvPollSecs`, which the e2e
 *  automation surface owns; production never sets it. */
let pollOverrideMs: number | null = null;

/** The backstop sleep currently in flight, so `setConvPollSecs` can **re-arm** it
 *  rather than let an already-scheduled wake fire on the old cadence. Without the
 *  re-arm a mute would leave a sleep of up to the previous interval pending, and a
 *  ticker sweep could still land after the event the test is attributing to the
 *  push arm — a wall-clock race of exactly the shape convention 14 forbids. */
let pollWake: { timer: ReturnType<typeof setTimeout>; resolve: () => void } | null = null;

/** The Playwright e2e bridge injects `window.__faunaTestAgent` before page
 *  scripts; a faster cadence keeps the receive round-trip test off the
 *  production interval (mirrors native's `FAUNA_CONV_POLL_SECS=2`). Re-read
 *  each tick so a slightly-late agent injection still speeds the loop up.
 *  Exported so the subscriptions author pump (`subscriptionsAuthor.ts`) shares
 *  the one web receive cadence — the NEXT's "mirror the conv poll cadence". */
export function pollIntervalMs(): number {
  if (pollOverrideMs !== null) return pollOverrideMs;
  const hasAgent =
    __FAUNA_E2E_AUTOMATION__ &&
    typeof window !== 'undefined' &&
    (window as unknown as { __faunaTestAgent?: unknown }).__faunaTestAgent != null;
  return hasAgent ? E2E_POLL_MS : PROD_POLL_MS;
}

/** Override the receive rail's backstop cadence — `secs = null` restores the
 *  default. Governs the whole web receive cadence exactly as native's
 *  `FAUNA_CONV_POLL_SECS` governs the whole `start_receive_loop` ticker (both
 *  rails, plus the subscriptions-author pump that shares this interval).
 *
 *  **Takes effect on the sleep already in flight**, not merely on the next one:
 *  the pending wake is cancelled and re-armed at the new interval, so once this
 *  returns the next ticker sweep is provably a full new interval away. That is
 *  what lets a caller mute the ticker and then treat any later delivery as the
 *  push arm's, with no wall-clock assumption.
 *
 *  Imported only by `#lib/e2e-automation` (testing.md § convention 15), so a
 *  production bundle tree-shakes it out with the rest of the surface. */
export function setConvPollSecs(secs: number | null): void {
  pollOverrideMs = secs === null ? null : Math.max(0, secs) * 1000;
  if (pollWake) {
    clearTimeout(pollWake.timer);
    const { resolve } = pollWake;
    pollWake = {
      timer: setTimeout(() => {
        pollWake = null;
        resolve();
      }, pollIntervalMs()),
      resolve,
    };
  }
}

// ── Draft persistence (v2) — the compose-change SAVE trigger ─────────────────
//
// The conversations page calls `scheduleDraftSave()` from its mutator chokepoint
// (`run()`); we coalesce a burst of keystrokes into one debounced
// `manager.saveDrafts()` (snapshot → seal → `fauna.drafts.put`, all in wasm —
// reserved-folders.md § Drafts Sync). The put is fire-and-forget: a transient failure is
// logged, never surfaced on the page (a not-yet-synced draft is not a user-facing
// error). The restore-on-launch half lives in `getConversationsManager` above.

let draftSaveTimer: ReturnType<typeof setTimeout> | null = null;

/** Debounced persist of the conversations drafts after a compose change
 *  (reserved-folders.md § Drafts Sync). Coalesces a burst of edits into one
 *  `fauna.drafts.put`; fire-and-forget (errors logged, never surfaced). */
export function scheduleDraftSave(): void {
  if (draftSaveTimer) clearTimeout(draftSaveTimer);
  draftSaveTimer = setTimeout(() => {
    draftSaveTimer = null;
    if (!manager) return;
    void manager.saveDrafts().catch((e) => {
      logMessage('debug', 'fauna_web::conversations', `save drafts failed (transient): ${e}`);
    });
  }, draftSaveDebounceMs());
}

/** Force an immediate save, bypassing the debounce — the leave-door flush
 *  (`reserved-folders.md` § The leave-flush promise, row 481), called from the
 *  root layout's `visibilitychange`/`pagehide` handlers. Best-effort like every
 *  such handler on the web platform (the goal doc's own wording: a browser
 *  grants no reliable async work after either event) — `saveDrafts()` is
 *  fire-and-forget here exactly as the debounced call above is; there is
 *  nothing to block on that the browser would honor. */
export function flushDraftsNow(): Promise<void> {
  if (draftSaveTimer) {
    clearTimeout(draftSaveTimer);
    draftSaveTimer = null;
  }
  if (!manager) return Promise.resolve();
  // The leave save: it opens a save gate the launch restore has not lifted yet
  // with one read of its own (`DraftsSync::load_for_leave`), so a door taken
  // before that restore lands still saves (`reserved-folders.md` § The
  // leave-flush promise).
  return manager.saveDraftsOnLeave().catch((e) => {
    logMessage('warn', 'fauna_web::conversations', `leave-flush drafts failed: ${e}`);
  });
}

// ── Cross-device MLS state sync — the mutation SAVE trigger ───────────────────
//
// The MLS-state twin of `scheduleDraftSave` above (devices.md § Cross-device MLS
// group-state sync). Every state-mutating event routes through
// `refreshConversations()` — the web's "after every mutator + each receive-poll
// page" chokepoint, which is the observer-driven autosave the linux leg rides
// (`attach_replica_autosave`) — and that schedules this. We coalesce a burst into
// one debounced `manager.saveMlsState()` (snapshot provider + per-channel history →
// seal → `fauna.mls.put`, all in wasm). Fire-and-forget: a transient failure is
// logged, never surfaced.
//
// This debounce is the steady-state coalescer, NOT the durability guarantee: the
// thread store is in-memory and is *seeded from* the replica at launch, so anything
// missing durable storage before a reload is gone — and a sender cannot MLS-decrypt
// its own application messages. What closes that window is `devices.md` § Durability
// rules **Rule 3 (durable-before-done)**: `manager.send` (shared Rust, wasm included)
// awaits a `history/<ch>` CAS-save after appending the own message through the
// `HistoryPersist` seam `restore_and_wire` injects — so a reload at any moment after
// the send action returns loses nothing, and this debounce only coalesces the
// remaining (log-reconstructible or retryable) churn.
//
// The wasm launch gate keeps it a no-op until `restoreMlsState` succeeds, so it can
// never clobber the real replica. The restore-on-launch half lives in
// `getConversationsManager`.

let mlsSaveTimer: ReturnType<typeof setTimeout> | null = null;

/** Debounced persist of the cross-device MLS state replica after an engine/store
 *  mutation (send, inbound-fold, membership). Coalesces a burst into one
 *  `fauna.mls.put` pair; fire-and-forget (errors logged, never surfaced). Shares
 *  the draft-save debounce cadence (`draftSaveDebounceMs`), never the drafts'
 *  window seam. */
export function scheduleMlsSave(): void {
  if (mlsSaveTimer) clearTimeout(mlsSaveTimer);
  mlsSaveTimer = setTimeout(() => {
    mlsSaveTimer = null;
    if (!manager) return;
    void manager.saveMlsState().catch((e) => {
      logMessage('debug', 'fauna_web::conversations', `save mls state failed (transient): ${e}`);
    });
  }, draftSaveDebounceMs({ windowSeam: false }));
}

/** Re-read the manager snapshot into both reactive stores. Called after every
 *  mutator (compose, send, inject, membership, …) and each receive-poll page —
 *  the snapshot-after-call reactivity contract (no observer→JS callback, same as
 *  the wasm admin machines). `message_count` / `channel_id_hex` need a
 *  `threadDetail` read per thread (the `ThreadSummary` carries neither), mirroring
 *  linux `build_conversation_threads_state`. */
/** The moderation queue's **local half** — this session's post-decrypt local
 *  detections, read straight off the shared `LocalDetectionStore` the manager owns.
 *  The Rust receive loop classifies each just-decrypted incoming message and writes
 *  them there; the decrypted body itself never crosses into JS (`moderation.md`
 *  § State & data shape — the detections are held client-side, never round-tripped
 *  through the nest). Session-scoped, exactly like the natives'.
 *
 *  Empty when no manager has been built yet — nothing has been received, so nothing
 *  can have been classified. It deliberately does **not** build one: opening Settings
 *  must not spin up an MLS engine. */
export function moderationLocalDetections(): LocalDetection[] {
  if (!manager) return [];
  return manager.moderationLocalDetections() as LocalDetection[];
}

/** Per-channel counts of inbound MLS commits this tab has folded in, as a
 *  `{channel_hex: count}` object — the web leg of the twin-device barrier
 *  (`fauna_e2e_agent::MLS_FOLDED_COMMITS_KEY` owns the cross-app contract).
 *
 *  `{}` when no manager has been built yet: nothing has been received, so nothing
 *  can have been folded in. Like `moderationLocalDetections` it deliberately does
 *  NOT build one — reading a barrier must not spin up an MLS engine. That empty
 *  object is a legitimate zero; an app with no leg at all publishes `null`
 *  instead, which the consumer refuses loudly rather than reading as zero. */
export function mlsFoldedCommits(): Record<string, number> {
  if (!manager) return {};
  return manager.mlsFoldedCommits() as Record<string, number>;
}

/** Every chat channel this tab has bound a thread to, as sorted channel hex ids —
 *  the web leg of the bound-channels restore witness
 *  (`fauna_e2e_agent::MLS_BOUND_CHANNELS_KEY` owns the cross-app contract). `[]`
 *  when no manager has been built yet, without building one, for
 *  `mlsFoldedCommits`'s reason. */
export function mlsBoundChannels(): string[] {
  if (!manager) return [];
  return manager.mlsBoundChannels() as string[];
}

/** Drop the local-detection row for `contentId` once the user trains a correction on
 *  it — the row is corrected, so it leaves the queue. `false` for a server row (never
 *  in this store) or when no manager exists. */
export function moderationRemoveLocalDetection(contentId: string): boolean {
  if (!manager) return false;
  return manager.moderationRemoveLocalDetection(contentId);
}

/** The retained decrypted plaintext body of one message, by the message-id string a
 *  local-detection `QueueRow.content_id` carries — wasm twin of native's
 *  `ConversationsManager::message_body`. `undefined` once the message has aged out of
 *  the thread store, or when no manager exists. */
function messageBody(messageId: string): string | undefined {
  if (!manager) return undefined;
  return manager.messageBody(messageId) ?? undefined;
}

/** Feed one train event to the **client-side** sealed tier-1 model write
 *  (`trainSpamModelClient`) for text the client already holds. Fire-and-forget in the
 *  sense that a `sealed: false` (older nest / mail not enabled) outcome is silently
 *  swallowed — for client-only content there is no server row to train against, so the
 *  caller's flag removal alone is the correction, exactly as before this write path
 *  existed. Mirrors linux `FaunaClient::train_spam_model_client_side`. */
async function trainSpamModelClientSide(secretHex: string, text: string, isSpam: boolean): Promise<void> {
  if (!settingsMachine) settingsMachine = await mailSettingsMachine(secretHex);
  await settingsMachine.trainSpamModelClient(text, isSpam);
}

/** Apply a `train-correction-button` click for one merged moderation queue row — the
 *  tier-1 spam-model client-write switch (`mail-spam.md` § Encrypted-mode interaction).
 *  A **server** row (`source: "Server"`, carries an enforcement `action`) submits a ham
 *  training correction through the ONE shared flow
 *  (`WasmMailSettingsMachine.trainModerationCorrection`, `moderation.md` § State &
 *  data shape → *Training correction*): the sealed model write when possible, then
 *  `fauna.moderation.train` always, so every correction reports. A **local** row
 *  (`source: "Local"`, a client-only post-decrypt detection) has no nest obligation to
 *  train against — the content is client-only (MLS-sealed at rest) — so the correction
 *  removes the false-positive flag from the session store, and when the sealed write
 *  path is available it *additionally* feeds the ham correction to the tier-1 model
 *  with the SAME retained decrypted text the classifier saw. Mirrors linux
 *  `FaunaClient::correct_moderation_row`. */
export async function trainModerationCorrection(
  secretHex: string,
  contentId: string,
  source: 'Server' | 'Local',
): Promise<void> {
  if (source === 'Local') {
    // Train FIRST, then drop the flag (`moderation.md` § Errors & edge cases):
    // a degraded outcome (mail not enabled, no sealed-at-rest) resolves and
    // stays silent; a dispatch that FAILED rejects here — the caller says it on
    // `error-message` and the flag stays, so the correction can be tried again
    // rather than lost. The text is read before the flag goes. The tui twin is
    // `Op::Correct` in `apps/fauna-tui/src/moderation.rs`.
    const text = messageBody(contentId);
    if (text && text.trim() !== '') await trainSpamModelClientSide(secretHex, text, false);
    moderationRemoveLocalDetection(contentId);
    return;
  }
  if (!settingsMachine) settingsMachine = await mailSettingsMachine(secretHex);
  await settingsMachine.trainModerationCorrection(contentId, false); // "ham" — a false positive
}

/** The nest half (and the sealed model half) of the post's mark-as-spam verb
 *  (`report-sharing.md` § Report capture → *The post's mark-as-spam verb*): the
 *  same ONE shared flow as a queue correction, with `isSpam` the verb's new
 *  state — `fauna.moderation.train {verdict:"spam"}` on a mark, `"ham"` on the
 *  un-mark. Rejects for the caller to word on `error-message`. */
export async function trainPostSpam(secretHex: string, postId: string, isSpam: boolean): Promise<void> {
  if (!settingsMachine) settingsMachine = await mailSettingsMachine(secretHex);
  await settingsMachine.trainModerationCorrection(postId, isSpam);
}

export function refreshConversations(): void {
  if (!manager) return;
  try {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const snap = manager.snapshot() as any;
    conversationsSnapshot.set(snap);
    unopenableMailCount.set(manager.unopenableMailCount());
    // One call over `fauna_conversations::state_json::conversation_threads_json`
    // — the same function tui and linux publish — rather than hand-rebuilding
    // the row shape (per-thread `threadDetail`/`channelHex` joins,
    // `participant_actor_ids`' Fauna-rail-vs-null mapping) here in TS; that
    // assembly lives ONCE in shared Rust, tested by
    // `libs/fauna-conversations/tests/state_json_tests.rs`, and this is its
    // wasm twin (mirrors `mlsFoldedCommits`'s exact shape).
    const rows = manager.conversationThreadsJson() as ConversationThreadRow[];
    conversationThreads.set(rows);
    // The active sort order, off the same shared-Rust rule (a bare JSON string).
    conversationSort.set(manager.conversationSortJson() as string);
    // The member-side succession report, off the same shared-Rust-renders-it
    // rule as the rows above. Refreshed here rather than on its own timer
    // because this function is already the post-receive chokepoint, and the
    // report is three field reads (convention 11's second corollary — the
    // state provider is the ack path, so it may never round-trip).
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    successionWitness.set(manager.successionWitnessStateJson() as any);
    // The private overlay's names, compared on the same chokepoint: a Save,
    // a sibling device's edit the pump brought in, or a fold.
    noteContactsRevision();
    // A thread read owes the nest `\Seen` writes: run the mail pass now, which
    // ends in sending them, so another device hears of the read promptly — the
    // web twin of the native session's mail-read poke. This is the chokepoint
    // every page action and every receive ends in.
    if (manager.hasOwedMailSeen()) wakeMailRail();
  } catch (e) {
    console.warn('conversations snapshot failed:', e);
    logMessage('warn', 'fauna_web::conversations', `conversations snapshot failed: ${e}`);
  }
  // The running tab's new-message OS banner (`conversations` outcome 11) — one
  // tracker tick per snapshot change, which is what this chokepoint is. The
  // when/for-whom decision is the shared `MessageNotificationTracker` behind
  // `newMessageBanners()`; `#lib/message-banner` only fires. Outside the try
  // above deliberately: a snapshot read that threw must not also cost the tick,
  // since the tracker is stateful and a skipped tick mis-seeds every later one.
  raiseNewMessageBanners(manager);
  // Persist the cross-device MLS state replica after any state change — this is the
  // web's post-mutation chokepoint (called after every mutator + each receive-poll
  // page), so it is the natural autosave trigger (devices.md § Cross-device MLS
  // group-state sync). Debounced + `_if_changed`-deduped + launch-gated, so pure
  // read-refreshes (select/sort/search) and pre-restore ticks are cheap no-ops.
  scheduleMlsSave();
  // The feed's room options are a projection of this plane, so its change tick
  // is their trigger too (feed.md § Encryption at rest → *Room-restricted — the
  // app half*).
  syncFeedRoomPosts();
}

// ── Room-restricted posts: the feed's room-post seam ─────────────────────────
//
// The feed opens and seals room-restricted posts through THIS manager's FaunaMls
// rail and offers the user's rooms from its threads, so the two singletons meet
// here — and here rather than in `feed.ts`, which this module already imports
// (the reverse import would be a cycle). Called from the post-receive chokepoint
// above and by the Feed page once its own manager is built, so whichever
// singleton lands second installs it. The native twins install the
// conversations session where the feed manager and the session meet (tui's
// `session.rs`, linux's `conv_backend.rs`).

/** The (feed, conversations) pair the seam was last installed on — a rebuilt
 *  manager on either side (an actor switch) installs afresh. */
let roomSeamPair: { feed: WasmFeedManager; conv: WasmConversationsManager } | null = null;

/** Install the room-post seam on the feed manager when both singletons exist,
 *  then re-read the composer's rooms, re-reading the feed snapshot only when
 *  the list changed. A no-op until both are built; never builds either. */
export function syncFeedRoomPosts(): void {
  const feed = feedManagerIfReady();
  const conv = manager;
  if (!feed || !conv) return;
  try {
    if (roomSeamPair?.feed !== feed || roomSeamPair?.conv !== conv) {
      // `false` = a manager built without the FaunaMls rail: no room keys to
      // offer, so every room post stays locked — the honest state.
      if (!feed.setRoomPostKeys(conv)) return;
      roomSeamPair = { feed, conv };
    }
  } catch (e) {
    logMessage('warn', 'fauna_web::conversations', `room-post seam install failed: ${e}`);
    return;
  }
  void feed
    .refreshOwnRooms()
    .then((changed: boolean) => {
      if (changed) refreshFeed();
    })
    .catch((e: unknown) => {
      logMessage('debug', 'fauna_web::conversations', `own rooms refresh failed: ${e}`);
    });
}

/** Returns true once the manager holds the account's standing recipient key set
 *  (mail enabled). The MSEK never crosses into JS — the mail-settings machine
 *  derives the generation-scoped secrets in wasm and returns just those. */
async function ensureRecipientSecret(secretHex: string): Promise<boolean> {
  if (!manager) return false;
  if (manager.hasRecipientSecret()) return true;
  if (!settingsMachine) settingsMachine = await mailSettingsMachine(secretHex);
  // The complete standing key set — current + grace generations (X25519 +
  // ML-KEM halves each), the same set the MDA opens with — so pre-rotation
  // mail opens here exactly as on every native app.
  const keypairs = (await settingsMachine.recipientStandingKeypairs()) as Uint8Array;
  if (keypairs.length > 0) {
    manager.setRecipientKeypairs(keypairs);
    // The prior generations' retirement instants (aligned with the grace
    // generations above) so the openers select by seal time, not the whole ring.
    manager.setRecipientRetirements(
      (await settingsMachine.recipientGenerationRetirements()) as Float64Array,
    );
    // Content-sealing epochs: thread the client's mail-epoch roots (current +
    // grace generations, derived from the MSEK in wasm) so the epoch opener can
    // read mail sealed under a mail epoch key once the write flip is thrown.
    // Empty ⇒ standing-only open, unchanged. The MSEK never crosses into JS.
    const epochRoots = (await settingsMachine.mailEpochRoots()) as Uint8Array;
    manager.setMailEpochRoots(epochRoots);
    // The account's own recipient PUBLIC key — what the bridged rail seals the
    // user's own copy of a sent message to (`pollBridgedOnce`).
    manager.setRecipientPublicKey((await settingsMachine.recipientPublicKey()) as Uint8Array);
    return true;
  }
  return false;
}

/** Mark a received conversation message as spam — the live `Insert` consumer
 *  (`dm-message-mark-as-spam-button`; `mail-spam.md` § Wire shapes `put_spam_model`
 *  `history_op`). Trains the per-user sealed spam model over the retained decrypted
 *  `body` AND writes a sealed training-history row atomically
 *  (`train_spam_model_client_mail` → `apply_spam_model_write(Train, Some(Insert))`),
 *  mirroring linux `FaunaClient::mark_message_spam`. `messageId` is the opaque
 *  `MessageSnapshot.message_id` string — encoded to bytes, never decoded nest-side
 *  (matches linux's `message_id.into_bytes()`). `subject` falls back to a body
 *  snippet inside the shared façade when the message carries no subject line. The
 *  mailbox is `INBOX` — a received conversation message has no IMAP mailbox; it is
 *  display metadata (`{subject} · INBOX`) on the sealed row only. Resolves `true`
 *  when a sealed row was written; `false` (silent, no fallback) when the nest lacks
 *  `spam-model-sealed-at-rest` or mail isn't enabled — a conversation message is
 *  client-only encrypted content the nest cannot read, so there is no server-train
 *  fallback (unlike the moderation-queue server-row correction). */
export async function markMessageSpam(
  messageId: string,
  body: string,
  subject: string,
): Promise<boolean> {
  if (!body.trim()) return false;
  const id = get(identity);
  if (!id?.secretHex) return false;
  if (!settingsMachine) settingsMachine = await mailSettingsMachine(id.secretHex);
  const outcome = (await settingsMachine.trainSpamModelClientMail(
    body,
    true,
    new TextEncoder().encode(messageId),
    'INBOX',
    subject,
  )) as { sealed: boolean; sample_count: number };
  return outcome.sealed;
}

/** Flatten a `body_ref`'s ordered chunk hashes into the 32-bytes-each buffer
 *  `resolveMailBodyRef` takes. Each hash arrives as a `Uint8Array` or a plain
 *  `number[]` depending on the decoder path, so coerce each; the shared Rust
 *  resolver re-splits on 32 and refuses anything that isn't a whole number of
 *  hashes, so the width rule stays in one place. */
function concatChunkHashes(hashes: (Uint8Array | number[])[]): Uint8Array {
  const parts = hashes.map((h) => new Uint8Array(h));
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

/** Drain one server-side mailbox feed to its end, ingesting each sealed record
 *  into the shared manager (which dedups by RFC-5322 Message-ID across feeds, so
 *  INBOX and Sent never double-ingest). `fetchPage` returns one page given the
 *  current cursor; the advanced cursor is returned for the caller to persist.
 *  The web twin of linux `mail_sink.rs`'s per-feed `poll_inbound_mail` drive. */
async function drainFeed(
  secretHex: string,
  fetchPage: (afterUid: number) => Promise<InboxFetchReply>,
  afterUidStart: number,
  score: boolean,
  mailbox: MailFeed,
): Promise<number> {
  let cursor = afterUidStart;
  for (;;) {
    const reply = await fetchPage(cursor);
    // The flag-change baseline rides every INBOX page; the shared manager keeps
    // the first one (mail-app-surface.md § Read state). Sent's modseq numbers
    // another mailbox and is never offered.
    if (mailbox === 'inbox') manager!.noteInboxPage(reply?.highest_modseq ?? 0);
    const messages = reply?.messages ?? [];
    for (const m of messages) {
      try {
        // A message whose stored outer envelope overflows the 2 MiB frame
        // arrives with an empty `sealed_envelope` and a `body_ref` naming the
        // sealed bytes on the byte plane; fetch them back into the exact
        // envelope first, and from there ingest is identical to the inline case
        // (smtp-server.md § Message size limits). Under the frame there is no
        // `body_ref` and this is a no-op.
        const sealedEnvelope = m.body_ref
          ? await manager!.resolveMailBodyRef(
              concatChunkHashes(m.body_ref.chunk_hashes),
              m.body_ref.total_bytes,
            )
          : new Uint8Array(m.sealed_envelope);
        // Coerce to Uint8Array — serde-wasm-bindgen may hand back bytes as a
        // plain array under the json-compatible serializer.
        manager!.ingestSealedInbound(
          m.uid,
          new Uint8Array(m.message_id),
          // `internal_date_secs` is an i64 param → wasm-bindgen wants a bigint.
          BigInt(m.internal_date),
          // Content-sealing-epochs seal instant (`stored_at`, epoch seconds) —
          // the epoch-classification basis. `f64` param → plain number.
          m.stored_at,
          sealedEnvelope,
          // On-device spam scoring: pass the per-message flags (for the
          // `$FaunaSpamScored` watermark skip) and score only the INBOX feed
          // (never Sent). The manager scores in-place when scoring is enabled.
          m.flags ?? [],
          score,
          mailbox,
          // The mailed-REPLY merge an INBOX record also takes (inside wasm — the
          // bytes and the MSEK never cross into JS): the seed for its key
          // context, and the merge's clock (the wasm-time discipline).
          secretHex,
          Math.floor(Date.now() / 1000),
          // A Sent record the warm-up still holds carries its hold; the shared
          // ingest projects it as `MessageSnapshot.warmup_hold`
          // (mail-deliverability.md § Enforcement at submission time).
          m.warmup_hold ?? null,
          // The copy's scoring-bus rows: the scorer adds the community
          // `report:spam` term on top of its own (report-sharing.md
          // § Applying the aggregate).
          m.scores ?? null,
        );
        // The cursor moves only once the record is behind us. A record that
        // does not open under the account's key set is NOT a throw: the wasm
        // ingest skips it, records it on the shared manager (the page shows
        // the count), and returns normally, so the drain continues past it —
        // the same rule every native app applies (`mail-app-surface.md`
        // § Inbound client receive → *Unopenable records*).
        if (m.uid > cursor) cursor = m.uid;
      } catch (e) {
        // What CAN throw is transient — the body-ref resolve over the byte
        // plane, a decode fault in the reply — so this page is abandoned with
        // the cursor still BEFORE this record, and the next tick re-fetches
        // from here. Advancing past it would silently drop the message.
        console.warn('ingest inbound failed:', e);
        logMessage('warn', 'fauna_web::conversations', `ingest inbound failed: ${e}`);
        refreshConversations();
        return cursor;
      }
    }
    refreshConversations();
    if (!reply?.more) break;
  }
  return cursor;
}

/** One mail pass. Resolves whether both feeds were read without an error —
 *  `true` with no mail keys yet (no feed to walk is a completed walk, as the
 *  native `poll_mail_feeds` answers); throws on an INBOX read failure. */
async function pollOnce(secretHex: string): Promise<boolean> {
  if (!manager) return false;
  if (!(await ensureRecipientSecret(secretHex))) return true;
  let sentRead = true;
  // On-device spam scoring: enable/refresh the scorer BEFORE the INBOX drain so
  // each message is scored at ingest (best-effort — a failure here must never
  // degrade mail delivery, so it just disables scoring this pass).
  await prepareSpamScoring(secretHex);
  // INBOX — the PRIMARY feed (received mail). `score = true`: the manager scores
  // each un-watermarked message at ingest.
  afterUid = await drainFeed(
    secretHex,
    (cur) => emailInboxFetch(secretHex, cur, PAGE_LIMIT),
    afterUid,
    true,
    'inbox',
  );
  // Apply the scored-this-pass disposition (watermark + move spam to Junk) in
  // one RPC, after the INBOX drain. Best-effort — isolated from delivery.
  await flushSpamScoring(secretHex);
  // Sent — SECONDARY, best-effort: mail the user sent from an external MUA leaves
  // a server-side Sent copy sealed to the sender's own MSEK key, so it threads
  // into the unified view as a sent bubble. A Sent-side failure (e.g. a transport
  // error on `fauna.email.sent.fetch`) must NOT
  // degrade INBOX delivery, so it's isolated + logged at debug. The manager
  // dedups by Message-ID across both feeds; the cursors are independent. `score
  // = false`: Sent mail is never per-user-scored.
  try {
    afterUidSent = await drainFeed(
      secretHex,
      (cur) => emailSentFetch(secretHex, cur, PAGE_LIMIT),
      afterUidSent,
      false,
      'sent',
    );
  } catch (e) {
    sentRead = false;
    logMessage('debug', 'fauna_web::conversations', `sent feed drain failed (best-effort): ${e}`);
  }
  // Mail attachments the store's budget evicted and a render has since asked
  // for — re-read from their records after both drains (the web twin of the
  // native mail sweep's refill step; conversations.md § Attachments →
  // Retention). Web has no in-process poke, so a miss waits for this tick.
  await refillMailAttachments(secretHex);
  // Mail read state (conversation-read-state.md § Mail: `\Seen` is the
  // marker): the `\Seen` writes reads have owed go out in one batch, and flag
  // changes made elsewhere come in — the same shared driver the native receive
  // loop's mail sweep runs, after the drain so the first INBOX page has named
  // the change baseline. Never rejects.
  await manager!.syncMailReadState();
  // The catch-up (mail-spam.md § Scoring placement → The app's catch-up):
  // held INBOX copies without the watermark that this pass's scorer can score
  // — every one once a model exists, a reported one before — scored, whole,
  // newest first up to the MDA's cap, then the disposition flushed once more
  // so a filed copy is watermarked and moved.
  await rescoreHeldMail(secretHex);
  return sentRead;
}

/** The app's spam catch-up — the web twin of the shared driver's
 *  `rescore_held_inbox_copies`, whose fetch cannot ride the seam here. The
 *  manager takes from its held un-watermarked set what this pass's scorer can
 *  score (`takeMailRescore`); JS only fetches, as `refillMailAttachments` does:
 *  a `$NotJunk` copy is recorded without a fetch (`recordVetoedHeldInbound`),
 *  every other one is opened and judged by the manager with the shared
 *  `judge_held_inbox_copy`, a filed one leaving the view (`rescoreHeldInbound`).
 *  A copy the mailbox no longer holds leaves the set; a fetch failure ends the
 *  pass, the rest staying in the set for the next. Never rejects. */
async function rescoreHeldMail(secretHex: string): Promise<void> {
  const mgr = manager;
  if (!mgr) return;
  let candidates: { uid: number; vetoed: boolean }[];
  try {
    candidates = mgr.takeMailRescore() as { uid: number; vetoed: boolean }[];
  } catch (e) {
    logMessage('debug', 'fauna_web::conversations', `take mail re-score failed: ${e}`);
    return;
  }
  if (candidates.length === 0) return;
  let filed = 0;
  for (const { uid, vetoed } of candidates) {
    if (vetoed) {
      mgr.recordVetoedHeldInbound(uid);
      continue;
    }
    try {
      const reply = await emailInboxFetch(secretHex, Math.max(0, uid - 1), 1);
      const m = (reply?.messages ?? []).find((msg) => msg.uid === uid);
      if (!m) {
        mgr.forgetUnscoredHeldInbound(uid);
        continue;
      }
      const sealedEnvelope = m.body_ref
        ? await mgr.resolveMailBodyRef(
            concatChunkHashes(m.body_ref.chunk_hashes),
            m.body_ref.total_bytes,
          )
        : new Uint8Array(m.sealed_envelope);
      if (
        mgr.rescoreHeldInbound(uid, m.stored_at, sealedEnvelope, m.flags ?? [], m.scores ?? null)
      ) {
        filed += 1;
      }
    } catch (e) {
      logMessage(
        'debug',
        'fauna_web::conversations',
        `mail re-score (uid ${uid}) failed; retried on the next pass: ${e}`,
      );
      break;
    }
  }
  if (filed > 0) refreshConversations();
  await flushSpamScoring(secretHex);
}

/** The server-side mailbox a mail record's UID counts in — the shared
 *  `MailFeed`'s serialized spelling. INBOX and Sent number UIDs independently. */
type MailFeed = 'inbox' | 'sent';

/** One mail record whose evicted attachments a render has missed, as
 *  `takeWantedMailRecords` hands it out — passed back whole to
 *  `refillMailRecord` / `mailRecordGone`. */
interface WantedMailRecord {
  record: { mailbox: MailFeed; uid: number };
  blobHashes: string[];
}

/** Re-read each wanted mail record by `(mailbox, uid)` and hand it to the shared
 *  refill (`backends::smtp::refill_mail_record_attachments`), which re-parses its
 *  MIME and caches the wanted parts through the store's one door. One record
 *  after `uid - 1` on the record's own feed is that record while it exists;
 *  anything else means the mailbox no longer holds it (moved to Junk, expunged),
 *  and its handles are forgotten so they render declared. A referenced body
 *  (`body_ref`) is resolved exactly as `drainFeed` resolves it — an evicted
 *  attachment is usually a large one. A failure leaves the handles remembered,
 *  so the next render's miss asks again. Never rejects. */
async function refillMailAttachments(secretHex: string): Promise<void> {
  const mgr = manager;
  if (!mgr) return;
  let wanted: WantedMailRecord[];
  try {
    wanted = mgr.takeWantedMailRecords() as WantedMailRecord[];
  } catch (e) {
    logMessage('debug', 'fauna_web::conversations', `take wanted mail records failed: ${e}`);
    return;
  }
  let refilled = 0;
  for (const want of wanted) {
    const { mailbox, uid } = want.record;
    try {
      const fetchPage = mailbox === 'sent' ? emailSentFetch : emailInboxFetch;
      const reply = await fetchPage(secretHex, Math.max(0, uid - 1), 1);
      const m = (reply?.messages ?? []).find((msg) => msg.uid === uid);
      if (!m) {
        mgr.mailRecordGone(want);
        continue;
      }
      const sealedEnvelope = m.body_ref
        ? await mgr.resolveMailBodyRef(
            concatChunkHashes(m.body_ref.chunk_hashes),
            m.body_ref.total_bytes,
          )
        : new Uint8Array(m.sealed_envelope);
      refilled += mgr.refillMailRecord(
        want,
        m.stored_at,
        sealedEnvelope,
      );
    } catch (e) {
      logMessage(
        'debug',
        'fauna_web::conversations',
        `mail attachment refill (${mailbox} uid ${uid}) failed; asked again on the next miss: ${e}`,
      );
    }
  }
  if (refilled > 0) refreshConversations();
}

/** Enable/refresh the manager's on-device INBOX spam scorer for this poll, or
 *  disable it (mail off). Fetches the caller's sealed per-user
 *  model + the admin-effective scoring policy; the manager unwraps the model in
 *  wasm (never in JS) and scores each INBOX message at ingest against the SAME
 *  effective threshold + knobs the MDA/nest use (mail-spam.md § Scoring
 *  placement). Best-effort: any failure disables scoring this pass rather than
 *  breaking the receive loop. An untrained actor (`fetchSpamModel` → null) gets
 *  a report-only scorer: copies carrying a community `report:spam` row are
 *  scored by that term alone, every other copy is left un-watermarked
 *  (report-sharing.md § Applying the aggregate). */
async function prepareSpamScoring(secretHex: string): Promise<void> {
  if (!manager) return;
  const id = get(identity);
  if (!id?.actorId) {
    manager.disableSpamScoring();
    return;
  }
  try {
    const fetched = await fetchSpamModel(secretHex, id.actorId);
    const p = await getSpamScoringPolicy(secretHex);
    if (!fetched) {
      // Untrained: the community report term alone, on reported copies only.
      manager.enableReportOnlySpamScoring(p.spam_folder_threshold);
      return;
    }
    manager.enableSpamScoring(
      fetched.blob,
      p.spam_folder_threshold,
      p.bayesian_weight_milli,
      p.bayesian_min_samples,
      p.bayesian_full_confidence_samples,
      // Present only for a client-sealed stored model — the manager folds it
      // locally (the nest folds plaintext-stored models itself).
      fetched.baseline ?? undefined,
    );
  } catch (e) {
    manager.disableSpamScoring();
    logMessage(
      'debug',
      'fauna_web::conversations',
      `spam scoring prepare failed (best-effort, disabled this pass): ${e}`,
    );
  }
}

/** Apply the scored-this-pass disposition in one `apply_spam_disposition` RPC:
 *  watermark every scored message + move the spam subset INBOX→Junk. No-op when
 *  scoring was disabled or nothing scored. Best-effort — never break the loop. */
async function flushSpamScoring(secretHex: string): Promise<void> {
  if (!manager) return;
  try {
    const disp = manager.takeSpamDisposition() as { scoredUids: number[]; junkUids: number[] };
    if (disp.scoredUids.length > 0) {
      await applySpamDisposition(secretHex, disp.scoredUids, disp.junkUids);
      // Re-render to reflect the freshly-applied watermark state. The spam the
      // scorer moved to Junk was already kept out of the thread view at ingest
      // (`ingestSealedInbound` suppresses a junk verdict) — the client-side twin
      // of the MDA moving spam out of INBOX before the SELECT snapshot.
      refreshConversations();
    }
  } catch (e) {
    logMessage(
      'debug',
      'fauna_web::conversations',
      `spam disposition flush failed (best-effort): ${e}`,
    );
  }
}

/** Drive the FaunaMls (MLS DM) receive rail once: drain the durable inbox —
 *  joining + binding any group whose Welcome was queued while we were offline
 *  (`api-layers.md` § Inbox & Messaging layer 4) — then poll every bound channel
 *  for new ciphertext. Runs on both arms: the backstop ticker AND a
 *  `fauna.conversations.*` push wake (§ Receive pump). The native twin is
 *  `session.rs`'s ticker arm (`drain_once` → `poll_bound`) — same order, and for
 *  the same reason: the drain must bind a Welcome's channel *before* the same
 *  pass polls it, so pre-join history lands in one go. Ungated by the recipient
 *  secret: the MLS DM rail is independent of mail-enable. Self-contained error
 *  handling — a transient failure (disconnect / backend not yet active) is
 *  logged, never thrown, so it can't block the SMTP rail in the same pass. */
async function pollFaunaMlsOnce(): Promise<void> {
  if (!manager) return;
  // Restore-before-first-poll (devices.md § Cross-device MLS group-state sync,
  // §5): no MLS pass on an engine whose restore tail is still pending — a push
  // or reconnect wake reaches the pump without the ticker's wait below, and a
  // pass would walk every channel from seq 0 on an un-restored engine.
  if (!restoreTails.settled(manager)) return;
  const epoch = manager.identityEpoch();
  try {
    // drainInbox first (queued Welcomes → group join, plus the folder contact
    // gate's auto-join arm), then pull channel ciphertext on the newly-bound +
    // existing channels; refresh after.
    await manager.drainInbox();
    // The standing room invitations — an inbox kind the drain above leaves
    // un-acked, because accepting is the user's decision — re-listed every pass
    // (a peek), in the native `full_sweep!`'s order: after the drain, before the
    // channel walk. Without it no invitation ever stands on web. Never rejects.
    await manager.refreshRoomInvitations();
    await manager.pollConversations();
    // The drain above did not throw; the channel walk says for itself whether
    // every channel's read came back (a partial failure still resolves).
    if (manager.lastConvPollRead()) noteRailRead('conv', epoch);
    // Re-read the contact roster the recipient suggestions draw on — the web
    // twin of the native receive loop's backstop-tick `full_sweep!` arm
    // (`conversations.md` § Where logic lives → *Recipient suggestions*). Never rejects.
    await manager.refreshContactRoster();
    // Folder channels are commit-only and bind no thread, so they sit outside
    // `pollConversations`'s bound-channel sweep and need their own drive — this is
    // how a member applies the owner's rotate-on-removal commit and advances to the
    // epoch the re-published content-key envelope is sealed under
    // (`mls-group-key-material.md` § Rotate-on-removal, liveness half). The web twin
    // of the native ticker's `poll_folder_feed` arm. Never rejects.
    await manager.pollFolders();
    // Scheduling channels are one-off iMIP deliveries that bind no thread, so they
    // sit outside the bound-channel sweep too: this is the web leg of the
    // mailbox-less CalDAV rail, where an invitation sent from another calendar is
    // MLS-sealed onto its own channel instead of arriving as mail
    // (`caldav-server.md` § Server-side auto-schedule, Half-1 — a mailbox-less user
    // runs no mail poll, so the drain has to be here). The web twin of the native
    // ticker's `poll_scheduling_feed` arm; without it the invite decrypts nowhere
    // and never reaches the Events page. `secretHex` rides in per call (the manager
    // holds no identity seed) and the timestamp from here (the wasm-time
    // discipline). Never rejects.
    const schedulingId = get(identity);
    if (schedulingId?.secretHex) {
      await manager.pollScheduling(schedulingId.secretHex, Math.floor(Date.now() / 1000));
    }
    refreshConversations();
  } catch (e) {
    logMessage(
      'debug',
      'fauna_web::conversations',
      `faunamls receive poll failed (transient): ${e}`,
    );
  }
}

// ── Receive pump — the web twin of the shared loop's `tokio::select!` ────────
//
// Every receive pass — ticker, push, reconnect or poke — funnels through ONE
// `ReceivePump` (`#lib/receive-pump`, which owns why: serialization over the
// single-threaded MLS engine, the cycle counters, and the pass ceiling that turns
// a never-settling pass into a reported stall instead of a silently dead rail).
// This module owns only the two rails it pumps and the arms that wake it.

/** True while the receive pump is stalled — a pass outran its ceiling, web's
 *  shape of a receive loop that died (`#lib/receive-pump`). The conversations
 *  page renders it on `error-message` directly under the engine-role refusal
 *  (`ui/conversations.md` § Errors & edge cases). */
export const receiveRailStalled: Writable<boolean> = writable(false);

/** The SMTP mail rail's pass — a no-op until mail is enabled (the recipient
 *  secret becomes derivable), so enabling mail after load is picked up without a
 *  reload. Self-contained error handling, as the pump requires. */
async function pollMailOnce(): Promise<void> {
  if (!manager) return;
  const epoch = manager.identityEpoch();
  const id = get(identity);
  if (!id?.secretHex) {
    // No identity secret: no mail feed and no bridged inbox to walk — a
    // completed walk, as the native sweep counts a session without them.
    noteRailRead('mail', epoch);
    return;
  }
  let mailRead = false;
  try {
    mailRead = await pollOnce(id.secretHex);
  } catch {
    // Transient (disconnect / mail not enabled) — the ticker retries.
  }
  const bridgedRead = await pollBridgedOnce(id.secretHex);
  if (mailRead && bridgedRead) noteRailRead('mail', epoch);
}

// ── The room list's `loaded` bit — the native `full_sweep!`'s mark ──────────
//
// The page paints its empty state only once the room list has LOADED
// (`ConversationsSnapshot.loaded`; `ui/README.md` § List pages: loading is not
// empty): every rail read without an error under one identity. Web's sweep is
// two pump rails, so each records the identity epoch it last read cleanly
// under, and the second to arrive under the current epoch marks the manager.
// A failed read records nothing, so a failed first read keeps the page
// unloaded (rule 2); the shared mark itself ignores a stale epoch.
const railReadEpoch: { conv: number | null; mail: number | null } = { conv: null, mail: null };

function noteRailRead(rail: 'conv' | 'mail', epoch: number): void {
  railReadEpoch[rail] = epoch;
  if (!manager) return;
  if (railReadEpoch.conv === epoch && railReadEpoch.mail === epoch) {
    manager.markRoomsLoaded(epoch);
    refreshConversations();
  }
}

/** The bridged rail's pass — the rooms and inbox of every bridge serving the
 *  account, through the shared driver (`manager.pollBridged`; the web twin of
 *  the native loop's bridged sweep, `conversations.md` § Where logic lives →
 *  *The `Bridged` adapter*). It rides the mail rail's slot in the pump because
 *  it opens under the same recipient keys — but it is NOT gated on them: with
 *  mail off the rooms still list and paint, and only the inbox read waits.
 *  Never rejects. */
async function pollBridgedOnce(secretHex: string): Promise<boolean> {
  if (!manager) return false;
  try {
    await ensureRecipientSecret(secretHex);
  } catch {
    // No keys this pass — the rooms still load below.
  }
  try {
    await manager.pollBridged();
    refreshConversations();
    return true;
  } catch (e) {
    logMessage('debug', 'fauna_web::conversations', `bridged receive poll failed (transient): ${e}`);
    return false;
  }
}

const receivePump = new ReceivePump({
  conv: pollFaunaMlsOnce,
  mail: pollMailOnce,
  ceilingMs: RECEIVE_PASS_CEILING_MS,
  onStalledChange: (stalled) => receiveRailStalled.set(stalled),
});

/** `[started, completed]` — read by the e2e bridge's state assembly. */
export function convReceiveCycles(): [number, number] {
  return receivePump.cycles();
}

/** `conv_receive_cycles.exit` (`fauna_e2e_agent::CONV_RECEIVE_CYCLES_KEY`):
 *  `'stalled'` while the pump is stalled, else `null` — web's loop has no
 *  designed exit, it runs for the life of the tab. Read by the e2e bridge beside
 *  the counters. */
export function convReceiveExit(): 'stalled' | null {
  return receivePump.exit();
}

/** Run one receive cycle now — convention 14's `run_now` poke, the web twin of
 *  native `ConversationsSession::poke_receive_cycle`. Drives the *same* pump the
 *  backstop ticker drives, so a poked delivery is the real path.
 *
 *  Fire-and-forget by design: the barrier is `convReceiveCycles`, not this call.
 *  A poke that lands mid-pass is not lost — the cycle request survives the running
 *  pass and the pump runs a fresh counted cycle before it returns. */
export function convReceiveNow(): void {
  void receivePump.cycle();
}

/** Wake the FaunaMls (MLS DM) rail — the `ConvPushEvent::{Welcome,ChannelMessage}`
 *  arms of the native loop. Both kinds resolve to the same "poll now" nudge: the
 *  `ChannelMessage` payload is discarded natively too (`push_event_to_conv` maps it
 *  to a bare `ConvPushEvent::ChannelMessage`), and a Welcome's bytes are recovered
 *  from the durable inbox by `drainInbox` — so neither arm needs the payload, and
 *  the per-channel cursor dedups whatever a coalesced burst pulls. */
function wakeConvRail(): void {
  receivePump.wakeConv();
}

/** Wake the SMTP mail rail — the `ConvPushEvent::MailReceived` arm
 *  (`fauna.mail.received`; `smtp-server.md` § Inbound client receive → Arrival
 *  push). The per-mailbox `after_uid` cursor dedups. */
function wakeMailRail(): void {
  receivePump.wakeMail();
}

/** e2e-only: when true, this module's push AND reconnect arms are inert, leaving
 *  the backstop ticker + durable drain as the rail's only delivery path. The web
 *  twin of native's `FAUNA_E2E_SUPPRESS_CONV_PUSH`, which makes `conv_push_source`
 *  return `None` — and note *both* arms, because that `None` kills native's
 *  reconnect arm too (`subscribe_reconnects()` lives inside the same push source).
 *
 *  Written only by `setConvPushSuppressed`, which the e2e automation surface owns;
 *  production never sets it, so both arms are always live in a real deployment. */
let convPushSuppressed = false;

/** Suppress (or restore) this module's push + reconnect arms — the exact pair
 *  native's `FAUNA_E2E_SUPPRESS_CONV_PUSH` switches off.
 *
 *  Its purpose is the mirror of `setConvPollSecs`: with the push arm inert, a
 *  delivery can only have come from the durable inbox-apply drain the ticker
 *  drives, which is what lets the layer-5 web receive proof
 *  (`api-layers.md` § Inbox & Messaging) actually fail if that drain breaks.
 *  Registration happens once at rail start, so this is a *flag* the registered
 *  handler reads rather than an unsubscribe — a test can flip it mid-session and
 *  restore it, which an unsubscribe could not.
 *
 *  Imported only by `#lib/e2e-automation` (testing.md § convention 15). */
export function setConvPushSuppressed(on: boolean): void {
  convPushSuppressed = on;
}

/** Registered once, app-wide, when the receive rail starts — NOT per page. A DM
 *  must be ingested while the user sits on the feed (the MLS state would otherwise
 *  fall behind the channel log), exactly as native's loop runs for the whole
 *  session, not per screen. Mirrors the three push arms of the shared loop. */
function subscribeReceivePushes(): void {
  onPushEvent((kind) => {
    if (convPushSuppressed) return;
    switch (kind) {
      case 'fauna.conversations.channel.message':
      case 'fauna.conversations.welcome.received':
        wakeConvRail();
        break;
      case 'fauna.mail.received':
      // A flag on an INBOX message changed elsewhere — the mail pass ends in
      // the flag-change drain (`ConvPushEvent::MailFlagsChanged`'s arm).
      case 'fauna.mail.flags_changed':
      // The actor's spam model changed (a lesson here, on another device or
      // through a mail client): the mail pass rebuilds its scorer and ends in
      // the catch-up, so held copies the new model can score are filed now
      // (`ConvPushEvent::MailSpamModelChanged`'s arm; mail-spam.md § Scoring
      // placement → The app's catch-up).
      case 'fauna.bridges.push.spam_model_updated':
      // A bridged room changed — a deposit, a room upsert, the user's own
      // send from another device (`ConvPushEvent::BridgedChanged`'s arm). The
      // bridged pass rides the mail rail's slot.
      case 'fauna.bridges.push.conversation_changed':
        wakeMailRail();
        break;
    }
  });
}

/** The **reconnect arm** — the wasm twin of native's `ConvPushEvent::Reconnected`
 *  wake (`libs/fauna-client-conversations` selecting `subscribe_reconnects()`
 *  beside its push kinds; `transport.md` § Push events). A push is a transient
 *  broadcast: anything the nest tried to deliver while the socket was down is
 *  never re-broadcast, and only a *pull* recovers it — so on every reconnect we
 *  run the same full sweep the ticker does (both rails), rather than waiting up to
 *  a full backstop tick after every other surface has already re-pulled. Both
 *  rails funnel through the one receive pump, so this can never overlap a ticker or
 *  push pass on the single MLS engine, and each rail's cursor dedups a reconnect
 *  that races a tick (idempotent, exactly as native).
 *
 *  Registered once, app-wide, from `startReceivePoll` — not per page — because the
 *  receive rail runs for the whole session. `reconnectTick` is a `writable(0)`
 *  that fires once on subscribe, so the seed value is skipped (the feed/
 *  notifications/contacts idiom); the callback outlives the session, so it is
 *  never unsubscribed. */
function subscribeReconnectSweep(): void {
  let firstTick = true;
  reconnectTick.subscribe(() => {
    if (firstTick) {
      firstTick = false;
      return;
    }
    // Suppressed with the push arm, not separately: native's
    // `FAUNA_E2E_SUPPRESS_CONV_PUSH` returns `None` for the whole push source,
    // and `subscribe_reconnects()` lives inside it — so a suppressed native
    // session has no reconnect sweep either. Mirroring that keeps the two knobs
    // describing the same two configurations on every app.
    if (convPushSuppressed) return;
    // A reconnect sweeps every rail, so it is a full cycle for the counters —
    // native's `Reconnected` arm expands the same `full_sweep!` its ticker does.
    void receivePump.cycle();
  });
}

/** Start the app-wide receive rail — both rails, both arms. Idempotent (at most
 *  one loop runs). Started from the root layout once an identity is present.
 *
 *  This is the **ticker arm**: every `pollIntervalMs()` it wakes both rails
 *  unconditionally. It is the *backstop*, not the delivery path — a push is a
 *  hint that is dropped under broadcast lag and never replayed across a reconnect
 *  gap (`transport.md` § Push events), so the sweep must keep running even though
 *  the push and reconnect arms now make delivery prompt. Native holds the
 *  identical stance: its `DEFAULT_CONV_POLL_SECS = 30` ticker was *not* slowed when
 *  pushes landed, and our `PROD_POLL_MS` is the same 30s.
 *
 *  The **push arm** (`subscribeReceivePushes`) and the **reconnect arm**
 *  (`subscribeReconnectSweep`) are registered once, here, so they live as long as
 *  the session rather than as long as a page. The reconnect arm is what closes the
 *  gap the backstop ticker only *masks*: without it, after a socket flap MLS
 *  delivery waited up to a full tick while every other surface re-pulled at once
 *  (the latency an over-load-attributed real-MLS e2e red was tracing). */
export async function startReceivePoll(): Promise<void> {
  if (pollStarted) return;
  pollStarted = true;
  await ensureWasm();
  subscribeReceivePushes();
  subscribeReconnectSweep();
  // The account runtime starts once the manager exists (`#lib/account-runtime`),
  // and the ticker below builds it only on a tick — up to a full interval
  // after the sign-in, 30 s in production, since a tick that saw no identity
  // has already armed its sleep. Every account-plane read in that window
  // (an unsubscribe's ledger read, a custody check) waits out the store's
  // bound and is refused not-ready. So a signed-in actor's arrival starts the
  // build at once, without waiting for the tick; withheld until the actor has
  // a home nest, because the build dials it.
  onSignedInActorChange(() => ensureAccountRuntime());
  for (;;) {
    const id = get(signedInIdentity);
    if (id?.secretHex) {
      try {
        // Built lazily here on the first tick with an actor secret (not at
        // poll start, where the identity may still be absent). The
        // `<handle>@<domain>` need not have resolved yet — the live
        // self-address cell picks it up when it lands (the identity
        // subscription above), so DM delivery is never delayed by identity
        // resolution.
        // Uncounted: the session-long loop (`getConversationsManager`).
        const already = manager;
        const built = already ?? (await buildConversationsManager());
        // The build resolves before its restore tail settles (`restoreTail`);
        // the first cycle over a build waits for it, so the MLS pass resumes
        // each channel from its restored watermark. Checked every tick, not
        // only on the one that built: another caller may have built the
        // manager first. Released at once when the build is retired.
        if (!already || !restoreTails.settled(built)) {
          await restoreTails.wait(built);
          refreshConversations();
        }
      } catch (e) {
        // Transient (disconnect / not-yet-connected) — retry next tick. Logged
        // on the TRANSITION (a new reason), not per tick: a build that keeps
        // failing is the reason no account runtime starts in this tab, and a
        // silent catch left that undiagnosable.
        const reason = String(e);
        if (reason !== lastPollBuildFailure) {
          lastPollBuildFailure = reason;
          logMessage('warn', 'fauna_web::conversations', `receive poll: manager build failed: ${reason}`);
        }
      }
      // Both rails, through the one pump — so a ticker sweep can never overlap a
      // push wake on the single MLS engine. FaunaMls is ungated; the SMTP rail
      // no-ops until mail is enabled (the recipient secret becomes derivable), so
      // enabling mail after load is picked up without a reload.
      //
      // `cycle()` marks this as a FULL cycle, so it is counted for
      // `convReceiveCycles` — the ticker, reconnect and poke arms are the cycle
      // triggers, exactly as native counts its own and not its single-rail push
      // wakes. Awaited: a stalled pass therefore parks this ticker too, which is
      // what stops a dead pump being re-armed (`#lib/receive-pump`).
      await receivePump.cycle();
    }
    // Published as `pollWake` so `setConvPollSecs` can re-arm this exact sleep;
    // a plain `setTimeout` would strand a wake on the previous cadence.
    await new Promise<void>((resolve) => {
      pollWake = {
        timer: setTimeout(() => {
          pollWake = null;
          resolve();
        }, pollIntervalMs()),
        resolve,
      };
    });
  }
}

// ── e2e command hook ────────────────────────────────────────────────────────
//
// The browser twin of linux's `conversations_*` bridge commands
// (`apps/fauna-linux/src/lib.rs`). The Playwright driver calls
// `window.__fauna_callCommand(action, payloadJson)` (see
// `tests/e2e-unified/drivers/web.py::call_command`); we route both the snapshot
// test-helper commands (`inject_inbound` / `create_mls_group` / `accept_recipient`,
// mock-backed) and the `real_*` / `{enable,disable}_real_faunamls` commands
// (tier_3 `test_fauna_mls_real_roundtrip`, real `FaunaMlsBackend` over the WS-RPC
// seam) — the browser twin of linux `conv_backend.rs`'s `e2e_*` drivers.

/** Whether the mock rail backends have been installed on the singleton. The web
 *  equivalent of linux's e2e-mode `host::manager()` install — done lazily on the
 *  first `conversations_*` command (which only ever fires under the e2e bridge),
 *  so production keeps its real SMTP + FaunaMls backends. */
let mocksInstalled = false;

// ── flavor-agnostic test-seam access ────────────────────────────────────────
//
// The wasm test seams exist ONLY in the `wasm-core-test` chunk flavor — they are
// gated on `libs/fauna-wasm`'s off-by-default `test-helpers` feature so a
// production bundle exports none of them (testing.md § convention 15). That means
// the generated `static/fauna_wasm.d.ts` does not declare them in the production
// flavor, while this module must type-check against WHICHEVER flavor was built
// last (`just web-check` builds the production one).
//
// So the seams are declared here by hand and reached through one guarded cast,
// rather than named on the generated type. Same problem and same answer as the
// onboarding chunk, which has needed it since it got its own test flavor
// (`#lib/onboarding/machine.svelte.ts`'s string-name dispatch). Declaring them as
// an intersection is safe against signature drift: under the test flavor the
// generated type declares them too, and TS merges the two into an overload set.
interface ConversationsTestSeams {
  installMockBackendsForTest(): void;
  foldersServeEnableForTest(ownerSecretHex: string, name: string, create: boolean): Promise<number>;
  reinstallRealFaunaMlsForTest(): boolean;
  createMlsGroupForTest(participants: string[]): string;
  injectSendFailure(threadId: string, reason: string): void;
  injectPageError(key: string, message: string): void;
  pageErrorDiagnosticForTest(): string | undefined;
  clearForTest(): void;
  seedResolvedLinkPreviewForTest(
    url: string, title: string, description: string, imageHash: string | undefined,
  ): void;
  injectInboundFromTestJson(payloadJson: string): void;
  evictThreadAttachmentsForTest(threadId: string, filename: string): number;
}

interface FeedTestSeams {
  injectPostsForTest(specs: unknown): void;
  injectErrorForTest(key: string, message: string): void;
  setCueRollupForTest(contentIds: string[]): Promise<void>;
  cueVerdictForTest(contentId: string): string;
  setCueHydrationHoldForTest(held: boolean): void;
  holdNextReloadForTest(): void;
  releaseHeldReloadForTest(): void;
}

/** Assert `m` came from a test-flavored wasm chunk and expose its seams.
 *
 *  THROWS when the seams are absent — i.e. the SPA is running the production wasm
 *  flavor. A test command must be honoured or fail loudly, never silently dropped
 *  (testing.md § convention 11); a `return` here would surface downstream as a
 *  product bug. The message names the recipe that builds the right flavor. */
// ── Unattested-member review ──
//
// The permanent Settings sub-page's data seam — thin wrappers over the wasm
// `WasmConversationsManager` methods (zero logic owed, priority #2).
// `memberReviewRemove` never takes a verdict: it always evicts first and
// persists only what the eviction earned, so this app cannot record
// `Removed` from its own reasoning — the one seam that can write it calls
// the one function that can earn it.

/** One open review item — mirrors the wasm `MemberReviewJs` (`person` as hex,
 *  `reasons` as wire strings via `MemberUnattestedReason::as_wire`). */
export interface MemberReview {
  person: string;
  reasons: string[];
}

/** One open refused scheduling change as the Events page paints it — the
 *  shared `refused_change_view` row (`ui/events.md` § Refused scheduling
 *  changes). The texts are `LocalizedText`s for `resolveLocalized`; `attempts`
 *  is present only past one attempt and rides the reason line; `lastRefusedAt`
 *  is epoch seconds (the page formats the date). */
export interface RefusedChange {
  key: string;
  headline: LocalizedText;
  author: LocalizedText;
  reason: LocalizedText;
  attempts: LocalizedText | null;
  lastRefusedAt: number;
}

/** The open refused changes, most recent attempt first — empty (the list stays
 *  absent) when none are open or the account store is not up yet. The sender
 *  handle is re-derived in Rust at every read. */
export async function refusedChanges(): Promise<RefusedChange[]> {
  const m = await getConversationsManager();
  return (await m.refusedChanges()) as RefusedChange[];
}

/** Dismiss one refused change (a local store write). Resolves to whether it
 *  was open — a sibling device may have dismissed it first. */
export async function dismissRefusedChange(key: string): Promise<boolean> {
  const m = await getConversationsManager();
  return m.dismissRefusedChange(key);
}

/** The shared row-text parts for one review item — mirrors
 *  `fauna_core::data::MemberReviewRowText`. `who` is the handle verbatim
 *  (as a `LocalizedText` whose `key` IS the handle — `resolveLocalized`
 *  falls back to the raw key on no i18n match, which is exactly right here)
 *  when one resolves, otherwise the shared "no longer in any of your
 *  groups" key. */
export interface MemberReviewRowText {
  who: LocalizedText;
  reasons: LocalizedText[];
}

/** One group a `CrossGroupEviction` could not clear, with the backend's reason. */
export interface EvictionFailure {
  thread: string;
  reason: string;
}

/** Why a raised seat is not clearable from the review surface — § Propagation
 *  rule (5)'s two blocking classes; mirrors `UnreachableSeatClass`. */
export type UnreachableSeatClass = 'ChatGroupNoThreadHere' | 'FolderChannel';

/** One raised seat the cross-group eviction cannot clear from here. */
export interface UnreachableSeat {
  channelHex: string;
  class: UnreachableSeatClass;
}

/** What a cross-group eviction actually achieved, per group — mirrors
 *  `fauna_conversations::eviction::CrossGroupEviction`. Deliberately not a
 *  boolean: a partial eviction is the ordinary outcome under a flaky link,
 *  and the whole honesty of the review surface turns on not rounding that
 *  to success. */
export interface CrossGroupEviction {
  evicted: string[];
  failed: EvictionFailure[];
  unreachable: UnreachableSeat[];
}

/** Read the open review roster (`fauna_client_config::load_member_reviews`
 *  via the shared wasm face). */
export async function memberReviewList(): Promise<MemberReview[]> {
  const m = await getConversationsManager();
  return (await m.memberReviewList()) as MemberReview[];
}

/** The shared row-text parts for one review item — consumed, never
 *  re-derived (`fauna_core::data::review_row_text`'s reason-selection and
 *  unnameable-person rules live once, shared). `handle` must be resolved
 *  BEFORE a `memberReviewRemove` call for the same person:
 *  `memberReviewHandleForPerson` reads live membership, so there is no seat
 *  left to read one off afterward. */
export async function memberReviewRowText(
  personHex: string,
  reasons: string[],
  handle: string | null,
): Promise<MemberReviewRowText> {
  const m = await getConversationsManager();
  return m.memberReviewRowText(personHex, reasons, handle ?? undefined) as MemberReviewRowText;
}

/** The handle `person` is seated under, in the owner's own conversations —
 *  `null` when conversations are not up yet or they hold no seat this
 *  manager can name. */
export async function memberReviewHandleForPerson(personHex: string): Promise<string | null> {
  const m = await getConversationsManager();
  return m.handleForPerson(personHex) ?? null;
}

/** Record **Keep** — closes every open item for `person` with no group
 *  changes. Resolves to whether anything was actually open (a concurrent
 *  device may have already answered — a success no-op, never a rejection). */
export async function memberReviewKeep(personHex: string): Promise<boolean> {
  const m = await getConversationsManager();
  return m.memberReviewKeep(personHex);
}

/** Record **Remove** — evicts `person` from every group of the owner's they
 *  are in NOW (re-derived, never from the stored item), then persists only
 *  whatever verdict the eviction earned. A partial eviction earns none: the
 *  review item stays open, and the resolved `evicted`/`failed`/`unreachable`
 *  fields are what the caller composes its own message from — the
 *  derivation is shared, the wording per-app. */
export async function memberReviewRemove(personHex: string): Promise<CrossGroupEviction> {
  const m = await getConversationsManager();
  return (await m.memberReviewRemove(personHex)) as CrossGroupEviction;
}

// ── Nostr succession-aftermath npub confirm ──
//
// The Nostr page's data seam — thin wrappers over the wasm
// `WasmConversationsManager` methods (zero logic owed, priority #2), the same
// shape as the member-review wrappers above.

/** Is the caller owed an npub confirmation right now — the Nostr page's
 *  nav-enter read (tui `nostr.rs::refresh_and_check_npub` is the reference).
 *  Best-effort: any unhappy answer already degrades to `false` inside the
 *  wasm call, so no separate try/catch is owed here. The stamp is on the
 *  account plane, so the read first waits out a runtime start still in
 *  flight (a page entered right after sign-in would otherwise read none). */
export async function npubConfirmationOwed(secretHex: string): Promise<boolean> {
  const m = await getConversationsManager();
  await accountRuntimeSettled();
  return m.npubConfirmationOwed(secretHex);
}

/** Record the owner's "yes, that's my npub" confirmation. `nowSecs` is the
 *  caller's own clock, epoch seconds. */
export async function confirmNostrNpub(secretHex: string, nowSecs: number): Promise<void> {
  const m = await getConversationsManager();
  await m.confirmNostrNpub(secretHex, nowSecs);
}

function testSeams<T extends object, S>(m: T, probe: keyof S & string, typeName: string): T & S {
  if (typeof (m as unknown as Record<string, unknown>)[probe] !== 'function') {
    throw new Error(
      `${typeName} has no test seam '${probe}': this SPA is running the PRODUCTION ` +
        `wasm flavor, which compiles the e2e injection seams out ` +
        `(testing.md § convention 15). Build the test flavor with \`just web-test\`.`,
    );
  }
  return m as T & S;
}

type WebdavServeReply = { ok: true; served_sets: number } | { ok: false; error: string };

/** The `serve_enable_folder` outcome slot the test agent reads
 *  (`tests/e2e-unified/web-bridge/agent.js`). */
function setWebdavServeReply(reply: WebdavServeReply | undefined): void {
  // `conversations.ts` is a production module (`NostrSettingsSection.svelte`
  // imports it), so the write itself carries the guard: convention 15 wants the
  // hook absent from a release bundle, and a production `vite build` folds this
  // constant to `false` and strips the block.
  if (__FAUNA_E2E_AUTOMATION__) {
    (window as unknown as { __fauna_webdav_serve_reply?: WebdavServeReply })
      .__fauna_webdav_serve_reply = reply;
  }
}

/** The conversations manager with its test seams, asserted present — restored
 *  (`getConversationsManager`), unless `restored` is false: the backend
 *  (re)installs, which seal nothing and must not wait out a launch outage of
 *  the replica read — a fixture that waited on them could never reach the
 *  step that ends the outage. */
async function conversationsSeams(
  restored = true,
): Promise<WasmConversationsManager & ConversationsTestSeams> {
  return testSeams<WasmConversationsManager, ConversationsTestSeams>(
    restored
      ? await getConversationsManager()
      : await trackRpc(() => buildConversationsManager()).then((m) => countedFace(m)),
    'installMockBackendsForTest',
    'WasmConversationsManager',
  );
}

/** Build the singleton + install mock backends once, for the snapshot commands. */
async function ensureManagerForTest(): Promise<WasmConversationsManager & ConversationsTestSeams> {
  const m = await conversationsSeams();
  if (!mocksInstalled) {
    m.installMockBackendsForTest();
    mocksInstalled = true;
  }
  return m;
}

/** The e2e commands this module owns — the explicit list the registry keys on, so a
 *  second domain claiming one of these fails at install rather than shadowing it
 *  (testing.md § convention 11). `feed_inject_posts` is here because the feed
 *  manager's inject seam is driven from this module's imports, not because it is a
 *  conversations command; it moves the day the feed grows its own command module. */
const CONVERSATIONS_COMMANDS = [
  'conversations_inject_inbound',
  'conversations_evict_attachment',
  'conversations_seed_resolved_link_preview',
  'conversations_create_mls_group',
  'conversations_inject_send_failure',
  'conversations_inject_page_error',
  'conversations_mark_receive_stopped',
  'conversations_begin_receive_loop',
  'conversations_accept_recipient',
  'conversations_enable_real_faunamls',
  'conversations_disable_real_faunamls',
  'conversations_real_resolve_send_new',
  'conversations_real_send',
  'conversations_real_add',
  'conversations_real_remove',
  'conversations_real_rename',
  'feed_inject_posts',
  'feed_inject_error',
  'feed_seed_cue_rollup_for_test',
  'feed_cue_verdict_for_test',
  'feed_cue_hydration_hold',
  'feed_hold_next_reload',
  'feed_release_held_reload',
  // WebDAV served-set fixture — here because it runs over this module's
  // conversations manager (the folders author's MLS engine), not because it is
  // a conversations command.
  'serve_enable_folder',
  // The receive loop's run-one-cycle-now poke — same action name on every app
  // (`fauna_e2e_agent::CONV_RECEIVE_NOW`), so a test spells one call.
  'conv_receive_now',
] as const;

/** Register this module's e2e commands. Called only from `#lib/e2e-automation`
 *  (test builds — testing.md § Test-agent build exclusion), so production bundles
 *  tree-shake it out entirely. The `window.__fauna_callCommand` hook itself is
 *  owned by `#lib/e2e-commands`. */
export function registerConversationsCommands(): void {
  registerE2eCommands(CONVERSATIONS_COMMANDS, handleConversationsCommand);
}

/** Throw the page error a membership/label gesture just stamped, if any.
 *  `confirmAddParticipant`, `removeParticipant` and `renameThread` resolve
 *  normally even when their wire op failed: they report ONLY through the
 *  manager's page error. So an agent arm awaiting one must read that back, or
 *  it acks green for an op the nest refused (`e2e-conventions.md` § convention
 *  11). The throw is web's loud channel: it propagates into the driver call.
 *  Twin of tui's and linux's `conv_backend.rs::page_error` and windows'
 *  `ConversationsCommands.ThrowOnPageError`. */
function throwOnPageError(
  m: { pageErrorDiagnosticForTest(): string | undefined },
  action: string,
): void {
  const diagnostic = m.pageErrorDiagnosticForTest();
  if (diagnostic) {
    throw new Error(`${action}: ${diagnostic}`);
  }
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
async function handleConversationsCommand(action: string, p: any): Promise<unknown> {
  {
    switch (action) {
      case 'conversations_inject_inbound': {
        const m = await ensureManagerForTest();
        // The payload goes to the SHARED parser whole
        // (`ConversationsManager::inject_inbound_from_test_payload`, the one tui
        // and linux call in process): `recipients` and the mail rail's real-self
        // resolution, attachments (cached via `make_attachment_for_test`), labels,
        // `is_own` and `force_subject_change` all behave as they do on every other
        // app, and a key added to the payload reaches web with no edit here.
        m.injectInboundFromTestJson(JSON.stringify(p ?? {}));
        refreshConversations();
        return null;
      }
      case 'conversations_evict_attachment': {
        // Drop a thread's cached attachment bytes the way the store's budget
        // eviction does (the shared `evict_thread_attachments_for_test`). Nothing
        // evicted is a FAILED command, never an ack (convention 11): a render
        // asserted after a no-op evict witnesses nothing.
        const m = await ensureManagerForTest();
        const threadId = String(p?.thread_id ?? '');
        const filename = String(p?.filename ?? '');
        const evicted = m.evictThreadAttachmentsForTest(threadId, filename);
        if (evicted === 0) {
          throw new Error(
            `conversations_evict_attachment: no resident attachment named ${JSON.stringify(filename)} ` +
              `in thread ${JSON.stringify(threadId)}`,
          );
        }
        refreshConversations();
        return null;
      }
      case 'conversations_seed_resolved_link_preview': {
        // Stamp a pre-resolved link-preview (`PreviewState::Resolved`) for a URL so an
        // injected bubble's `LinkPreview` block folds `Resolved` and the bubble paints the
        // `link-preview-card` (render-model.md § D4) — the conversations twin of the feed's
        // `link_preview` inject spec. The resolve is mocked here (tier_2), exactly as
        // `test_feed_link_preview.py` mocks it: a real resolve needs a live nest OpenGraph
        // fetch. `image_hash` absent → `undefined` → `None` (og:image omitted from the card).
        const m = await ensureManagerForTest();
        m.seedResolvedLinkPreviewForTest(
          p.url, p.title ?? '', p.description ?? '', p.image_hash ?? undefined,
        );
        refreshConversations();
        return null;
      }
      case 'conversations_create_mls_group': {
        const m = await ensureManagerForTest();
        m.createMlsGroupForTest(p.participants ?? []);
        refreshConversations();
        return null;
      }
      case 'conversations_inject_send_failure': {
        // Stamp the shared ComposeState.send_state = Failed { reason } on a
        // thread + select it, so the page surfaces it on `error-message`
        // (conversations.md § Errors & edge cases). Browser twin of linux
        // `handle_conversations_inject_send_failure`.
        const m = await ensureManagerForTest();
        m.injectSendFailure(p.thread_id, p.reason);
        refreshConversations();
        return null;
      }
      case 'conversations_inject_page_error': {
        // Stamp ConversationsSnapshot.error — the membership/label twin of
        // conversations_inject_send_failure, same reason: no product path
        // fails one of those ops on demand (conversations.md § Errors & edge
        // cases).
        const m = await ensureManagerForTest();
        m.injectPageError(p.key, p.message);
        refreshConversations();
        return null;
      }
      case 'conversations_mark_receive_stopped': {
        // Stand up the dead receive rail: set the same `receiveRailStalled`
        // store the pump's `onStalledChange` sets when a pass outruns its
        // ceiling, so the page's `receive_stopped` notice renders exactly as
        // for a real stall (conversations.md § Errors & edge cases). Web twin
        // of `ConversationsManager::mark_receive_stopped_for_test`.
        markReceiveStoppedForTest(receiveRailStalled);
        return null;
      }
      case 'conversations_begin_receive_loop': {
        // What a fresh pump pass does on recovery (`setStalled(false)`):
        // retire the stall notice. Web twin of `begin_receive_loop`.
        beginReceiveLoopForTest(receiveRailStalled);
        return null;
      }
      case 'conversations_accept_recipient': {
        // Commit the typed recipient chip on the REAL manager. This is a genuine
        // UI action — the bridge's keyboard-Enter substitute (Windows SendInput
        // can't reach a non-foreground UI; web uses it for parity) — NOT a
        // snapshot injection, so it must use `getConversationsManager()` (like the
        // `conversations_real_*` commands), NOT `ensureManagerForTest()`. The
        // latter calls `installMockBackendsForTest()`, which replaces the real
        // `SmtpBackend`/`FaunaMls` rails with no-op `MockRailBackend`s — so a
        // subsequent compose-send resolved the MOCK and returned a synthetic Ok
        // (echo rendered) WITHOUT issuing `fauna.email.send`, silently swallowing
        // every web first-party send to an external recipient.
        const m = await getConversationsManager();
        // **Probe first, then commit** — the same order this command's own door
        // drives (`+page.svelte::onRecipientKeydown`: `resolveRecipient()` then
        // `acceptCurrentRecipientChip()`), and the same order tui
        // (`conversations/mod.rs::accept_recipient`) and linux
        // (`conv_backend::e2e_accept_recipient`) settled on. Committing without
        // the probe can only ever use the format-only parse, and
        // `try_parse_typed_address` cannot produce `TypedAddress::Fauna` by
        // design, so a typed Fauna handle or 64-hex actor id would commit no
        // chip at all over the agent while working for a real user. The picker's
        // 30 ms debounce usually beats us to it, which is why web has not felt
        // this — but the agent must not depend on a race it does not control.
        await m.resolveRecipient();
        // The manager picks the active picker (add-participant overlay takes
        // priority over new-thread compose) — mirrors linux's
        // `accept_current_recipient_chip`.
        if (!m.acceptCurrentRecipientChip()) {
          // Convention 11: a recognised arm that declines must say so. This
          // returned `null` regardless, so a chip that failed to commit acked
          // green and surfaced ~5 s later as the action layer's generic "chip
          // not added" — a downstream read that names neither the command nor
          // the reason. Same shape as `conversations_real_resolve_send_new`'s
          // own guard, which has always thrown here.
          throw new Error(
            'conversations_accept_recipient: nothing committed — the active ' +
              'picker had no resolvable recipient (empty input, or an address ' +
              'that resolved to no chip)',
          );
        }
        // The page's own chip-commit door does the same: the compose's list-send
        // texts (`dm-compose-list-*`) are re-derived once a chip commits.
        await m.refreshListSend();
        refreshConversations();
        return null;
      }

      // ── real-wire FaunaMls (tier_3 test_fauna_mls_real_roundtrip) ─────────
      //
      // The real path uses `getConversationsManager()` (NOT
      // `ensureManagerForTest`, which would install mocks): the manager singleton
      // already wired the real `FaunaMlsBackend` over `WsConversationsRpc` at
      // construction. `reinstallRealFaunaMlsForTest` re-registers it in case an
      // earlier snapshot test (same session-cached page) installed mocks. Mirrors
      // linux `conv_backend.rs` `request_e2e_activation` + the `e2e_*` drivers.

      case 'conversations_enable_real_faunamls': {
        // Not the restored getter: activation does not wait for the replica
        // restore (native's shape — its receive loop does), so a device that
        // launches into a replica outage still activates.
        const m = await conversationsSeams(false);
        m.reinstallRealFaunaMlsForTest();
        mocksInstalled = false;
        // Login-time replenish so peers can fetch a package to add us to a group.
        // Fire-and-forget + best-effort + idempotent, mirroring linux `activate`
        // (which spawns the publish rather than blocking activation) — keeps
        // `enable` off the key-package round-trip's critical path. After the
        // restore, like the build's own mint: into the restored provider.
        // (`m` is the counted face in a test build, never the key the tails are
        // held under — so the wait goes through the restored build itself.)
        void buildRestoredConversationsManager()
          .then(() => m.ensureKeypackages(KEYPACKAGE_TARGET))
          .then(() => m.ensureLastResortKeypackage())
          .catch((e) => {
            console.warn('ensure keypackages (enable real faunamls):', e);
            logMessage('warn', 'fauna_web::conversations', `ensure keypackages (enable real faunamls): ${e}`);
          });
        convRealBackendActive.set(true);
        return null;
      }
      case 'conversations_disable_real_faunamls': {
        // Restore the FaunaMls mock backend (test-ordering safety net): activation
        // replaced the mock for the rest of the session-cached page, so a snapshot
        // test running after the real-wire test would otherwise hit the real
        // backend. Mirrors linux `disable_e2e_real_backend`.
        const m = await conversationsSeams(false);
        m.installMockBackendsForTest();
        mocksInstalled = true;
        convRealBackendActive.set(false);
        return null;
      }
      case 'conversations_real_resolve_send_new': {
        // Resolve the typed recipient through the REAL backend probe (no actor_id
        // injection): the recipient picker's `resolveRecipient` asks the boolean
        // `fauna.conversations.keypackage.addressable` to promote a 64-hex actor id to a
        // `Fauna` chip, then `sendNewThread` bootstraps the group (fetch key
        // package → create MLS group → deliver Welcome → post Application envelope).
        const m = await getConversationsManager();
        // A NEW conversation with exactly this recipient: discard any stashed
        // new-thread draft first — `startNewConversation` keeps one by design, so
        // an earlier test's seeded chip would otherwise ride into this send (tui's
        // `e2e_resolve_send_new` has the full reason).
        m.cancelNewConversation();
        m.startNewConversation();
        m.setNewThreadRecipientInput(p.recipient);
        await m.resolveRecipient();
        if (!m.acceptCurrentRecipientChip()) {
          throw new Error(
            `recipient '${p.recipient}' did not resolve to a chip (not a reachable Fauna actor?)`,
          );
        }
        m.setNewThreadBody(p.body ?? '');
        await m.sendNewThread();
        refreshConversations();
        return null;
      }
      case 'conversations_real_send': {
        // Send on an existing thread (a forked-but-unbound group bootstraps lazily).
        const m = await getConversationsManager();
        m.setComposeBody(p.thread_id, p.body ?? '');
        await m.send(p.thread_id);
        refreshConversations();
        return null;
      }
      case 'conversations_real_add': {
        // Add the peer (actor_id injected) to the thread: bound group → MLS Commit
        // + Welcome; 1:1 → forks a fresh group (snapshot-only until its first send).
        const m = await conversationsSeams();
        m.openAddParticipant(p.thread_id);
        m.setAddParticipantRecipientInput(p.peer_handle);
        m.acceptAddParticipantFaunaChip(p.peer_handle, p.peer_actor_id_hex);
        await m.confirmAddParticipant();
        refreshConversations();
        throwOnPageError(m, action);
        return null;
      }
      case 'conversations_real_remove': {
        // Remove the peer (actor_id injected) from a bound group (MLS Commit, no
        // Welcome). `peer_handle` must match the one used at add — the snapshot
        // removal keys on the handle; the wire op finds the leaf by actor_id.
        const m = await conversationsSeams();
        await m.removeParticipant(p.thread_id, p.peer_handle, p.peer_actor_id_hex);
        refreshConversations();
        throwOnPageError(m, action);
        return null;
      }
      case 'conversations_real_rename': {
        // Rename a bound group (posts the encrypted GroupMeta::NameChanged envelope).
        const m = await conversationsSeams();
        await m.renameThread(p.thread_id, p.label);
        refreshConversations();
        throwOnPageError(m, action);
        return null;
      }
      // ── feed snapshot injection (tier_2 unverified-source-badge) ─────────
      case 'feed_inject_posts': {
        // Inject a `Loaded` post list straight onto the shared feed snapshot so
        // the page paints posts with an arbitrary `verification` — the only way
        // to exercise the `Failed` unverified-source-badge render (a real signed
        // post is only ever `Unchecked`/`Verified`). The wasm side builds each
        // post's `document` from its `body` in Rust, so JS sends only plain
        // specs. Browser twin of linux `handle_feed_inject_posts`.
        const m = testSeams<WasmFeedManager, FeedTestSeams>(
          await getFeedManager(),
          'injectPostsForTest',
          'WasmFeedManager',
        );
        m.injectPostsForTest(p.posts ?? []);
        refreshFeed();
        return null;
      }
      case 'feed_inject_error': {
        // Stamp the feed snapshot's `error` — the state a failed background
        // fetch leaves — so the page surfaces it on `error-message`. There is
        // no *product* path that fails a feed fetch on demand. Browser twin of
        // tui's `feed_inject_error`. `{key: string, message: string}`.
        const m = testSeams<WasmFeedManager, FeedTestSeams>(
          await getFeedManager(),
          'injectErrorForTest',
          'WasmFeedManager',
        );
        const key = typeof p.key === 'string' && p.key !== '' ? p.key : 'feed.error_load';
        const message = typeof p.message === 'string' ? p.message : 'feed load failed';
        m.injectErrorForTest(key, message);
        refreshFeed();
        return null;
      }
      case 'feed_hold_next_reload': {
        // Arm the feed manager's one-shot reload hold: the NEXT reload publishes
        // the list it kept or cleared, then parks before its fetch until
        // `feed_release_held_reload` (`feed.md` § The read model). A web gesture
        // is a DOM event the driver never awaits, so unlike tui's agent nothing
        // here has to start-rather-than-await a feed op while it is armed.
        testSeams<WasmFeedManager, FeedTestSeams>(
          await getFeedManager(),
          'holdNextReloadForTest',
          'WasmFeedManager',
        ).holdNextReloadForTest();
        return null;
      }
      case 'feed_release_held_reload': {
        // Release the parked reload (or disarm a hold none reached yet).
        testSeams<WasmFeedManager, FeedTestSeams>(
          await getFeedManager(),
          'releaseHeldReloadForTest',
          'WasmFeedManager',
        ).releaseHeldReloadForTest();
        return null;
      }
      case 'serve_enable_folder': {
        // Arrange a WebDAV-served, content-keyed folder — the fixture step
        // `helpers/webdav_roundtrip.py::serve_enable_folder` runs before a real
        // WebDAV client PUTs/GETs. Web twin of tui's arm of the same name: create
        // the set when asked, then the production `FoldersAuthor::serve_set`. The
        // outcome is published as `webdav_serve_reply` in tui's exact wire shape
        // (`{ok: true, served_sets}` / `{ok: false, error}`), cleared at the start
        // and set before this resolves, so the helper's first poll never reads a
        // stale value. `{folder: string, create?: boolean}`.
        setWebdavServeReply(undefined);
        try {
          const folder = typeof p.folder === 'string' ? p.folder : '';
          if (!folder) throw new Error('payload needs a non-empty `folder`');
          const secret = get(identity)?.secretHex ?? accountsTabSessionMaterial()?.secret_hex;
          if (!secret) throw new Error('no identity on this seat (not logged in?)');
          const m = await conversationsSeams();
          const served = await m.foldersServeEnableForTest(secret, folder, p.create === true);
          setWebdavServeReply({ ok: true, served_sets: served });
        } catch (e) {
          setWebdavServeReply({ ok: false, error: e instanceof Error ? e.message : String(e) });
        }
        return null;
      }
      case 'feed_seed_cue_rollup_for_test': {
        // Seed the live engagement-cue engine with a real `cues:v1` nest row (a
        // real network round trip, unlike `feed_inject_posts` above), so web's
        // capture-less client can reach "Clear activity data" with something to
        // actually delete. Browser twin of tui/windows' same-named seam.
        const m = testSeams<WasmFeedManager, FeedTestSeams>(
          await getFeedManager(),
          'setCueRollupForTest',
          'WasmFeedManager',
        );
        await m.setCueRollupForTest((p.content_ids as string[] | undefined) ?? []);
        refreshFeed();
        return null;
      }
      case 'feed_cue_verdict_for_test': {
        // Read the live engagement-cue engine's verdict for one item and
        // whether it has hydrated from the nest yet — how a second seat
        // witnesses that it starts from the rollup the first collected.
        // Returns `{hydrated, verdict}` as a JSON string. Browser twin of
        // tui/linux's same-named arm.
        const m = testSeams<WasmFeedManager, FeedTestSeams>(
          await getFeedManager(),
          'cueVerdictForTest',
          'WasmFeedManager',
        );
        return m.cueVerdictForTest((p.content_id as string | undefined) ?? '');
      }
      case 'feed_cue_hydration_hold': {
        // Set or clear the e2e cue-hydration hold on the live manager — the
        // browser twin of tui/linux's `FAUNA_E2E_CUE_HYDRATION_HOLD_FILE`,
        // which wasm32 cannot read. Set before the feed page first mounts, it
        // parks `hydrateCues` before its fetch (and so the capture, which starts
        // only once hydrated); cleared, the parked hydrate goes on.
        const m = testSeams<WasmFeedManager, FeedTestSeams>(
          await getFeedManager(),
          'setCueHydrationHoldForTest',
          'WasmFeedManager',
        );
        m.setCueHydrationHoldForTest(Boolean(p.held));
        return null;
      }
      case 'conv_receive_now': {
        // Convention 14's `run_now` for the receive rail — the web twin of
        // native's `ConversationsSession::poke_receive_cycle`. Drives the one
        // pump every other arm drives (`convReceiveNow`), so the poked cycle is
        // the real delivery path. Fire-and-forget: the barrier is
        // `conv_receive_cycles`, not this ack.
        convReceiveNow();
        return null;
      }
      default:
        // Unreachable: the registry only routes CONVERSATIONS_COMMANDS here, and an
        // action outside the whole table throws in `installCommandHook`. Kept so
        // adding a name to the list above without a case fails loudly rather than
        // resolving `undefined` (convention 11).
        throw new Error(
          `${action} is declared in CONVERSATIONS_COMMANDS but has no case — ` +
            `implement it or remove it from the list`,
        );
    }
  }
}
