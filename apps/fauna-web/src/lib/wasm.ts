import { asset } from '$app/paths';
import { registerIdentityStoreChunk } from './identity-store';
import type { WasmContactOverlays, WsRpcClient, WasmUploadPayload } from '../../static/fauna_wasm.js';
import type { LocalizedText } from '#lib/i18n/localized';
import type { ImportTotals } from '#lib/mail-import-confirm';
import type { Possibility } from '#lib/possibility';
import { layoutClass, type LayoutClass, type Placement, type Presentation, type Relevance } from '#lib/presentation';
import type { FolderDestinationPlace, WizardSnapshot } from '#lib/devices-machine';
// Type-only (erased at build, so no runtime cycle with rpc.ts, which imports this
// module): `ObligationAction` is the `fauna.moderation.actions` wire row and stays
// owned by its rpc module — the merge below takes it as the queue's server half.
import type {
  AdminPendingAction,
  AdminUser,
  ObligationAction,
  StolenOutcome,
  EmailFilter,
  BackupDestination,
  MutedKeyword,
  MutedKeywordLevel,
  NodeLeg,
  FamilyApprovalEntry,
  FeatureRow,
} from '#lib/rpc';
import type {
  IssuerForcedArm,
  IssuerForcedConfirmView,
  IssuerKeyRow,
  IssuerKeyView,
} from '#lib/admin-oauth-keys';
import type { MdDecoration, MdRevealRange, ComposeMarkerPlan } from '#lib/markdown-decorations';
import type { OverlayFace } from '#lib/contact-overlay';
import type { AskRules, FeedRequestState } from '#lib/ward-asks';
import type { DeadGenerations, LetGoOutcome } from '#lib/recovery-let-go';
import type {
  Block,
  BlockCaret,
  BlockEdit,
  BlockId,
  GestureResult,
  NoteDocument,
  StructuralGesture,
  WasmNoteLine,
} from '#lib/notes';
import type { RenderBlock, RenderDocument, QuotedPostEmbed, ResolvedLinkPreview } from '#lib/document';
// Type-only (erased at build, so no runtime cycle with task-delegation.ts,
// which imports this module) — see the `#lib/rpc` note above.
import type { RunnerStatus, PinOption } from '#lib/task-delegation';
import { classifyChallengeError } from './auth-errors';
import { wireCriticalAlertsSource, type CriticalAlertRow } from './critical-alerts';
import { localTimestamp } from './value-format';

// Re-export the typed silent-challenge errors + classifier so existing call
// sites keep importing them from `#lib/wasm`.
export { classifyChallengeError, NestOutdatedError, TransientAuthError, NestIdentityChangedError } from './auth-errors';

let wasmModule: typeof import('../../static/fauna_wasm.js') | null = null;
let wasmInit: Promise<void> | null = null;

/** Initialize the wasm module exactly once per page load. The init *promise* is
 *  memoized (not just the result): two concurrent callers `await` the SAME
 *  in-flight init, so `mod.default()` runs once. Without this, a second
 *  concurrent call would re-run `mod.default()` and reset wasm linear memory —
 *  wiping module statics like `fauna_log`'s ring (and any other shared-crate
 *  global) that a peer caller had already seeded. A hard reload re-evaluates the
 *  module → both refs reset → init runs again. */
export function ensureWasm(): Promise<void> {
  if (wasmModule) return Promise.resolve();
  if (!wasmInit) {
    wasmInit = (async () => {
      const mod = await import('../../static/fauna_wasm.js');
      await mod.default(asset('fauna_wasm_bg.wasm'));
      // The identity store's key, if this page holds it, goes in before
      // anything reads the registry through this chunk (identity-store.ts).
      registerIdentityStoreChunk(mod);
      wasmModule = mod;
      // A test build re-arms a held outbox drain before anything can run a
      // pass on this fresh instance — see `OUTBOX_DRAIN_HOLD_STORAGE_KEY`.
      if (__FAUNA_E2E_AUTOMATION__) reapplyOutboxDrainHold(mod);
      // This chunk hosts the session-start critical-alert sweep's registry
      // (`src/critical_alerts.rs` — `runCriticalAlertSweep` in `src/rpc.rs`
      // posts to it) — wire it into the shared shell store the moment the
      // core chunk loads, exactly as `wasm-atproto-settings.ts` wires
      // feeder #1's chunk.
      wireCriticalAlertsSource({
        subscribe: (onChanged) => mod.subscribeCriticalAlerts({ onChanged }),
        active: () => JSON.parse(mod.criticalAlertsActive()) as CriticalAlertRow[],
        clearAll: () => mod.clearAllCriticalAlerts(),
      });
    })().catch((e) => {
      wasmInit = null;
      throw e;
    });
  }
  return wasmInit;
}

function wasm() {
  if (!wasmModule) throw new Error('WASM not initialized — call ensureWasm() first');
  return wasmModule;
}

/** The post-claim serving-enablement step's progress — the web read of
 *  `fauna_e2e_agent::SERVING_ENABLEMENT_KEY`, parsed from the shared Rust
 *  derivation (`serving_enablement_json`), never re-built here. The step runs
 *  inside this core chunk (`applyServingEnablement` in `#lib/rpc`), so before
 *  the chunk loads it cannot have run: the empty run list is the honest answer. */
export type ServingEnablement = {
  started: number;
  completed: number;
  runs: {
    actor_id: string;
    decided: { email: boolean; caldav: boolean; carddav: boolean; webdav: boolean };
    completed: boolean;
    outcome: "running" | "succeeded" | "refused" | "abandoned";
    refused: { step: string; message: string }[];
  }[];
};
export function servingEnablement(): ServingEnablement {
  if (!wasmModule) return { started: 0, completed: 0, runs: [] };
  return JSON.parse(wasmModule.servingEnablementJson()) as ServingEnablement;
}

/** This tab's account runtime — the faces over `fauna-wasm`'s
 *  `account_runtime` module, the one runtime this tab hosts
 *  (`#lib/account-runtime` owns its lifecycle). Every read answers "none"
 *  while the core chunk is not loaded: no runtime can run before it. */
export async function accountRuntimeShutdown(): Promise<void> {
  if (!wasmModule) return;
  await wasmModule.accountRuntimeShutdown();
}
/** The sign-out stop: retire this browser's enrollment, then shut the runtime
 *  down (`AccountStoreHandle::shutdown_for_sign_out`). A no-op when none runs. */
export async function accountRuntimeShutdownForSignOut(): Promise<void> {
  if (!wasmModule) return;
  await wasmModule.accountRuntimeShutdownForSignOut();
}
/** The hosts' one stop budget (`ACCOUNT_RUNTIME_STOP_BUDGET`), in ms — never
 *  re-spelled here. `0` before the core chunk loads: no runtime can run then,
 *  so there is nothing to wait for. */
export function accountRuntimeStopBudgetMs(): number {
  return wasmModule?.accountRuntimeStopBudgetMs() ?? 0;
}
/** The sign-out record's faces over `fauna-wasm`'s `account_scope`
 *  (`#lib/accounts` owns their use). Record the sign-out for every account the
 *  registry names plus `signedInActor` — synchronous, so the gesture writes it
 *  before its first await; `false` when the core chunk is not loaded yet. */
export function signOutRecordBegin(signedInActor: string | undefined): boolean {
  if (!wasmModule) return false;
  wasmModule.signOutRecordBegin(signedInActor);
  return true;
}
/** Whether a confirmed sign-out's credential wipe is still owed. `false` before
 *  the core chunk loads, where the identity read answers "none" anyway. */
export function signOutWipeOwed(): boolean {
  return wasmModule?.signOutWipeOwed() ?? false;
}
/** The accounts whose store {@link signOutFinishRecorded} would erase right
 *  now — what a load puts to the other-tab probe before it sweeps. */
export async function signOutPlannedErase(): Promise<string[]> {
  await ensureWasm();
  return wasm().signOutPlannedErase();
}
/** What a finished sign-out record left: whether one was found, and the
 *  shared residue line when account stores are still in this browser. */
export interface SignOutFinish {
  found: boolean;
  residue?: LocalizedText;
}
/** Do what the sign-out record owes — the credential wipe if it has not run,
 *  then each recorded account's store erase, bounded. `eraseRefused` is the
 *  caller's other-tab probe over {@link signOutPlannedErase}: when set, no
 *  store is erased and every planned account stays recorded. */
export async function signOutFinishRecorded(eraseRefused: boolean): Promise<SignOutFinish> {
  await ensureWasm();
  return (await wasm().signOutFinish(eraseRefused)) as SignOutFinish;
}
/** The conversations-engine role's faces over `fauna-wasm` — the Web Lock
 *  `conversationsManager` takes before any engine exists, whose model and two
 *  postures `fauna_mls::engine_role` owns (`#lib/conversations` and
 *  `#lib/accounts` are their callers). The accounts among `actorIds` whose
 *  role ANOTHER tab of this browser holds — or whose serving-presence lock
 *  another tab declares — right now: the erase's question, this tab's own
 *  holds never counted; degrades open. */
export async function actorsServedByAnotherTab(actorIds: readonly string[]): Promise<string[]> {
  await ensureWasm();
  return await wasm().actorsServedByAnotherTab([...actorIds]);
}
/** The serving-presence lock's faces over `fauna-wasm` (model:
 *  `fauna_client_accounts::web_serving_presence`): this tab declares the
 *  account its identity is — a queued SHARED Web Lock, skipped without a lock
 *  manager — so an erase in a sibling tab sees it whether or not this tab runs
 *  the account's engine. `store.ts`'s one identity subscription is the caller. */
export async function takeServingPresence(actorId: string): Promise<void> {
  await ensureWasm();
  await wasm().takeServingPresence(actorId);
}
/** Withdraw this tab's serving declaration for `actorId` (every account with
 *  none). */
export async function releaseServingPresence(actorId?: string): Promise<void> {
  await ensureWasm();
  await wasm().releaseServingPresence(actorId);
}
/** Why a remove-account refuses, or `null` when it may proceed. */
export type RemoveAccountBlock = 'this_tab' | 'other_tab' | 'carry_owed' | null;
/** Remove-account's question, in the ruling's order: `'this_tab'` when
 *  `actorId` is `servedHere` (this tab's signed-in actor), else `'other_tab'`
 *  when another tab holds its role, else `'carry_owed'` when it is a retired
 *  identity whose outbox this browser has not carried to its successor yet. */
export async function removeAccountBlock(
  actorId: string,
  servedHere: string | null | undefined,
): Promise<RemoveAccountBlock> {
  await ensureWasm();
  return await wasm().removeAccountBlock(actorId, servedHere ?? undefined);
}
/** Whether a rejected `conversationsManager` build is the role's refusal —
 *  another tab serves the account, or no lock manager can prove this tab is
 *  alone — rather than a build that failed for another reason. */
export function isConversationsEngineRoleRefusal(e: unknown): boolean {
  return wasmModule?.isConversationsEngineRoleRefusal(e) ?? false;
}
/** Hand this tab's conversations-engine role back: `actorId`'s alone, or every
 *  one this tab holds when absent. Nothing to release before the core chunk
 *  loads — no build can have taken one. */
export async function releaseConversationsEngineRole(actorId?: string): Promise<void> {
  if (!wasmModule) return;
  await wasmModule.releaseConversationsEngineRole(actorId);
}
/** The standing refusal of this browser's enrollment — the one rendered
 *  sentence (`EnrollmentRefusal::notice`) — or `null`. */
export async function accountEnrollmentNotice(): Promise<string | null> {
  if (!wasmModule) return null;
  return (await wasmModule.accountEnrollmentNotice()) ?? null;
}
/** The store-change notice (`#lib/store-change` is its one caller): resolves
 *  with the notice count once it differs from `seen`, `undefined` when this
 *  tab hosts no runtime or the runtime stopped while waiting. Never rejects. */
export async function accountStoreChangedAfter(seen: number): Promise<number | undefined> {
  if (!wasmModule) return undefined;
  return (await wasmModule.accountStoreChangedAfter(seen)) ?? undefined;
}
/** The `sync_devices` row this browser's enrollment registered on, or `null`. */
export async function accountEnrolledDeviceRow(): Promise<string | null> {
  if (!wasmModule) return null;
  return (await wasmModule.accountEnrolledDeviceRow()) ?? null;
}
/** Who holds this account's generation-key escrow, as lowercase hex — the
 *  escrow-holder badge's source — or `null` while no runtime runs or the read
 *  failed (keep what was last painted). */
export async function accountEscrowHolders(): Promise<string[] | null> {
  if (!wasmModule) return null;
  return (await wasmModule.accountEscrowHolders()) ?? null;
}
/** The keyless-posture marker (`devices.md` § Custody facet piece 1) for each
 *  roster row's enrolled principal, in order — `true` paints
 *  `device-keyless-posture-badge`. Every unknown answers `false` (no badge),
 *  so a page without a runtime simply paints none. */
export async function accountKeylessPosture(principals: (string | null)[]): Promise<boolean[]> {
  if (!wasmModule) return principals.map(() => false);
  return await wasmModule.accountKeylessPosture(principals);
}
/** The let-go's clock face: the shared line's mint date, rendered in JS
 *  because wasm has no OS timezone database (`fauna-wasm`'s
 *  `generation_let_go` module docs). */
const letGoDate = (ms: number): string => new Date(ms).toLocaleDateString();
/** `recovery-kit-let-go-button`'s answer over the section's last dead read
 *  and the typed confirm word — `generation_let_go::let_go_possibility`
 *  (absent while nothing is dead, blocked until the word, else possible). The
 *  button paints from it and the let-go asks it again; the SPA compares no word
 *  itself. Throws until `ensureWasm()` resolves — ask it through
 *  `#lib/form-gate`'s `askPossibility`. */
export function recoveryLetGoPossibility(dead: DeadGenerations | null, confirmWord: string): Possibility {
  return wasm().recoveryLetGoPossibility(dead ?? { generation_ids: [], unreadable_status: null }, confirmWord) as Possibility;
}
/** The account runtime's dead generations — the Recovery kit let-go's render
 *  read. Never rejects: no runtime, or a failed read, is the empty answer. */
export async function recoveryDeadGenerations(): Promise<DeadGenerations> {
  if (!wasmModule) return { generation_ids: [], unreadable_status: null };
  return (await wasmModule.recoveryDeadGenerations(letGoDate)) as DeadGenerations;
}
/** `recovery-kit-let-go-button` — let go of the listed generations, then
 *  re-read. Rejects with the reason `let_go_failed` words. */
export async function recoveryLetGo(generationIds: string[]): Promise<LetGoOutcome> {
  await ensureWasm();
  return (await wasm().recoveryLetGo(generationIds, letGoDate)) as LetGoOutcome;
}
/** The shared `PumpCyclesView` — `fauna_e2e_agent::ACCOUNT_PUMP_CYCLES_KEY`'s
 *  body; `runtime: false` before the chunk loads, as while no runtime runs. */
export type AccountPumpCycles = { started: number; completed: number; runtime: boolean; holder: boolean };
export function accountPumpCycles(): AccountPumpCycles {
  if (!wasmModule) return { started: 0, completed: 0, runtime: false, holder: false };
  return JSON.parse(wasmModule.accountPumpCyclesJson()) as AccountPumpCycles;
}
/** Test-only: the `device_set_state` command's body — this browser's own
 *  account-runtime read of one device's `fauna.state.device-set` plane row, the
 *  shared reader every hosting app answers with. The export exists only in the
 *  `wasm-core-test` flavor (`libs/fauna-wasm`'s `test-helpers` feature —
 *  testing.md § convention 15), so it is reached off the module record and
 *  THROWS on a production bundle instead of failing silently (convention 11). */
export async function accountDeviceSetState(deviceIdHex: string): Promise<unknown> {
  await ensureWasm();
  const fn = (wasm() as unknown as Record<string, unknown>).accountDeviceSetStateJsonForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'accountDeviceSetStateJsonForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  return JSON.parse(await (fn as (id: string) => Promise<string>)(deviceIdHex));
}
/** Test-only: the `folder_set_custody` command's body — which content-key
 *  generations this browser's folder custody holds for one shared set (a
 *  version and a one-way key fingerprint each), the shared reader every
 *  hosting app answers with (`fauna_client_folders::custody::
 *  read_held_generations`). Same `wasm-core-test`-only gating as
 *  `accountDeviceSetState`; THROWS on a production bundle, and REJECTS on a
 *  refused selector. */
export async function accountFolderSetCustody(
  setName: string | undefined,
  channelIdHex: string | undefined,
): Promise<unknown> {
  await ensureWasm();
  const fn = (wasm() as unknown as Record<string, unknown>).accountFolderSetCustodyJsonForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'accountFolderSetCustodyJsonForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  return JSON.parse(
    await (fn as (name?: string, channel?: string) => Promise<string>)(setName, channelIdHex),
  );
}
/** Test-only: the `read_marker_state` command's body — this browser's account
 *  store read marker for one channel, the shared reader every hosting app
 *  answers with. Same `wasm-core-test`-only gating as `accountDeviceSetState`;
 *  THROWS on a production bundle. */
export async function accountReadMarkerState(channelIdHex: string): Promise<unknown> {
  await ensureWasm();
  const fn = (wasm() as unknown as Record<string, unknown>).accountReadMarkerStateJsonForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'accountReadMarkerStateJsonForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  return JSON.parse(await (fn as (id: string) => Promise<string>)(channelIdHex));
}
/** Test-only: the `escrow_wrap_coordinates` command's body — where this
 *  browser's account store's escrow-wrap rows sit on the fleet feed, the
 *  shared reader every hosting app answers with. Same `wasm-core-test`-only
 *  gating as `accountDeviceSetState`; THROWS on a production bundle. */
export async function accountEscrowWrapCoordinates(): Promise<unknown> {
  await ensureWasm();
  const fn = (wasm() as unknown as Record<string, unknown>).accountEscrowWrapCoordinatesJsonForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'accountEscrowWrapCoordinatesJsonForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  return JSON.parse(await (fn as () => Promise<string>)());
}
/** One full account-pump pass now (`fauna_e2e_agent::ACCOUNT_PUMP_NOW`). */
export async function accountPumpNow(): Promise<void> {
  if (!wasmModule) return;
  await wasmModule.accountPumpNow();
}
/** e2e-only: a `ForTest` export by name, THROWING on a production bundle
 *  (which compiles the e2e seams out) — the outbox drain pokes' shared lookup. */
async function outboxTestExport(name: string): Promise<(...args: unknown[]) => unknown> {
  await ensureWasm();
  const fn = (wasm() as unknown as Record<string, unknown>)[name];
  if (typeof fn !== 'function') {
    throw new Error(
      `${name} is absent: this SPA is running the PRODUCTION wasm flavor, which ` +
        'compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  return fn as (...args: unknown[]) => unknown;
}
/** e2e-only: this tab's app drain loop rung now
 *  (`fauna_e2e_agent::APP_OUTBOX_DRAIN_NOW`); fire-and-forget. */
export async function appOutboxDrainNow(): Promise<void> {
  (await outboxTestExport('appOutboxDrainNowForTest'))();
}
/** The `sessionStorage` slot that carries the e2e outbox drain hold across a
 *  full document navigation. The hold itself is a static in the wasm module
 *  (`fauna_account_plane::outbox::set_outbox_drain_hold`), and web's
 *  succession ceremony ends in a page load, which builds a fresh instance with
 *  the hold cleared — so the carried intent drained before the journey
 *  released it. `sessionStorage` for the reason `#lib/generation-e2e` gives:
 *  it survives the navigation, is per-tab, and dies with the tab. */
const OUTBOX_DRAIN_HOLD_STORAGE_KEY = 'fauna_e2e_outbox_drain_hold';
/** e2e-only: re-arm the held drain on a freshly initialised wasm module, from
 *  `ensureWasm`, before any pass runs on it. A storage-denied context leaves
 *  the hold off, which the journey's own held-read assert then catches. */
function reapplyOutboxDrainHold(mod: unknown): void {
  let held = false;
  try {
    held = sessionStorage.getItem(OUTBOX_DRAIN_HOLD_STORAGE_KEY) === '1';
  } catch {
    return;
  }
  const fn = (mod as Record<string, unknown>).setOutboxDrainHoldForTest;
  if (held && typeof fn === 'function') (fn as (held: boolean) => void)(true);
}
/** e2e-only: set or clear this tab's in-process outbox drain hold
 *  (`fauna_e2e_agent::OUTBOX_DRAIN_HOLD`), remembered for the tab so a page
 *  load in between keeps it (`OUTBOX_DRAIN_HOLD_STORAGE_KEY`). */
export async function setOutboxDrainHold(held: boolean): Promise<void> {
  try {
    if (held) sessionStorage.setItem(OUTBOX_DRAIN_HOLD_STORAGE_KEY, '1');
    else sessionStorage.removeItem(OUTBOX_DRAIN_HOLD_STORAGE_KEY);
  } catch {
    // Storage denied: the hold still holds until the next page load.
  }
  (await outboxTestExport('setOutboxDrainHoldForTest'))(held);
}

/** Where one unsent change stands — `fauna_core::offline_intent::UnsentState`
 *  (serde `tag = "state"`, snake_case). */
export type UnsentState =
  | { state: 'waiting' }
  | { state: 'held' }
  | { state: 'unsent'; reason_code: string };
/** One row of this tab's outbox — `fauna_core::offline_intent::UnsentChange`
 *  as `unsentChanges()` serializes it. `description.label` is the shared
 *  describer's words; the app never composes them. Opaque past what the
 *  surface reads: handed back whole to the two text functions below. */
export interface UnsentChange {
  intent_id: string;
  kind: string;
  scope: string;
  state: UnsentState;
  created_at: number | bigint;
  attempts: number;
  description: { label: LocalizedText; target?: unknown };
  hold?: string;
}
/** Every unsent change this tab's outbox holds, scope order then compose
 *  order (`account-offline-mutation.md` § The unsent-changes surface, point 1;
 *  the UniFFI twin is `unsent_changes`). A read of this device's store: it
 *  answers with the nest down. */
export async function unsentChanges(): Promise<UnsentChange[]> {
  await ensureWasm();
  return ((await wasm().unsentChanges()) as UnsentChange[] | null) ?? [];
}
/** One unsent change's state in words — the shared
 *  `offline_describe::change_state_text` (UniFFI twin
 *  `unsent_change_state_text`); never re-derived here. */
export function unsentChangeStateText(change: UnsentChange): LocalizedText {
  return wasm().unsentChangeStateText(change) as LocalizedText;
}
/** Why one unsent change was not sent, in words, or `null` on a row that does
 *  not say why — the shared `offline_describe::change_reason_text`. */
export function unsentChangeReasonText(change: UnsentChange): LocalizedText | null {
  return (wasm().unsentChangeReasonText(change) as LocalizedText | null | undefined) ?? null;
}
/** Retry the not-sent change `intentId` (hex) through this tab's outbox door;
 *  `false` for no such not-sent change. */
export async function retryUnsentChange(intentId: string): Promise<boolean> {
  await ensureWasm();
  return await wasm().retryUnsentChange(intentId);
}
/** Discard the not-sent change `intentId` (hex), behind the surface's confirm;
 *  `false` for no such not-sent change (a waiting one is never deleted). */
export async function discardUnsentChange(intentId: string): Promise<boolean> {
  await ensureWasm();
  return await wasm().discardUnsentChange(intentId);
}
/** The Nests page's restore gesture — `accountRestoreFromCustodian`, the
 *  shared `RestoreFromCustodian` command run by this tab's runtime; the raw
 *  JSON answer `#lib/nests-custody-restore` reads. */
export async function accountRestoreFromCustodian(url: string): Promise<string> {
  await ensureWasm();
  return wasm().accountRestoreFromCustodian(url);
}
/** One door of a consumer seam for `actorIdHex`'s account — the core chunk's
 *  half of the account port (`accountPortCall`; `#lib/account-runtime`'s
 *  `sharedAccountPort` is the one caller). Rejects while the core chunk is not
 *  loaded, which the calling chunk reads as a port fault: no runtime can run
 *  before it. `coming` answers whether a runtime is on its way for the account,
 *  which the call waits for. */
export async function accountPortCall(
  actorIdHex: string,
  door: string,
  payload: Uint8Array,
  coming: () => boolean,
): Promise<Uint8Array> {
  if (!wasmModule) throw new Error('account port: the core wasm chunk is not loaded');
  return wasmModule.accountPortCall(actorIdHex, door, payload, coming);
}

/** The initialized core wasm module, for a feature-gated glue module that must
 *  live OUTSIDE this file. The one caller today is `#lib/payments`: this module
 *  is unconditionally in the bundle, so a face wrapper defined here ships the
 *  wasm export's NAME into the store-safe artifact even with every caller folded
 *  away, and those names are the web column's criterion-2 axis
 *  (`dynamic-features.md` § Platform-family surface excision — the
 *  isolated-module pattern). Every ungated face belongs in this file; reach for
 *  this only when the face's own name must be absent from an excised flavor. */
export function wasmCoreModule() {
  return wasm();
}

/**
 * Construct the browser WS-RPC client (the Phase-4 façade over
 * `fauna_rpc_wasm::WsRpcClient`). The singleton lifecycle is owned by
 * `rpc.ts`; this just hands back a freshly-connected handle. `tokenProvider`
 * is `(forceRefresh) => Promise<bearer>` (called on connect and on a 4401).
 */
export async function createWsRpcClient(
  node: string,
  actorIdHex: string,
  tokenProvider: (forceRefresh: boolean) => Promise<string>,
): Promise<WsRpcClient> {
  await ensureWasm();
  return new (wasm().WsRpcClient)(node, actorIdHex, tokenProvider);
}

/** Which client surfaces a push has made stale — the wasm/TS twin of
 *  `fauna_protocol::StaleSurfaces` (`transport.md` § Which surfaces a push
 *  invalidates). Logical surfaces, not this app's widget tree: a page folds
 *  them onto whatever it actually re-reads, and a page with no Media view
 *  simply ignores that flag. */
export interface StaleSurfaces {
  feed: boolean;
  notifications: boolean;
  knocks: boolean;
  contacts: boolean;
  account: boolean;
  atproto: boolean;
  events: boolean;
  /** The Contacts page's Address Book segment — set by
   *  `fauna.addressbook.changed`. Page-gated like `media` (one push per card
   *  write). Web's Address Book does not consume it yet. */
  address_book: boolean;
  media: boolean;
  /** The Devices & Folders reads: a reconnect and `ResyncRequired`, never one
   *  kind alone (`transport.md`). */
  devices: boolean;
  /** The ward's supervision read (`fauna.family.status`) — reconnect-only,
   *  like `feed`: no push feeds it. Web serves it from the root layout's own
   *  connection-status effect rather than from this flag, and that effect's
   *  successful read moves every client-enforced input — the indicator, the
   *  content floor, `content_notify`, screen time — through the reply's
   *  `supervision` fold. */
  family: boolean;
  /** The Spam page's training history — set by
   *  `fauna.bridges.push.spam_model_updated` / `…_reset` (an undo or a reset on
   *  another device). Page-gated like `address_book` (one push per lesson):
   *  read by `MailSpamSection.svelte` while it is mounted. */
  mail_spam: boolean;
  /** The Export page's session view — set by the three export events
   *  (`fauna.bridges.push.export_*`) when another device starts, finishes,
   *  fails or dismisses an export. Page-gated: read by
   *  `MailExportSection.svelte` while it is mounted, which re-runs the
   *  machine's hydrate. */
  mail_export: boolean;
  /** The Import page's session view — set by the three import events when
   *  another device starts, finishes, fails or dismisses an import.
   *  Page-gated: read by `MailImportSection.svelte` while it is mounted, which
   *  re-runs the machine's hydrate. */
  mail_import: boolean;
  /** The nest's self-description (`fauna.nest.info`) — set by
   *  `fauna.nest.info_changed` on an accepted rules write
   *  (`nest-rules.md` § Acceptance at joining, and a change of rules). Read by
   *  the root shell, which re-reads the self-description past any memo. */
  nest_info: boolean;
  /** The actor's bridge list (`fauna.bridges.list`) — set by
   *  `fauna.bridges.push.link_changed` when a link or an unlink commits: the
   *  link an OAuth callback stored, or one made on another device
   *  (`bridges.md` § Linking a Bluesky account (OAuth) step 3). Not
   *  page-gated. No reader yet: web still shows it on the next page read. */
  bridges: boolean;
}

/** Which client surfaces a push `kind` has made stale
 *  (`fauna_protocol::StaleSurfaces::for_kind`) — the shared classifier every
 *  page's push handler should check instead of hand-matching kind strings, so
 *  a kind the seam later grows a surface for reaches every page without a
 *  per-page edit. An unrecognized kind answers all-`false`. */
export function staleSurfacesForPushKind(kind: string): StaleSurfaces {
  return wasm().WsRpcClient.staleSurfacesForPushKind(kind) as StaleSurfaces;
}

/** The full reconnect sweep (`StaleSurfaces::on_reconnect()`) — every surface
 *  a dropped push might have staled, since a reconnect resets the push `seq`
 *  to 0. Call once from the reconnect arm instead of assuming every page's own
 *  surface is covered. */
export function staleSurfacesOnReconnect(): StaleSurfaces {
  return wasm().WsRpcClient.staleSurfacesOnReconnect() as StaleSurfaces;
}

export function generateKeypair(): string {
  return wasm().generate_keypair();
}

/** Test-only: enable the wasm fake DNS provider (the wasm twin of native's
 *  `FAUNA_DNS_PROVIDER_FAKE`). After this, a credentialed `DnsManagementMachine`
 *  recognizes the `fake-dns-ok:<zone>` sentinel token offline. Installed as
 *  `window.__fauna_enableDnsFakeProviderForTest` (see `+layout.svelte`); called
 *  only from the Playwright e2e bridge, never by production code.
 *
 *  The export exists only in the `wasm-core-test` chunk flavor (gated on
 *  `libs/fauna-wasm`'s `test-helpers` feature — testing.md § convention 15), so it
 *  is reached off the module record rather than the generated type, and THROWS on
 *  a production bundle instead of failing silently (convention 11). */
export function enableDnsFakeProviderForTest(): void {
  const fn = (wasm() as unknown as Record<string, unknown>).enableDnsFakeProviderForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'enableDnsFakeProviderForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  (fn as () => void)();
}

/** Test-only: compress the `admin-dns` page's two slow clocks (the background
 *  re-check and the managed re-publish interval) to `secs` — the wasm twin of
 *  native's `FAUNA_DNS_RECHECK_SECS`. Installed as
 *  `window.__fauna_setDnsRecheckSecsForTest` (`e2e-automation.ts`); called only
 *  from the Playwright e2e bridge. Present only in the `wasm-core-test` flavor,
 *  and THROWS on a production bundle, like `enableDnsFakeProviderForTest`. */
export function setDnsRecheckSecsForTest(secs: number): void {
  const fn = (wasm() as unknown as Record<string, unknown>).setDnsRecheckSecsForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'setDnsRecheckSecsForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  (fn as (secs: number) => void)(secs);
}

/** Test-only: point *this core chunk's* directory-backed feeders (the
 *  session-start sweep, `runCriticalAlertSweep` below) at a fake PLC
 *  directory — this chunk's own copy of the wasm twin of native's
 *  `FAUNA_ATPROTO_PLC_DIRECTORY_URL` env var. `wasm-atproto-settings.ts`
 *  exports the identically-named hook for feeder #1's settings-page path,
 *  but each wasm chunk is a separately compiled binary with its own copy of
 *  the directory override (`src/critical_alerts.rs`'s doc comment has the
 *  full module-boundary account) — `e2e-automation.ts` calls both. Gated on
 *  `libs/fauna-wasm`'s `test-helpers` feature, so it THROWS on a production
 *  bundle instead of failing silently (convention 11), same as
 *  `enableDnsFakeProviderForTest` above. */
export async function enableFakePlcDirectoryForTestCore(url: string): Promise<void> {
  await ensureWasm();
  const fn = (wasm() as unknown as Record<string, unknown>).enableFakePlcDirectoryForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'enableFakePlcDirectoryForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  (fn as (url: string) => void)(url);
}

/** The critical-alert sweep's `[started, completed]` pass counters — convention
 *  14's causal barrier for the sweep's negative asserts
 *  (`fauna_e2e_agent::ALERT_SWEEP_PASSES_KEY`).
 *
 *  Reads *this core chunk's* registry, which is the one the sweep posts to;
 *  `wasm-atproto-settings.ts`'s chunk has its own registry whose counters never
 *  move, so this is deliberately not aggregated the way `criticalAlertsActive`
 *  is (`src/critical_alerts.rs`'s export carries the full account).
 *
 *  Returns `[0, 0]` before the core chunk has loaded: the sweep cannot have run
 *  yet either, so a waiter simply keeps waiting rather than reading a stale
 *  verdict — and never throws into the agent's state assembly. */
export function criticalAlertSweepPasses(): [number, number] {
  if (!wasmModule) return [0, 0];
  const fn = (wasm() as unknown as Record<string, unknown>).criticalAlertSweepPasses;
  if (typeof fn !== 'function') return [0, 0];
  const pair = (fn as () => BigUint64Array | number[])();
  return [Number(pair[0] ?? 0), Number(pair[1] ?? 0)];
}

/** A test-bundle export of the core chunk, or `null` where there is none (the
 *  chunk not loaded yet, or a production bundle). */
function coreTestExport(name: string): ((...args: never[]) => unknown) | null {
  if (!wasmModule) return null;
  const fn = (wasm() as unknown as Record<string, unknown>)[name];
  return typeof fn === 'function' ? (fn as (...args: never[]) => unknown) : null;
}

/** Test-only: end the current identity's critical-alert re-sweep wait now —
 *  the web leg of `fauna_e2e_agent::ALERT_SWEEP_WAKE`, raced against the
 *  production loop's six-hour wait inside `runCriticalAlertSweep`. `false` when
 *  no loop is live for an identity, which the command refuses loudly. Throws on
 *  a production bundle (convention 11). */
export function alertSweepWakeForTest(): boolean {
  const fn = coreTestExport('alertSweepWakeForTest');
  if (!fn) {
    throw new Error(
      'alertSweepWakeForTest is absent: the core wasm chunk is not loaded, or this ' +
        'SPA is running the PRODUCTION flavor, which compiles the e2e seams out.',
    );
  }
  return (fn as () => boolean)();
}

/** The `connection_reports` observable (`fauna_e2e_agent::CONNECTION_REPORTS_KEY`),
 *  counted inside the transport's reconnect loop — or `null` where this bundle
 *  has no leg, which the journey refuses loudly rather than reading as zero. */
export function connectionReportsForTest(): unknown {
  const fn = coreTestExport('connectionReportsForTest');
  return fn ? JSON.parse((fn as () => string)()) : null;
}

/** Record one painted frame's candidate error surfaces (`ids[i]` showed
 *  `texts[i]`) in the shared tally — see `#lib/e2e-painted-errors`. A no-op
 *  where the bundle has no leg (the observable then reads `null`). */
export function paintedErrorsObserveForTest(ids: string[], texts: string[]): void {
  const fn = coreTestExport('paintedErrorsObserveForTest');
  if (fn) (fn as (ids: string[], texts: string[]) => void)(ids, texts);
}

/** The `painted_errors` observable (`fauna_e2e_agent::PAINTED_ERRORS_KEY`), or
 *  `null` where this bundle has no leg. */
export function paintedErrorsForTest(): unknown {
  const fn = coreTestExport('paintedErrorsForTest');
  return fn ? JSON.parse((fn as () => string)()) : null;
}

/** Record one painted frame's measured id-bearing text elements in the shared
 *  `painted_text_area` record — see `#lib/e2e-painted-text-area`. A pane of
 *  `NaN`×`NaN` is "no boxed ancestor". A no-op where the bundle has no leg. */
export function paintedTextAreaObserveForTest(frame: {
  ids: string[];
  texts: string[];
  widths: number[];
  heights: number[];
  paneWidths: number[];
  paneHeights: number[];
  depths: number[];
}): void {
  const fn = coreTestExport('paintedTextAreaObserveForTest');
  if (!fn) return;
  (fn as (...args: unknown[]) => void)(
    frame.ids,
    frame.texts,
    Float64Array.from(frame.widths),
    Float64Array.from(frame.heights),
    Float64Array.from(frame.paneWidths),
    Float64Array.from(frame.paneHeights),
    Uint32Array.from(frame.depths),
  );
}

/** The `painted_text_area` observable (`fauna_e2e_agent::PAINTED_TEXT_AREA_KEY`),
 *  or `null` where this bundle has no leg. */
export function paintedTextAreaForTest(): unknown {
  const fn = coreTestExport('paintedTextAreaForTest');
  return fn ? JSON.parse((fn as () => string)()) : null;
}

/** Record what one painted frame showed at the root (`null` for nothing) in the
 *  shared journal — see `#lib/e2e-root-surface`. A no-op where the bundle has
 *  no leg (the observable then reads `null`). */
export function rootSurfaceObserveForTest(showing: string | null): void {
  const fn = coreTestExport('rootSurfaceObserveForTest');
  if (fn) (fn as (showing: string | undefined) => void)(showing ?? undefined);
}

/** The `root_surface` observable (`fauna_e2e_agent::ROOT_SURFACE_KEY`), or
 *  `null` where this bundle has no leg. */
export function rootSurfaceForTest(): unknown {
  const fn = coreTestExport('rootSurfaceForTest');
  return fn ? JSON.parse((fn as () => string)()) : null;
}

export function actorIdFromSecret(secretHex: string): string {
  return wasm().actor_id_from_secret(secretHex);
}

/** Has this browser opted in to push? The install-scoped bit the shared
 *  registration machine keeps (`fauna_wasm::push_registration`). */
export function pushOptedIn(): boolean {
  return wasm().pushOptedIn();
}


// ── Logging (observability.md § Surfaces) ──────────────
//
// Ring-only on web (no on-disk file — § Persistence & privacy — Web): the wasm
// `installLogging` installs the shared `fauna_log::RingLayer` + the browser
// console at SPA boot, and the Settings → Logs page reads the ring via these
// snapshot fns. The same `LogEntry` shape crosses from the admin `adminLogs`
// RPC (rpc.ts), so one `LogsView` component renders both surfaces.

/** A captured log line — the JS shape of `fauna_log::LogEntry`. `level` is
 *  lowercase `"error" | "warn" | "info" | "debug" | "trace"`. */
export interface LogEntry {
  timestamp_ms: number;
  level: string;
  target: string;
  message: string;
}

/** One rendered `log-entry` row — the JS shape of `fauna_log::format::LogRow`.
 *  `line` is the one-line `LEVEL · HH:MM:SS · target · message` copy form,
 *  `message` the row title, `subtitle` the secondary `LEVEL · time · target`
 *  line. The shared shape every Logs list binds (linux's title-over-subtitle
 *  row, the WinUI/SwiftUI/Compose/Svelte two-line row). */
export interface LogRow {
  line: string;
  message: string;
  subtitle: string;
}

/** Install the web app's ring-only `tracing` subscriber (idempotent). Call
 *  once at SPA boot, after `ensureWasm()`. Prefer `ensureLogging()` from app
 *  code — it memoizes this and is awaitable, so a ring read never races the
 *  async install. */
export function installLogging(): void {
  wasm().installLogging();
}

let loggingReady: Promise<void> | null = null;

/** Install the ring-only logging subscriber **exactly once per page load**
 *  (memoized) and resolve when the ring is seeded. Call at SPA boot AND `await`
 *  it before reading the ring (`logSnapshot`), so the read never races the
 *  async `ensureWasm()` + install (the seed line lands first). A hard reload
 *  re-evaluates the module → the promise resets → installs again. */
export function ensureLogging(): Promise<void> {
  if (!loggingReady) {
    loggingReady = (async () => {
      await ensureWasm();
      installLogging();
    })();
  }
  return loggingReady;
}

/** Every retained log line, oldest-first — the "All" filter source. */
export function logSnapshot(): LogEntry[] {
  return wasm().logSnapshot() as LogEntry[];
}

/** Log lines at or above `minLevel` (`"error"|…|"trace"`; `"all"`/unknown ⇒
 *  all), oldest-first. The shared `LogsView` filters client-side, but the full
 *  ring API is exposed for parity with the native FFI / linux reference. */
export function logSnapshotAtLeast(minLevel: string): LogEntry[] {
  return wasm().logSnapshotAtLeast(minLevel) as LogEntry[];
}

/** Drop all retained entries (the Settings → Logs page Clear affordance). */
export function logClear(): void {
  wasm().logClear();
}

// ── Shared Logs presentation (`fauna_log::format`) over wasm ──────────
//
// `LogsView` renders both Logs surfaces through these instead of
// re-implementing the severity filter / line+row form in TypeScript (it was the
// web "twin of `logs_view.rs`"). `tzOffsetSecs` is the browser's current local
// UTC offset in seconds (via the one `#lib/utcOffset` door), so the shared formatter
// renders local `HH:MM:SS` with no timezone lib. Entries go in oldest-first (as
// the ring / admin RPC return them); `logRows` / `logRenderedText` emit
// newest-first.

/** `entries` narrowed to those at or above `minLevel` in severity, order
 *  preserved (`"all"`/unknown ⇒ everything) — the in-memory filter for both
 *  Logs surfaces (`fauna_log::format::filter_entries`). */
export function logFilterEntries(entries: LogEntry[], minLevel: string): LogEntry[] {
  return wasm().logFilterEntries(entries, minLevel) as LogEntry[];
}

/** The rendered `log-entry` rows **newest-first** — `{ line, message, subtitle }`
 *  each (`fauna_log::format::rows`). */
export function logRows(entries: LogEntry[], tzOffsetSecs: number): LogRow[] {
  return wasm().logRows(entries, tzOffsetSecs) as LogRow[];
}

/** The entries joined **newest-first** into one block — the copy payload
 *  (`fauna_log::format::rendered_text`). */
export function logRenderedText(entries: LogEntry[], tzOffsetSecs: number): string {
  return wasm().logRenderedText(entries, tzOffsetSecs);
}

/** The presentation answer for element `id` on the ui.yaml page `page`
 *  (`fauna_core::presentation::Presentation::of` over the table's own row, in
 *  the SPA's one layout class), its `possibility` as a possibility face
 *  returned it and `governed` the relevance its governing switch or condition
 *  gave (`shown` until the seam reads `shown_when`). Carries `placed`, so the
 *  SPA never spells the reading rule (`#lib/presentation`). */
export function presentationOf(
  page: string,
  id: string,
  possibility: Possibility,
  governed: Relevance = 'shown',
): Presentation {
  return wasm().presentationOf(page, id, layoutClass(), possibility, governed) as Presentation;
}

/** The layout class of a window `logicalWidth` CSS px wide at text scale
 *  `textScale` (`fauna_core::presentation::LayoutClass::from_scaled_width`) —
 *  the thresholds live in shared Rust only; `#lib/layout` is the one caller. */
export function layoutClassFromScaledWidth(logicalWidth: number, textScale: number): LayoutClass {
  return wasm().layoutClassFromScaledWidth(logicalWidth, textScale) as LayoutClass;
}

/** Whether a window `logicalHeight` CSS px tall at text scale `textScale` is
 *  *short* (`fauna_core::presentation::layout::is_short`). */
export function layoutIsShort(logicalHeight: number, textScale: number): boolean {
  return wasm().layoutIsShort(logicalHeight, textScale) as boolean;
}

/** Which of a page's panes paint at a layout class
 *  (`fauna_core::presentation::PaneShape::of`; `docs/goal/ui/README.md`
 *  § Navigation model → *Page shape per class*): `shown` one flag per pane,
 *  `back` whether a back control paints, `side_by_side` whether the shown
 *  panes sit side by side. */
export type PaneShape = { shown: boolean[]; back: boolean; side_by_side: boolean };

/** The shape of a page of `panes` panes at `cls`, its selection at push
 *  `depth` (0 the list, 1 the detail, 2 the context), `rootPanes` panes
 *  showing with nothing selected. The rule lives in shared Rust only;
 *  `PushPanes` is the one caller. */
export function paneShape(cls: LayoutClass, panes: number, depth: number, rootPanes = 1): PaneShape {
  return wasm().paneShape(cls, panes, rootPanes, depth) as PaneShape;
}

/** The placement rows the Settings sub-page `surface` (its ui.yaml key) paints
 *  in its Settings-entry container, in table order
 *  (`fauna_core::presentation::settings_rows_on`). */
export function settingsRowsOn(surface: string): Placement[] {
  return wasm().settingsRowsOn(surface, layoutClass()) as Placement[];
}

/** Whether `log-copy-button` / `log-clear-button` can do anything with `shown`
 *  entries painted — blocked by the page's own empty line (`emptyReasonKey`:
 *  `logs.empty` on the device page, `admin.logs_page.empty` on the admin one)
 *  when none are (`fauna_log::format::ring_action_possibility`). The paint and
 *  both handlers ask this one answer (`#lib/ring-actions`). */
export function logRingActionPossibility(shown: number, emptyReasonKey: string): Possibility {
  return wasm().logRingActionPossibility(shown, emptyReasonKey) as Possibility;
}

/** Emit one log line into the shared `fauna_log` ring from TypeScript — the WASM
 *  `logMessage`, the web twin of the native `log_message` (observability.md
 *  § The emit API). The non-Rust shell has no `tracing`, so this is how web's
 *  three capture categories (§ What must be logged) reach the same ring the
 *  Settings → Logs page reads: the `MessageBanner` display funnel, each
 *  `console.*` print, and each meaningful swallowed error.
 *
 *  `level` is `"error" | "warn" | "info" | "debug" | "trace"` (unknown ⇒ info);
 *  `target` is the source shown in the Logs target column (e.g.
 *  `"fauna_web::conversations"`). Per the redaction rule (§ Persistence &
 *  privacy) pass levels/targets/operation names/error metadata only — never
 *  message plaintext or secrets.
 *
 *  **Non-throwing by design.** Producers call this from `catch` blocks and
 *  cleanup paths, and a banner can change before SPA boot finishes the async
 *  `ensureLogging()` install — a throw here would mask the very error being
 *  logged. If the ring isn't installed yet the line is dropped (the visible
 *  banner / console still covers the active task; the ring is the durable
 *  record, and boot capture is reliable once `ensureLogging()` resolves). */
export function logMessage(level: string, target: string, message: string): void {
  try {
    wasmModule?.logMessage(level, target, message);
  } catch {
    /* ring not installed yet (pre-boot) — drop; the banner/console still shows it */
  }
}

// ── mail-add-credential password/token helpers ──────────────
//
// Thin wrappers over `fauna_client_mail_settings::password_gen` (bound in
// `libs/fauna-wasm/src/mail_admin.rs`); the WASM twin of the native FFI exports
// the other apps use. The `mail-add-credential` dialog mints the credential
// secret + decides the manual-password warning from shared Rust (priority #2) —
// not by re-deriving the charset / token size / warning rule in TS. Callers run
// after `ensureWasm()` (MailSettingsSection hydrates the machine first).

/** Fresh OAUTHBEARER token (32 random bytes → 64 lowercase hex chars). */
export function generateBridgeToken(): string {
  return wasm().generateBridgeToken();
}

/** Whether to show the manual-password warning: auto-generate OFF + encrypted nest. */
export function warnManualBridgePassword(autoGenerate: boolean, nestEncrypted: boolean): boolean {
  return wasm().warnManualBridgePassword(autoGenerate, nestEncrypted);
}

/**
 * Mint-once sequencing (mail-credentials.md § Auto-generated bridge password):
 * the PLAIN-form password field at a settled toggle edge (kind-select → PLAIN,
 * or the auto-generate toggle) — a freshly-minted secret when `kind` is
 * `"Plain"` and `autoGenerate` is on, `null` otherwise (including
 * `"OAuthBearer"`). Call ONLY at that settled edge, never again at submit —
 * store the returned value and submit it verbatim.
 */
export function resolveAutogeneratedBridgePassword(kind: string, autoGenerate: boolean): string | null {
  return wasm().resolveAutogeneratedBridgePassword(kind, autoGenerate);
}

/**
 * Advisory `mail-add-credential-password-strength-meter` label — a `LocalizedText`
 * (`settings.mail.strength_{weak,fair,strong}`) the caller resolves via
 * `resolveLocalized`, or `null` for an empty password. Length-only, canonical
 * `<8` Weak / `<16` Fair / `≥16` Strong (the shared reference threshold); the
 * wasm twin of `fauna_client_mail_settings::password_gen::password_strength_label`,
 * so web stops hand-rolling its own raw-English meter (priority #2).
 */
export function passwordStrengthLabel(password: string): LocalizedText | null {
  return wasm().passwordStrengthLabel(password) as LocalizedText | null;
}

/** The Forwarding section's draft checks (`mail-forwarding.md`) — wasm twins of
 *  `fauna_client_mail_settings::{forward_all_to_draft_outcome,
 *  forward_per_hour_draft_outcome, forward_per_hour_hint}`. A `refused` outcome
 *  carries the `LocalizedText` the page shows; nothing is sent. */
export type ForwardAllToDraftOutcome =
  | { kind: 'clear' }
  | { kind: 'set'; address: string }
  | { kind: 'refused'; message: LocalizedText };
export type ForwardPerHourDraftOutcome =
  | { kind: 'value'; value: number }
  | { kind: 'refused'; message: LocalizedText };

export function forwardAllToDraftOutcome(draft: string): ForwardAllToDraftOutcome {
  return wasm().forwardAllToDraftOutcome(draft) as ForwardAllToDraftOutcome;
}

export function forwardPerHourDraftOutcome(draft: string, ceiling: number): ForwardPerHourDraftOutcome {
  return wasm().forwardPerHourDraftOutcome(draft, ceiling) as ForwardPerHourDraftOutcome;
}

export function forwardPerHourHint(ceiling: number): LocalizedText {
  return wasm().forwardPerHourHint(ceiling) as LocalizedText;
}

/** The automatic-reply message check (`email-filters.md` § The auto-respond
 *  setting) — wasm twin of `fauna_client_mail_settings::
 *  autorespond_message_draft_outcome`. A blank draft is `refused`. */
export type AutorespondMessageDraftOutcome =
  | { kind: 'set'; text: string }
  | { kind: 'refused'; message: LocalizedText };

export function autorespondMessageDraftOutcome(draft: string): AutorespondMessageDraftOutcome {
  return wasm().autorespondMessageDraftOutcome(draft) as AutorespondMessageDraftOutcome;
}

/** The mailbox-quota readout (`imap-server.md` § Composition with submission
 *  quota): the label's `{used}`/`{limit}` filled from the other two once
 *  resolved. Never the sending allowance. */
export interface MailQuotaDisplay {
  label: LocalizedText;
  used: LocalizedText;
  limit: LocalizedText;
}

export function mailQuotaDisplay(quotas: unknown): MailQuotaDisplay {
  return wasm().mailQuotaDisplay(quotas) as MailQuotaDisplay;
}

/** The daily sending-allowance readout ("{used} of {limit} recipients today");
 *  `{used}`/`{limit}` are plain args, no nested text. */
export function mailSubmissionQuotaDisplay(quotas: unknown): LocalizedText {
  return wasm().mailSubmissionQuotaDisplay(quotas) as LocalizedText;
}

/** The notice naming the limit that ran out, or `null` while none has. */
export function mailOverQuotaNotice(quotas: unknown): LocalizedText | null {
  return (wasm().mailOverQuotaNotice(quotas) as LocalizedText | null) ?? null;
}

// The §4 provider form's two faces (`paymentsKnownKinds`, `paymentsWebhookUrl`)
// MOVED to `#lib/payments` with the rest of the payments glue — see
// `wasmCoreModule` above for why a face whose name must excise cannot be
// wrapped in this file.

/**
 * Substitute the logged-in `handle` into a credential's `mua_username`
 * (`MailCredentialSummary.mua_username` — the concrete `<handle>+<id>@<domain>`
 * username with only `{handle}` left to fill; the `+<id>` suffix / `default`→bare
 * rule / domain are already resolved in shared Rust). The wasm twin of native's
 * `resolve_mua_username` UniFFI export, so every app performs the identical
 * substitution (priority #2) rather than re-deriving the bug-prone suffix in TS.
 */
export function resolveMuaUsername(muaUsername: string, handle: string): string {
  return wasm().resolveMuaUsername(muaUsername, handle);
}

export function getRecipients(payload: Uint8Array): string {
  return wasm().get_recipients(payload);
}

/** One editable label+uri row of the profile edit form. */
export interface ProfileLinkInput {
  label: string;
  uri: string;
}

/** The three editable display fields projected from a stored profile (the
 *  populate-the-form base; non-display fields are preserved Rust-side). */
export interface ProfileDisplay {
  display_name: string | null;
  bio: string | null;
  links: ProfileLinkInput[];
  /** Hex blob hash of the stored avatar, or null when the profile has none —
   *  the header's `profile-avatar`, fetched from the nest that served the
   *  profile. */
  avatar_hash_hex: string | null;
  /** Hex blob hash of the stored banner, or null. */
  banner_hash_hex: string | null;
  /** The signed `Profile.audience` — whether people on other nests may read
   *  the profile. The own edit form's start value (`decodeOwnProfileDisplay`
   *  resolves it as the save will sign it). */
  audience_everyone: boolean;
}

/** Decode a stored profile body (from `profileHeaderRead`) to its editable display
 *  fields — the read half of the read-modify-write (shared
 *  `fauna_client_profile::decode_profile_display`). */
export function decodeProfileDisplay(body: Uint8Array): ProfileDisplay {
  return JSON.parse(wasm().decode_profile_display(body)) as ProfileDisplay;
}

/** The OWN edit form's projection: `decodeProfileDisplay`'s fields with
 *  `audience_everyone` resolved exactly as the save will sign it, over the
 *  base `loadProfileEditBase` read and the owner's last identity-signed row
 *  (`lastDirectBody`, `null` when the read carried none). Shared
 *  `fauna_client_profile::decode_own_profile_display` (`profile.md` § Where
 *  logic lives → *Profile publish/edit* → *Edit surface*). */
export function decodeOwnProfileDisplay(
  ownActorIdHex: string,
  body: Uint8Array,
  lastDirectBody: Uint8Array | null,
): ProfileDisplay {
  return JSON.parse(
    wasm().decodeOwnProfileDisplay(ownActorIdHex, body, lastDirectBody ?? undefined),
  ) as ProfileDisplay;
}

/** The page's actor-home slot (`null` = this nest), read by the follow, the
 *  knock and the remote header read alike. `carried` is the home the open
 *  target carried, `profileBody` the header read's bytes (`null` before it
 *  answers), `ownNestUrl` this box's nest base URL. The rule is the shared
 *  `fauna_client_profile::actor_home` (`profile.md` § Where logic lives →
 *  *The actor's home*) — never re-derived here. */
export function actorHome(
  carried: string | null,
  actorIdHex: string,
  profileBody: Uint8Array | null,
  ownNestUrl: string,
): string | null {
  return wasm().actorHome(carried ?? undefined, actorIdHex, profileBody ?? undefined, ownNestUrl) ?? null;
}

/** Where a knock sent from `actorIdHex`'s profile page goes — `inboxSend`'s
 *  `recipient_nest_url`, `null` = this nest. `profileBody` is the stored
 *  profile the page's open already fetched (`profileHeaderRead`); `ownNestUrl` is
 *  this box's nest base URL. The rule is the shared
 *  `fauna_client_profile::knock_recipient_nest_url` (`profile.md` § Where
 *  logic lives → *Request contact routing*) — never re-derived here. */
export function knockRecipientNestUrl(
  actorIdHex: string,
  profileBody: Uint8Array,
  ownNestUrl: string,
): string | null {
  return wasm().knockRecipientNestUrl(actorIdHex, profileBody, ownNestUrl) ?? null;
}

/** The shared ward-ask matching rules (`fauna_client_family::ward_asks`) over
 *  their wasm faces — what `#lib/ward-asks`' render helpers take as their
 *  `AskRules`, so the SPA never restates the id compare or the triple key. */
export const wardAskRules: AskRules = {
  contactAskPending: (asks, peerHex) => wasm().wardContactAskPending(asks, peerHex),
  feedRequestState: (asks, bridgeId, operation, target) =>
    (wasm().wardFeedRequestState(asks, bridgeId, operation, target) as FeedRequestState | undefined) ??
      null,
  knocksAwaitGuardian: (policy) => wasm().wardKnocksAwaitGuardian(policy),
  knockPossibility: (statusRead, policy, peerStatus) =>
    wasm().wardKnockPossibility(statusRead, policy, peerStatus ?? undefined) as Possibility,
  acceptPossibility: (statusRead, policy) => wasm().wardAcceptPossibility(statusRead, policy) as Possibility,
  guardianDecidesContact: (statusRead, policy, peerStatus) =>
    wasm().wardGuardianDecidesContact(statusRead, policy, peerStatus ?? undefined),
};

/** The feed-source operations' wire names, from the shared
 *  `FeedSourceOperation::as_str` over its wasm face — so the SPA never spells
 *  `"link"`/`"follow"` itself (the FFI apps read `feed_source_operation_wire`). */
export const feedSourceOp = {
  link: (): string => wasm().feedSourceOperationWire(wasm().FeedSourceOperation.Link),
  follow: (): string => wasm().feedSourceOperationWire(wasm().FeedSourceOperation.Follow),
};

/** Read-modify-write + sign for the profile edit form: overwrite only
 *  display_name/bio/links, preserve every other identity field (or minimal
 *  defaults on first publish, `baseBody == null`). Returns the signed wire for
 *  `profileSet` (shared `fauna_client_profile::build_edited_profile`). */
export function buildEditedProfile(
  secretHex: string,
  baseBody: Uint8Array | null,
  displayName: string | null,
  bio: string | null,
  links: ProfileLinkInput[],
  lastDirectBody: Uint8Array | null = null,
): Uint8Array {
  return wasm().build_edited_profile(
    secretHex,
    baseBody ?? undefined,
    lastDirectBody ?? undefined,
    displayName ?? undefined,
    bio ?? undefined,
    JSON.stringify(links),
  );
}

/** `buildEditedProfile` plus the two image fields — the full edit-form write
 *  once the avatar/banner can be set or removed (shared
 *  `fauna_client_profile::build_edited_profile_with_images`). wasm-bindgen
 *  enums can't carry a payload, so each field's three-state edit arrives as
 *  two arguments (the `ProfileImageEdit::from_parts` adapter): `*Clear = true`
 *  removes the picture; otherwise a hash sets it and `undefined` leaves it
 *  untouched. `clear` wins over a supplied hash. The picture bytes are
 *  uploaded separately, through the ordinary public-post blob path
 *  (`uploadBlobMultipart`) — this only records the resulting hash on the
 *  signed profile. `audienceEveryone` is `profile-edit-audience-toggle`:
 *  `null` while the toggle is untouched (the base's audience stands),
 *  otherwise the staged value; `lastDirectBody` is the owner's last
 *  identity-signed row `loadProfileEditBase` handed back. */
export function buildEditedProfileWithImages(
  secretHex: string,
  baseBody: Uint8Array | null,
  displayName: string | null,
  bio: string | null,
  links: ProfileLinkInput[],
  avatarClear: boolean,
  avatarHashHex: string | null,
  bannerClear: boolean,
  bannerHashHex: string | null,
  audienceEveryone: boolean | null,
  lastDirectBody: Uint8Array | null,
): Uint8Array {
  return wasm().build_edited_profile_with_images(
    secretHex,
    baseBody ?? undefined,
    lastDirectBody ?? undefined,
    displayName ?? undefined,
    bio ?? undefined,
    JSON.stringify(links),
    avatarClear,
    avatarHashHex ?? undefined,
    bannerClear,
    bannerHashHex ?? undefined,
    audienceEveryone ?? undefined,
  );
}

export function buildRegisterRequest(secretHex: string, handle: string, domain: string): string {
  return wasm().build_register_request(secretHex, handle, domain);
}

/** Silent sign-in over the pre-identity anonymous WS-RPC challenge/verify
 *  ceremony (`fauna.auth.{challenge,verify}`) — the SPA's only bearer mint,
 *  launch and re-mint alike (`login.md` § When to use which). Resolves the
 *  verified actor (`token`/`handle`/`domain`/`tier`/`expires_at`/`expires_in`)
 *  or `null` when the actor isn't registered on `origin`
 *  (`fauna.auth.not_registered`). The anonymous WS is CORS-exempt, so a
 *  cross-origin `origin` works where the HTTP fetch was CORS-blocked. Throws
 *  `TransientAuthError` on a transport failure, `NestOutdatedError` when the nest
 *  reports it is outdated (`fauna.nest.outdated`), `AppOutdatedError` when the
 *  nest closes the dial 4426 (this app is too old), a plain `Error` otherwise (see
 *  `classifyChallengeError`). */
export async function challengeVerify(
  secretHex: string,
  origin: string,
): Promise<{
  token: string;
  /// The id of the session this mint created — the launch path's own-session
  /// id (`docs/goal/behavior/devices.md` § The client's own session). The wasm
  /// side has always emitted it; the type dropped it until 2026-09-20.
  token_id: string;
  handle: string;
  domain: string;
  tier: string;
  /// Unix seconds on the **nest's** clock — informational; the deadline the
  /// SPA schedules on is `expires_in` anchored on its own clock.
  expires_at: number;
  /// Seconds the token lives from the reply — anchored on this device's clock
  /// at receipt (`token-deadline.ts`; `login.md` § Token lifetime on the
  /// client's clock). Required: every nest sends it.
  expires_in: number;
} | null> {
  await ensureWasm();
  let json: unknown;
  try {
    json = await wasm().challengeVerify(secretHex, origin);
  } catch (e) {
    // `transient:` → TransientAuthError (Retry CTA); `outdated:` →
    // NestOutdatedError (non-retry "update your nest" surface); `app-outdated:` →
    // AppOutdatedError (the same surface naming the app); anything else →
    // a plain Error the launch screen treats as `unreachable`. The wire prefixes
    // are produced by the wasm `map_silent_err` (version-compatibility.md Dim 4).
    throw classifyChallengeError(e);
  }
  if (json == null) return null; // not registered → 404-equivalent
  return JSON.parse(json as string);
}

/** Forget the pinned nest identity for `origin` (`security.md` § Transport trust) — the explicit user-approved "trust this
 *  nest" recovery on the `nest-identity-changed-warning`. Deletes the
 *  localStorage pin so the next connect re-establishes trust on first use
 *  (re-TOFU): a changed identity re-pins to the new one, a withdrawn proof
 *  proceeds unpinned. The browser analogue of `ssh-keygen -R host`. */
export async function forgetNestIdentityPin(origin: string): Promise<void> {
  await ensureWasm();
  wasm().forgetNestIdentityPin(origin);
}

/** Pre-identity public node metadata over the anonymous WS-RPC `fauna.nest.info`
 *  kind — the replacement for the deleted HTTP `GET /api/v1/node-info`
 *  (`api-layers.md` § Public). Returns the parsed `{ domain, version,
 *  registration }`; the caller (`#lib/api.ts`) casts to `NestInfoResponse`. */
export async function nestInfo(origin: string): Promise<unknown> {
  await ensureWasm();
  return JSON.parse((await wasm().nestInfo(origin)) as string);
}

/** Whether this identity owes itself a fresh RecoveryKey from a succession it
 *  just ran — the succession's closing act, handed across the account switch
 *  (`identity-succession.md` § The RecoveryKey → *At succession*).
 *
 *  A **peek**: it answers only "does this launch belong on the surface that
 *  renders a kit?", and must not consume an obligation that surface has not yet
 *  discharged. The claim is `claimOwedSuccessionKit`, made by that surface. */
export async function successionKitOwed(actorIdHex: string): Promise<boolean> {
  await ensureWasm();
  return wasm().successionKitOwed(actorIdHex) as boolean;
}

/** Take the owed-kit obligation, clearing it in the same breath — the one-shot
 *  claim. `false` on every ordinary sign-in and on a successor's second one.
 *
 *  Take-and-clear rather than clear-on-success so two racing renders of the
 *  section cannot both mint; a mint that then fails calls
 *  `rearmOwedSuccessionKit`. */
export async function claimOwedSuccessionKit(actorIdHex: string): Promise<boolean> {
  await ensureWasm();
  return wasm().claimOwedSuccessionKit(actorIdHex) as boolean;
}

/** Put back an obligation whose mint never reached the screen.
 *
 *  ⚠ A failed mint must RE-ARM, never spend: the ceremony revokes every session
 *  of the account inside the nest's own transaction, so the successor's first
 *  mint races its own reconnect on every platform (apple recorded this as a
 *  cross-platform lesson, not an iOS one). An unshown mint would leave a kit
 *  nobody holds — strictly worse than never-created. */
export async function rearmOwedSuccessionKit(actorIdHex: string): Promise<void> {
  await ensureWasm();
  wasm().rearmOwedSuccessionKit(actorIdHex);
}

/** Adopt a **chain-verified** successor this browser already holds — the state a
 *  lost succession reply leaves behind, whose message promised that reopening
 *  the app signs in as it (`identity-succession.md` § Implementation status
 *  today). `true` → the caller switches to `verifiedSuccessor` now; the owed kit
 *  and the owed group sweep are parked for the successor's session. The decision
 *  is the shared `AccountRegistry::adopt_held_successor`.
 *
 *  ⚠ `verifiedSuccessor` must be `resolveVerifiedSuccessor`'s answer, never the
 *  successor the nest's refusal claimed. */
export async function adoptHeldSuccessor(
  predecessorActorIdHex: string,
  verifiedSuccessor: string,
): Promise<boolean> {
  await ensureWasm();
  return await (wasm().adoptHeldSuccessor(predecessorActorIdHex, verifiedSuccessor) as Promise<boolean>);
}

/** Whether this identity is owed a relaunch adoption's group sweep — a PEEK,
 *  so the Settings page brings conversations up only on the launch that owes
 *  one. The discharge itself is `#lib/rpc`'s `dischargeOwedSuccessionSweep`: it
 *  sweeps over the live session and the live engine. */
export async function successionSweepOwed(actorIdHex: string): Promise<boolean> {
  await ensureWasm();
  return wasm().successionSweepOwed(actorIdHex) as boolean;
}

/** Walk the registration chain anonymously and return the **verified** successor
 *  of a refused identity (64-hex), or `null` when the chain authorizes none.
 *
 *  The launch path's second step after a `fauna.auth.superseded` refusal: the
 *  routing shows the claim-free explanation immediately, and this upgrades it to
 *  the wording that names the successor — but only once the chain has *proven*
 *  the hop, never off the successor the nest's refusal claimed
 *  (`identity-succession.md` § Propagation → *Own device fleet*).
 *
 *  Best-effort by contract: an unreachable nest, an empty lookup or a broken
 *  chain all resolve `null`, leaving the claim-free message standing. Only an
 *  unreadable actor id rejects. */
export async function resolveVerifiedSuccessor(
  origin: string,
  oldActorIdHex: string,
): Promise<string | null> {
  await ensureWasm();
  return (await wasm().resolveVerifiedSuccessor(origin, oldActorIdHex)) as string | null;
}

/** Resolve a domain to its canonical fauna node URL over the anonymous WS-RPC
 *  `fauna.nest.resolve` kind — the replacement for the deleted HTTP
 *  `GET /api/v1/resolve-node/{domain}`. Returns the bare URL string. */
export async function nestResolve(domain: string, origin: string): Promise<string> {
  await ensureWasm();
  return (await wasm().nestResolve(domain, origin)) as string;
}

/** The Contacts Find User lookup with cross-nest peer discovery — shared
 *  `fauna_client_core::find_user::find_user_across_nests` over wasm. `origin` is
 *  the home nest; `domain` the typed `@domain` qualifier (omit for a bare
 *  handle). A foreign domain is dialed DIRECTLY at its derived base URL (not
 *  through `nestResolve`, whose nest-proxied hop refuses loopback / IP /
 *  `.local` authorities). `nest_url` is the peer nest the actor resolved on —
 *  the knock's `recipientNestUrl` — and `null` for a home-nest actor
 *  (`contacts.md` § Implementation status today → *Cross-nest knocks*). */
export async function findUser(
  handle: string,
  origin: string,
  domain?: string,
): Promise<{ actor_id: string; handle: string; domain: string; nest_url: string | null }> {
  await ensureWasm();
  return JSON.parse((await wasm().findUser(handle, origin, domain)) as string);
}

/** Classify a user-entered Linked-nests value via shared
 *  `fauna_client_pair::classify_link_input` — a 64-hex identity → single-end
 *  `Link`, any other value → both-ends `LinkBoth`. The shell routes the same on
 *  every app (priority #2/#3). Requires `ensureWasm()` first (sync). */
export function classifyLinkInput(
  raw: string,
): { NestId: { nest_id: string } } | { NestUrl: { nest_url: string } } {
  return JSON.parse(wasm().classifyLinkInput(raw));
}

/** A grant row's honest-bound note (`nest-trust-grant-bound-note`), via the
 *  shared `fauna_client_pair::grant_bound_note`: the materialization,
 *  bounded-mail or standing regime, picked in shared Rust (`nests.md` §
 *  Honest bound) — never re-derive the (class, kind, tier) check in
 *  TypeScript (priority #2). Requires `ensureWasm()` first (sync). */
export function grantBoundNote(
  scope: { class: string; kind: string | null; tier: string | null }[],
): LocalizedText {
  return wasm().grantBoundNote(scope) as LocalizedText;
}

// ── nest-trust label maps (`fauna_client_pair::{grant_scope_labels,
// status_label, backup_status_label, mint_option_label}`) — the shared enum→i18n-key maps linux/tui (native) and
// android (UniFFI) already consume; web stops hand-rolling its own copies
// (priority #2). Each returns a `LocalizedText` resolved via
// `resolveLocalized`. Requires `ensureWasm()` first (sync).

/** The folder a folder read grant covers — `fauna_client_pair::TrustFolder`
 *  as serde carries it (externally tagged). */
export type TrustFolder = { Named: { name: string } } | 'Deleted';

/** A grant row's or History entry's whole scope line, one label per tuple —
 *  `fauna_client_pair::grant_scope_labels`, which names a folder grant's
 *  folder (the row's `folder`, resolved in shared Rust) in place of the bare
 *  folder read; a scopeless `Revoke` of such a grant yields the folder alone. */
export function grantScopeLabels(
  scope: { class: string; kind: string | null; tier: string | null }[],
  folder: TrustFolder | null | undefined,
): LocalizedText[] {
  return wasm().grantScopeLabels(scope, folder ?? null) as LocalizedText[];
}

/** A grant's `TrustLiveness` → its localized status word
 *  (`nest-trust-grant-status`). */
export function statusLabel(l: string): LocalizedText {
  return wasm().statusLabel(l) as LocalizedText;
}

/** A backup row's `TrustBackupStatus` → its localized status word
 *  (`nest-trust-backup-status`). */
export function backupStatusLabel(s: string): LocalizedText {
  return wasm().backupStatusLabel(s) as LocalizedText;
}

/** A mint-picker option as serde carries it (`fauna_client_pair::TrustMintOption`). */
export type TrustMintOptionShape = {
  use_case: string;
  tier: string | null;
  scope: { class: string; kind: string | null; tier: string | null }[];
  holder_candidates: string[];
};

/** A mint-picker option's use case → its localized label
 *  (`nest-trust-mint-scope-select`); the paywalled option names WHICH tier via
 *  the `{tier}` named placeholder. `o` is the full `TrustMintOption`, not just
 *  its `use_case`/`tier`. */
export function mintOptionLabel(o: TrustMintOptionShape): LocalizedText {
  return wasm().mintOptionLabel(o) as LocalizedText;
}

/** `fauna_client_pair::mint_option_note` — the note the mint flow shows
 *  before the confirm for this option (`nest-trust-mint-materialize-note`, the
 *  materialization options' honesty copy), or `null` when it carries none. */
export function mintOptionNote(o: TrustMintOptionShape): LocalizedText | null {
  return (wasm().mintOptionNote(o) ?? null) as LocalizedText | null;
}

/** `fauna_client_pair::mint_option_default_duration` — the duration the mint
 *  flow pre-selects for this option, given the row's `mint_default_duration`
 *  (a materialization option pre-selects the standard window). */
export function mintOptionDefaultDuration(
  o: TrustMintOptionShape,
  rowDefault: TrustGrantDuration,
): TrustGrantDuration {
  return wasm().mintOptionDefaultDuration(o, rowDefault) as TrustGrantDuration;
}

/** A third-party principal's grant or History scope, one label per publisher
 *  and mode — `fauna_client_pair::principal_scope_labels`; the page joins the
 *  resolved labels with `"; "`. */
export function principalScopeLabels(
  scope: { class: string; kind: string | null; tier: string | null }[],
  folder: TrustFolder | null | undefined,
): LocalizedText[] {
  return wasm().principalScopeLabels(scope, folder ?? null) as LocalizedText[];
}

/** A principal's grant liveness word — `fauna_client_pair::trust_status_label`
 *  with `canRenew = false` (*Expired — the app will ask again*). */
export function principalStatusLabel(l: string): LocalizedText {
  return wasm().trustStatusLabel(l, false) as LocalizedText;
}

/** The honest-bound note on a principal's live key — the shared
 *  `fauna_client_pair::principal_grant_bound_note`: the standing wording in
 *  the app's voice, "disconnecting" for the row's one revoke
 *  (`connected-apps.md` § The trust facet and history lens → *The Now lens*). */
export function principalGrantBoundNote(): LocalizedText {
  return wasm().principalGrantBoundNote() as LocalizedText;
}

/** A History row's line — `fauna_client_pair::history_line_text` over the
 *  caller's resolved `scope` and `when`. */
export function historyLineText(kind: string, scope: string, when: string): LocalizedText {
  return wasm().historyLineText(kind, scope, when) as LocalizedText;
}

/** A grant's mint duration — the shared `TrustGrantDuration` serde names. */
export type TrustGrantDuration = 'OneOff' | 'Standard';

/** `fauna_client_pair::mint_duration_options` — what the duration select offers. */
export function mintDurationOptions(): TrustGrantDuration[] {
  return wasm().mintDurationOptions() as TrustGrantDuration[];
}

/** `fauna_client_pair::duration_label` — a duration option's localized label. */
export function durationLabel(d: TrustGrantDuration): LocalizedText {
  return wasm().durationLabel(d) as LocalizedText;
}

/** `view_model::AUTO_RENEW_CHECK_SECS` — the auto-renew loop's cadence. */
export function autoRenewCheckSecs(): number {
  return wasm().autoRenewCheckSecs() as number;
}

export function buildInviteRequestSubmit(secretHex: string, handle: string, message: string): { actor_id: string; handle: string; message: string; timestamp: number; signature: string } {
  const json = wasm().build_invite_request_submit(secretHex, handle, message);
  return JSON.parse(json);
}

export function buildInviteRequestCancel(secretHex: string): { actor_id: string; timestamp: number; signature: string } {
  const json = wasm().build_invite_request_cancel(secretHex);
  return JSON.parse(json);
}

export async function buildPost(
  secretHex: string,
  body: string,
  tags: string[],
  replyToHex: string,
): Promise<Uint8Array> {
  await ensureWasm();
  return wasm().build_post(secretHex, body, JSON.stringify(tags), replyToHex);
}

export async function buildPostWithMedia(
  secretHex: string,
  body: string,
  tags: string[],
  mediaItems: { hash: string; media_type: string; size_bytes: number }[],
  replyToHex: string,
): Promise<Uint8Array> {
  await ensureWasm();
  return wasm().build_post_with_media(secretHex, body, JSON.stringify(tags), JSON.stringify(mediaItems), replyToHex);
}

// Decode a post body fetched BY ID (`fauna.posts.get(requestedPostId)`): the
// shared `decode_post_shaped_fetched_as`, so `valid` is signature ∧ the bytes'
// wire id == `requestedPostId`. There is deliberately no unbound decode face —
// paint the result only through `paintableDecodedPost` (`#lib/feed-utils`).
export async function decodePostFetchedAs(requestedPostId: string, data: Uint8Array): Promise<any> {
  await ensureWasm();
  return JSON.parse(wasm().decodePostFetchedAs(requestedPostId, data));
}

// The resolved-post plain-text extraction the tier-1 spam-model client-write path
// trains on (`fauna_core::data::Post::decode_resolved_bytes(data).map(body_text)`, the
// `postBodyText` wasm export) — the raw bytes `fauna.posts.get` returns, decoded via the
// SAME path the nest indexer/train handler uses, so a client-path train is byte-identical
// with a nest-path train on the same post. `undefined` if the bytes decode as neither the
// embed-as-bytes signed shape nor a bare canonical `Post`. See
// `docs/goal/behavior/mail-spam.md` § Encrypted-mode interaction.
export function postBodyText(data: Uint8Array): string | undefined {
  return (wasm().postBodyText(data) as string | undefined) ?? undefined;
}

// ── Upload sidecar (audience-keyed seal + UploadSidecar) ─────
//
// Wrappers over `fauna_media::process_and_seal`. Each yields the two
// multipart parts (`sidecar` + `bytes`) the nest's `POST /api/v1/blob`
// expects, plus the MIME to record on the referencing content. Audience is
// chosen by the call-site: the photo library seals under the owner's
// `BackupKey` (`Library`); feed attachments pass through (`PublicPost`).

/** The multipart-ready output of an audience-keyed seal. */
export interface SealedUpload {
  /** DAG-CBOR-encoded `UploadSidecar` — the `sidecar` multipart part. */
  sidecar: Uint8Array;
  /** Sealed (Library) or plaintext (PublicPost) blob bytes — the `bytes` part. */
  bytes: Uint8Array;
  /** MIME to record on the referencing content's `MediaItem`. */
  mime: string;
  /** The thumbnail blob's own `sidecar` + `bytes` parts, when the shared
   *  `process_media` derived a thumbnail (an image larger than 300×300);
   *  `undefined` otherwise.
   *
   *  POST this as a SECOND blob, **before** the primary: `sidecar` above
   *  already declares `blake3` of `thumbnail.bytes` as its `thumbnail_hash`,
   *  and the nest records that pointer when it ingests the primary. Drop it and
   *  the stored pointer names a blob that was never uploaded, which the nest's
   *  `?thumb=1` lookup degrades by serving the full-size original. */
  thumbnail?: { sidecar: Uint8Array; bytes: Uint8Array };
}

/** Copy the wasm payload's fields into a plain object, then free the handle.
 *  The getters return JS-owned copies, so the result outlives `free()`. */
function takeUploadPayload(p: WasmUploadPayload): SealedUpload {
  const out: SealedUpload = { sidecar: p.sidecar, bytes: p.bytes, mime: p.mime };
  const thumbSidecar = p.thumbnailSidecar;
  const thumbBytes = p.thumbnailBytes;
  if (thumbSidecar && thumbBytes) out.thumbnail = { sidecar: thumbSidecar, bytes: thumbBytes };
  p.free();
  return out;
}

/** Seal owner-only library media under the owner's `BackupKey` (derived from
 *  the identity seed) and build its `UploadSidecar`. */
export async function processAndSealLibrary(secretHex: string, data: Uint8Array): Promise<SealedUpload> {
  await ensureWasm();
  return takeUploadPayload(wasm().process_and_seal_library(data, secretHex));
}

/** Seal a public-post blob attachment (plaintext passthrough) and build its
 *  `UploadSidecar`. `mime` is the browser-supplied Content-Type; `hasC2pa` is
 *  the browser's own C2PA manifest detection over the raw bytes (already-shipped
 *  viewer SDK) — `media.md` § C2PA provenance, *Upload-side `has_c2pa` population
 *  on web*. */
export async function processAndSealPublicPost(
  data: Uint8Array,
  mime: string,
  hasC2pa: boolean,
): Promise<SealedUpload> {
  await ensureWasm();
  return takeUploadPayload(wasm().process_and_seal_public_post(data, mime, hasC2pa));
}

/** Seal one compose attachment for the composer's **current** audience — the
 *  SPA's door onto the shared-Rust seal-by-id helper (`media.md` § Encryption
 *  at rest). Use this, not `processAndSealPublicPost`, in the feed composer:
 *  that entry point seals only the public audience, because a tier's period key
 *  never crosses the wasm boundary, so a tier-restricted post's photo can only
 *  be sealed on the far side of it.
 *
 *  Stage the gate FIRST (`updateComposeGate`), then call this, then upload —
 *  the audience decides the seal, and a blob POSTed before the audience is
 *  known is a plaintext copy no blob DELETE can remove.
 *
 *  Returns the same `SealedUpload` shape as the public path, so the upload glue
 *  is identical; `mime` is the plaintext's real type, which is what the
 *  `MediaItem` must record. */
export async function sealComposeAttachment(
  manager: { sealComposeAttachment(raw: Uint8Array): Promise<unknown> },
  data: Uint8Array,
): Promise<SealedUpload> {
  await ensureWasm();
  return takeUploadPayload((await manager.sealComposeAttachment(data)) as never);
}

/** The DAG-CBOR `UploadSidecar` bytes for a gated post's already-sealed
 *  full-body blob (`PeriodRestrictedPost`, mime `application/octet-stream`) —
 *  the shared web twin of native `upload_gated_post_blob`'s sidecar, so every
 *  app ships a byte-identical sidecar (feed.md § Encryption at rest). The
 *  sealed bytes come from `WasmFeedManager.prepareGatedBlob`; POST both as the
 *  multipart `sidecar` + `bytes` parts of `/api/v1/blob`. */
export async function gatedPostSidecar(): Promise<Uint8Array> {
  await ensureWasm();
  return wasm().gated_post_sidecar();
}

// The legacy standalone MLS engine plane (thread-local `mls_init_engine` +
// IndexedDB persistence + the `fauna_mls_active_tab` single-tab lease +
// `beforeunload` localStorage backup) was RETIRED with slice 6 of
// devices.md § Cross-device MLS group-state sync: the conversations manager's
// engine (`#lib/conversations` / `libs/fauna-wasm/src/conversations.rs`) is the
// ONE web MLS engine — multi-tab-safe via the nest replica + CAS, and the only
// minter of key packages (a second engine's private init keys would be
// invisible to the engine that processes Welcomes).

// ── File chunking ───────────────────────────────────────────

export async function chunkFile(data: Uint8Array): Promise<{
  manifest: { file_hash: string; total_size: number; chunk_count: number };
  chunks: Array<{ hash: string; data: string }>;
}> {
  await ensureWasm();
  return JSON.parse(wasm().chunk_file(data));
}

// ── Content moderation ──────────────────────────────────────

export interface ClassifyLabel {
  category: string;
  confidence: number;
}

export function classifyText(text: string): ClassifyLabel[] {
  const json = wasm().classify_text(text);
  return JSON.parse(json);
}

// `buildScanReport` (and later the whole scan-report producer) was removed —
// its client-side producer was retired 2026-07-19 (`moderation.md` § State &
// data shape) and the `fauna.moderation.scan_report` kind itself left the wire
// 2026-09-24 with the compat-remnant sweep.

// The client-side Bayesian spam filter (bayesImport/bayesExport/
// bayesTrainSpam/bayesTrainHam/bayesScore/bayesReset, wrapping the retired
// `bayespam` crate) was removed — it had zero production callers (only
// `spam-model.ts`'s manual export/import round-trip); the real on-device
// "Fauna-app" scoring position (`docs/goal/behavior/mail-spam.md` § Scoring
// placement) is `libs/fauna-client-mail-settings/src/inbox_scorer.rs`,
// scoring against the shared `fauna_mail::spam::SpamModel`.

// ── Value formatting (shared `fauna_core::format`) ────────────
//
// Thin sync wrappers over the wasm boundary; the display helpers live in
// `#lib/value-format`. See `docs/goal/behavior/value-formatting.md`.

/** `{ localized?: {key,args}, absolute_epoch_ms?: number }` — `localized` is
 *  set for recent buckets; `absolute_epoch_ms` for `≥7d` (render a native date). */
export interface RelativeTimeDisplay {
  localized: LocalizedText | null;
  absolute_epoch_ms: number | null;
}

// ── The Status page's element texts ────────────────────────────────────
// `ui/status.md` § State & data shape. The seven `status-*` element texts from
// the legs web has (no local sync agent, so the two `sync_*` stay `null`): each
// is the bare value, `null` = the leg is not loaded and the element is NOT
// rendered. Computed once in shared Rust (`fauna_client_status::render_static`).

/** Mirrors shared Rust `fauna_client_status::StatusText`. */
export interface StatusText {
  node_domain: string | null;
  node_version: string | null;
  sync_pending: string | null;
  sync_last: string | null;
  mls_key_packages: string | null;
  mls_channels: string | null;
  build_sha: string | null;
}

/** `node` is `statusNode`'s reply (or `null`), `keyPackages` the bearer's
 *  `keypackageCount` (or `null` until it resolves), `channels` the live
 *  `WasmConversationsManager.secureChannelCount()`, `buildStamp` the
 *  compile-time commit (`dev`/empty/`null` = an unstamped build, no row). */
export function statusTextRaw(
  node: NodeLeg | null,
  keyPackages: number | null,
  channels: number,
  buildStamp: string | null,
): StatusText {
  return wasm().statusText(node, keyPackages ?? undefined, channels, buildStamp ?? undefined) as StatusText;
}

/** The product version this app is (`fauna-wasm`'s `buildVersion` — the
 *  workspace version, `product-version.md` § The model). */
export function buildVersion(): string {
  return wasm().buildVersion() as string;
}

/** The organisation's terms URL (`fauna-wasm`'s `termsUrl` — `fauna_core::TERMS_URL`,
 *  `terms-and-content-guidelines.md` § The decisions, item 4 (d)). */
export function termsUrl(): string {
  return wasm().termsUrl() as string;
}

export function byteSizeRaw(bytes: number): LocalizedText {
  return wasm().byteSize(bytes) as LocalizedText;
}

export function relativeTimeRaw(nowMs: number, thenMs: number): RelativeTimeDisplay {
  return wasm().relativeTime(nowMs, thenMs) as RelativeTimeDisplay;
}

/** `{ clock?: string, localized?: {key,args}, absolute_epoch_ms?: number }` —
 *  exactly one set: `clock` ("HH:MM", 24h local) for today, `localized` for
 *  Yesterday / a weekday, `absolute_epoch_ms` for `≥7d` (render a native date).
 *  Bucketed in the caller's local timezone (`utcOffsetSeconds`). */
export interface ConversationTimestampDisplay {
  clock: string | null;
  localized: LocalizedText | null;
  absolute_epoch_ms: number | null;
}

export function conversationTimestampRaw(
  nowMs: number,
  thenMs: number,
  utcOffsetSeconds: number,
): ConversationTimestampDisplay {
  return wasm().conversationTimestamp(
    nowMs,
    thenMs,
    utcOffsetSeconds,
  ) as ConversationTimestampDisplay;
}

// ── Admin numeric-field validators (shared `fauna_core::format`) ──
//
// Input validation (not formatting), so they return a plain `number | undefined`
// rather than a `LocalizedText`. Consumed as `parse*(text) ?? prev` so a
// blank/unparseable edit keeps the persisted value (never silently zeroes a
// cap/knob). The wasm twin of the native `parse_cap`/`parse_count`/
// `parse_count_u64` UniFFI exports, so web stops hand-rolling the parse rules
// (priority #2). See value-formatting.md §§ Tier cap / Mail-knob validation.

/** Parse an admin tier-cap field → the non-negative cap, or `undefined`
 *  (negatives clamp to `0`). `admin/settings/+page.svelte`. */
export function parseCap(text: string): number | undefined {
  return wasm().parseCap(text) ?? undefined;
}

/** The default lapse tier (`fauna_protocol::admin::DEFAULT_LAPSE_TIER`) a
 *  membership draft falls back to. `admin/settings/+page.svelte`. */
export function defaultLapseTier(): string {
  return wasm().defaultLapseTier();
}

/** Parse an admin-mail `u32` integer knob → the value, or `undefined`. A leading
 *  `+` is accepted (canonical rule). `admin/mail/+page.svelte`. */
export function parseCount(text: string): number | undefined {
  return wasm().parseCount(text) ?? undefined;
}

/** The `u64` sibling of {@link parseCount} for the IMAP storage-bytes ceiling. */
export function parseCountU64(text: string): number | undefined {
  return wasm().parseCountU64(text) ?? undefined;
}

/** The signed-`i64` per-alias sibling of {@link parseCount} for the mail-alias
 *  `rate_limit_per_hour` override (non-negative cap; empty/invalid → `undefined`
 *  = "no override"). `MailAliasesSection.svelte`. */
export function parseCountI64(text: string): number | undefined {
  return wasm().parseCountI64(text) ?? undefined;
}

/** Parse a user-entered admin port field (CalDAV/serving-port) → a validated
 *  `1..=65535` TCP port, or `undefined` for empty/non-numeric/out-of-range
 *  input (incl. `0`). The wasm twin of the native `parse_port` UniFFI export
 *  android/apple/windows already consume. `admin-calendar`/`admin-nest`
 *  `+page.svelte`. See value-formatting.md § Port validation. */
export function parsePort(text: string): number | undefined {
  return wasm().parsePort(text) ?? undefined;
}

/** Parse a user-entered declared-region code (`admin-nest-region-input`) → a
 *  validated 2-8 character code (each an uppercase ASCII letter or digit), or
 *  `undefined` for a malformed one — never case-folded (two spellings of one
 *  region must not both be storable). The wasm twin of the native
 *  `admin_parse_region_code` UniFFI export android/apple/windows consume.
 *  `admin-nest` `+page.svelte`. See region-blocking.md § Region determination. */
export function adminParseRegionCode(text: string): string | undefined {
  return wasm().adminParseRegionCode(text) ?? undefined;
}

/** `fauna_client_moderation::takedown_form_view` → what the admin-nest
 *  legal-takedown console renders (`moderation.md` § Legal takedown →
 *  Invocation surface) — the ONE shared gating/wording every app applies (a
 *  citation-less takedown is never armable; a note-less RESTORE is; the armed
 *  confirm names verb + content + citation). Pure — no nest hop. */
export interface TakedownFormView {
  can_submit: boolean;
  blocked_reason: LocalizedText | null;
  arm_label: LocalizedText;
  confirm_summary: LocalizedText;
  confirm_label: LocalizedText;
}

export function takedownFormView(
  contentId: string,
  conversation: boolean,
  legalReference: string,
  restore: boolean,
): TakedownFormView {
  return wasm().takedownFormView(
    contentId,
    conversation,
    legalReference,
    restore,
  ) as TakedownFormView;
}

/** `fauna_client_moderation::takedown_verdict` → the console's outcome line
 *  (`admin-nest-takedown-status`). Pass the dispatch rejection's message on
 *  failure, `null` on success. */
export function takedownVerdict(restore: boolean, error: string | null): LocalizedText {
  return wasm().takedownVerdict(restore, error ?? undefined) as LocalizedText;
}

/** `fauna_client_moderation::row_is_appealable` → whether a merged queue row
 *  (`moderationQueue`'s output) carries a nest-issued decision to appeal — true
 *  for a server row only; a local detection's lever is the correction button
 *  (`moderation.md` § Legal takedown — the transparency triple's second leg).
 *  Twin of native's `row_is_appealable`. Pure — no nest hop. */
export function moderationRowIsAppealable(row: QueueRow): boolean {
  return wasm().moderationRowIsAppealable(row);
}

/** `fauna_client_moderation::appeal_form_view` → what the queue's appeal form
 *  renders: submit gating (a reasonless or over-long appeal is never
 *  submittable, with the reason stated), the submit label, and the summary
 *  naming the content the appeal is filed against. Pass the content id
 *  captured when the form OPENED and the reason as typed. */
export interface AppealFormView {
  can_submit: boolean;
  blocked_reason: LocalizedText | null;
  submit_label: LocalizedText;
  summary: LocalizedText;
}

export function appealFormView(contentId: string, reason: string): AppealFormView {
  return wasm().appealFormView(contentId, reason) as AppealFormView;
}

/** `fauna_client_moderation::appeal_verdict` → the appeal's outcome line
 *  (`appeal-status`). Pass the dispatch rejection's message on failure, `null`
 *  on success. */
export function appealVerdict(error: string | null): LocalizedText {
  return wasm().appealVerdict(error ?? undefined) as LocalizedText;
}

// ── User-initiated reporting (`moderation.md` § User-initiated reporting →
// *Where logic lives*) — the wasm twins of the UniFFI `abuse_report.rs` faces.
// The sheet's gating and every sentence are shared Rust's
// (`fauna_client_moderation::report`); the SPA paints what comes back.

/** The wire's tagged `AbuseReportSubject`. */
export type AbuseReportSubject =
  | { kind: 'post'; cid: string }
  | { kind: 'message'; channel: string; record_cid: string }
  | { kind: 'actor'; actor_id: string };

/** What a surface holds when it opens the sheet. */
export interface ReportTarget {
  subject: AbuseReportSubject;
  /** The nest holds no readable bytes for it (a message; a gated post). */
  sealed: boolean;
  /** The author's hex actor id — routes the report to their home nest. */
  author: string | null;
  /** The text the client already holds — the excerpt source. */
  plaintext: string | null;
}

/** The sheet's draft; `reason` is a wire token (`spam`, `harassment`, …) or null. */
export interface ReportForm {
  reason: string | null;
  note: string;
  include_text: boolean;
  block_author: boolean;
}

export interface ReportSheetView {
  title: LocalizedText;
  reason_label: LocalizedText;
  reasons: { reason: string; label: LocalizedText }[];
  note_label: LocalizedText;
  show_include_text: boolean;
  include_text_label: LocalizedText;
  block_author_label: LocalizedText;
  submit_label: LocalizedText;
  cancel_label: LocalizedText;
  can_submit: boolean;
  blocked_reason: LocalizedText | null;
}

/** `ReportTarget::post` — a feed post; `gated` is the sealed rule's post arm
 *  (the post was opened through a key). */
export function reportPostTarget(
  cid: string,
  author: string,
  plaintext: string,
  gated: boolean,
): ReportTarget {
  return wasm().reportPostTarget(cid, author, plaintext, gated) as ReportTarget;
}

/** `ReportTarget::actor` — the OTHER profile. */
export function reportActorTarget(actorId: string): ReportTarget {
  return wasm().reportActorTarget(actorId) as ReportTarget;
}

/** `ReportTarget::message` — a conversation message off its plane ref; `null`
 *  for a mail / bridged message, which paints no report verb. */
export function reportMessageTarget(
  planeScope: string,
  recordDigest: string,
  senderActor: string | null,
  plaintext: string,
): ReportTarget | null {
  return wasm().reportMessageTarget(
    planeScope,
    recordDigest,
    senderActor ?? undefined,
    plaintext,
  ) as ReportTarget | null;
}

/** `report::report_sheet_view` — the sheet's per-keystroke fold. */
export function reportSheetView(target: ReportTarget, form: ReportForm): ReportSheetView {
  return wasm().reportSheetView(target, form) as ReportSheetView;
}

/** `report::report_failed` — the line a failed send paints on `error-message`. */
export function reportFailed(error: string): LocalizedText {
  return wasm().reportFailed(error) as LocalizedText;
}

/** `report::report_queued` — the `report-status` line after a report was
 *  queued with no nest. */
export function reportQueued(): LocalizedText {
  return wasm().reportQueued() as LocalizedText;
}

/** `report::report_block_not_sent` — the `error-message` line when a queued
 *  report asked to block its author (the block needs the nest). */
export function reportBlockNotSent(): LocalizedText {
  return wasm().reportBlockNotSent() as LocalizedText;
}

/** `report::ledger_title` / `ledger_empty`. */
export function reportLedgerWords(): { title: LocalizedText; empty: LocalizedText } {
  return wasm().reportLedgerWords() as { title: LocalizedText; empty: LocalizedText };
}

/** `report::withdraw_verdict` — `null` on success. */
export function reportWithdrawVerdict(error: string | null): LocalizedText | null {
  return wasm().reportWithdrawVerdict(error ?? undefined) as LocalizedText | null;
}

/** `report::resolve_verdict` — `acted` false is a dismissal. */
export function reportResolveVerdict(acted: boolean, error: string | null): LocalizedText {
  return wasm().reportResolveVerdict(acted, error ?? undefined) as LocalizedText;
}

/** `report::message_subject` — the subject for a conversation message from its
 *  plane ref; `null` for a mail / bridged message (no report verb). */
export function reportMessageSubject(
  planeScope: string,
  recordDigest: string,
): AbuseReportSubject | null {
  return wasm().reportMessageSubject(planeScope, recordDigest) as AbuseReportSubject | null;
}

/** `report::takedown_prefill` — what *open takedown* pre-fills the console
 *  with; `null` for an account. */
export function reportTakedownPrefill(
  subject: AbuseReportSubject,
): { content_id: string; conversation: boolean } | null {
  return wasm().reportTakedownPrefill(subject) as {
    content_id: string;
    conversation: boolean;
  } | null;
}

/** One reporter-ledger row (`moderation-report-item`), worded by the shared fold. */
export interface ReportLedgerRow {
  report_id: string;
  subject: AbuseReportSubject;
  created_at: number;
  reason: LocalizedText;
  status: LocalizedText;
  outcome: LocalizedText | null;
  routed_to: LocalizedText;
  can_withdraw: boolean;
}

/** One admin-queue row (`admin-nest-report-item`), worded by the shared fold. */
export interface ReportQueueRow {
  report_id: string;
  subject: AbuseReportSubject;
  subject_actor: string | null;
  reason: LocalizedText;
  /** The wire reason token — what `reportBlockConfirmSummary` takes. */
  reason_token: string;
  note: string | null;
  excerpt: string | null;
  origin: LocalizedText;
  created_at: number;
  can_open_takedown: boolean;
  /** The shared `block::block_form_view` verdict: only an item subject arms Block. */
  can_block: boolean;
}

/** `block::BlockFormView` — the Block / Unblock control's render decisions. */
export interface BlockFormView {
  can_submit: boolean;
  blocked_reason: LocalizedText | null;
  arm_label: LocalizedText;
  confirm_label: LocalizedText;
}

/** One blocked-list row (`admin-nest-blocked-item`), worded by the shared
 *  `blocked_row_view` beside the wire `subject` and `reason_token`. */
export interface BlockedRow {
  report_id: string;
  subject: AbuseReportSubject;
  subject_kind: string;
  subject_id: string;
  reason_token: string;
  reason: LocalizedText;
  blocked_at: number;
  unblock: BlockFormView;
}

/** `block::block_form_view` — the Block (queue row, `restore` false) / Unblock
 *  (blocked list) control. */
export function reportBlockFormView(subject: AbuseReportSubject, restore: boolean): BlockFormView {
  return wasm().reportBlockFormView(subject, restore) as BlockFormView;
}

/** `block::block_confirm_summary` — the armed confirm naming verb, item and
 *  reason. `{item}` and `{reason}` are keys: resolve with
 *  `resolveLocalizedNested`. */
export function reportBlockConfirmSummary(
  subject: AbuseReportSubject,
  reasonToken: string,
  restore: boolean,
): LocalizedText {
  return wasm().reportBlockConfirmSummary(subject, reasonToken, restore) as LocalizedText;
}

/** `block::block_verdict` — `null` error is success. */
export function reportBlockVerdict(restore: boolean, error: string | null): LocalizedText {
  return wasm().reportBlockVerdict(restore, error ?? undefined) as LocalizedText;
}

/** `fauna_core::obligation::admin_block_notice` — the shared notice an
 *  admin-blocked post or message paints in its body position. `{reason}` is a
 *  key: resolve with `resolveLocalizedNested`. */
export function adminBlockNotice(reasonToken: string): LocalizedText {
  return wasm().adminBlockNotice(reasonToken) as LocalizedText;
}

// ── Outside-app sign-in keys (`admin-nest-oauth-*`) — the pure word folds of
// `fauna_client_admin` (authorization-server.md § The issuer → Two rotation
// arms), the wasm twins of the UniFFI faces the natives render. The section
// decides no sentence of its own; the calls that dispatch are `#lib/rpc`'s.

/** `fauna_client_admin::issuer_key_row_label` → one
 *  `admin-nest-oauth-key-item` line: the signer's kid, or how many more
 *  whole minutes a retired key is accepted. `nowSecs` is the clock at paint
 *  (epoch seconds) — the countdown is the point of a retired key's line. */
export function issuerKeyRowLabel(row: IssuerKeyRow, nowSecs: number): LocalizedText {
  return wasm().issuerKeyRowLabel(row, nowSecs) as LocalizedText;
}

/** `fauna_client_admin::issuer_key_rotate_cost` → the ordinary rotation's
 *  cost, painted beside `admin-nest-oauth-rotate-button` (it has no confirm). */
export function issuerKeyRotateCost(view: IssuerKeyView): LocalizedText {
  return wasm().issuerKeyRotateCost(view) as LocalizedText;
}

/** `fauna_client_admin::issuer_forced_confirm_view` → the armed confirm's
 *  summary + confirm label for `arm`, folded ONCE at arm time over the view
 *  the admin is looking at and never re-folded while armed. */
export function issuerForcedConfirmView(
  arm: IssuerForcedArm,
  view: IssuerKeyView,
): IssuerForcedConfirmView {
  return wasm().issuerForcedConfirmView(arm, view) as IssuerForcedConfirmView;
}

/** Display host of a `scheme://host[:port]/…` URL (scheme/port/path dropped),
 *  e.g. `"example.com"` for `"https://example.com/article"`; returns the
 *  original string when no host can be isolated. The wasm twin of the native
 *  `url_host` UniFFI export linux/tui/android/apple/windows already consume —
 *  `LinkPreviewCard.svelte`'s `link-preview-domain`. See value-formatting.md
 *  § URL host display. */
export function urlHost(url: string): string {
  return wasm().urlHost(url);
}

// ── Email filter create-dialog encoders (shared `fauna_protocol::email`) ──
//
// Thin sync wrappers over the shared `encode_filter_rule` / `encode_filter_action`
// — the create-filter dialog's (rule-kind, value) / (action, reject-reason) →
// typed-wire map that every app used to hand-roll (drifting on tag casing,
// rule coverage, and the reject-reason default). Now one source of truth so web
// can't drift from what the nest deserializes. Each returns the externally-tagged
// shape web already built (`{ SenderIs: { address } }`; `"Allow"` / `{ Reject:
// { reason } }`) and THROWS a string on an unknown kind (surfaced to the form's
// error line). See `docs/goal/ui/settings.md` § Email filter create-dialog
// encoding + `docs/goal/behavior/smtp-server.md` § Email filter rules.

export function encodeEmailFilterRule(kind: string, value: string): Record<string, unknown> {
  return wasm().encodeEmailFilterRule(kind, value) as Record<string, unknown>;
}

// Every input the shared filter form collects for its action — the wasm
// `FilterActionInputs` (snake_case, `fauna_protocol::email`). The form holds
// the whole object as state, so an edit writes back every action's inputs
// unchanged.
export interface FilterActionInputs {
  kind: string;
  reject_reason: string;
  forward_address: string;
  keep_local_copy: boolean;
  file_into_mailbox: string;
  label: string;
  auto_reply_subject: string;
  auto_reply_body: string;
  auto_reply_interval_hours: string;
}

// The action tags the form's dropdown offers
// (`fauna_protocol::email::SUPPORTED_ACTION_KINDS`).
export const FILTER_ACTION_KINDS = ['Allow', 'Discard', 'Reject', 'Forward', 'FileInto', 'AddLabel', 'AutoReply'];

// A fresh form's action inputs: the first dropdown entry, every input at its
// default (`FilterActionInputs::default()` — keep-a-local-copy checked).
export function defaultFilterActionInputs(): FilterActionInputs {
  return {
    kind: FILTER_ACTION_KINDS[0],
    reject_reason: '',
    forward_address: '',
    keep_local_copy: true,
    file_into_mailbox: '',
    label: '',
    auto_reply_subject: '',
    auto_reply_body: '',
    auto_reply_interval_hours: '',
  };
}

// Every input the shared filter form collects for its condition — the wasm
// `FilterRuleInputs`: the rule-type tag, the value field, a header-contains
// condition's header value and a spam-score condition's score in points.
export interface FilterRuleInputs {
  kind: string;
  value: string;
  header_value: string;
  spam_score: string;
}

// The condition tags the form's dropdown offers
// (`fauna_protocol::email::SUPPORTED_RULE_KINDS`).
export const FILTER_RULE_KINDS = [
  'SenderIs', 'SenderDomain', 'SubjectContains', 'BodyContains', 'HeaderExists', 'HeaderContains', 'SpamScoreAtLeast',
];

// A fresh form's condition inputs (`FilterRuleInputs::default()`).
export function defaultFilterRuleInputs(): FilterRuleInputs {
  return { kind: FILTER_RULE_KINDS[0], value: '', header_value: '', spam_score: '' };
}

export function encodeEmailFilterRuleInputs(inputs: FilterRuleInputs): Record<string, unknown> {
  return wasm().encodeEmailFilterRuleInputs(inputs) as Record<string, unknown>;
}

// The reverse of `encodeEmailFilterRuleInputs`; `null` only for a condition a
// newer build added.
export function describeEmailFilterRuleInputs(rule: Record<string, unknown> | string): FilterRuleInputs | null {
  return wasm().describeEmailFilterRuleInputs(rule) as FilterRuleInputs | null;
}

// The `filter-priority-input` buffer → the rule's order (blank is 0); throws
// on anything but a whole number.
export function parseFilterPriority(text: string): number {
  return wasm().parseFilterPriority(text) as number;
}

// The full form's edit gate (`fauna_protocol::email::filter_is_editable`).
export function filterIsEditable(filter: EmailFilter): boolean {
  return wasm().filterIsEditable(filter) as boolean;
}

export function encodeEmailFilterActionInputs(
  inputs: FilterActionInputs,
): string | Record<string, unknown> {
  return wasm().encodeEmailFilterActionInputs(inputs) as string | Record<string, unknown>;
}

// The edit dialog's reverse of the two encoders above: decode a stored
// EmailFilterRule/EmailFilterAction back into the create-dialog's (kind,
// value) pair, so the edit form pre-populates from the same shared source of
// truth instead of a hand-rolled per-variant switch. `null` for the richer
// variants no dialog collects (HeaderContains/SpamScoreAtLeast;
// FileInto/Forward/AutoReply/AddLabel) — that gap means "don't offer edit",
// not "this call failed", so it returns null rather than throwing.
// `filterIsEditableFor` is the row-level gate: true only when every rule + the
// action decode this way. See docs/goal/behavior/smtp-server.md § Email
// filter rules.

export function describeEmailFilterRule(rule: Record<string, unknown> | string): [string, string] | null {
  return wasm().describeEmailFilterRule(rule) as [string, string] | null;
}

export function describeEmailFilterActionInputs(
  action: Record<string, unknown> | string,
): FilterActionInputs | null {
  return wasm().describeEmailFilterActionInputs(action) as FilterActionInputs | null;
}

// The `filter-action` list-row badge label for a stored `EmailFilterAction`.
// `fauna_protocol::email::filter_action_label` (over wasm) owns the action →
// key decision — unlike `describeEmailFilterActionInputs` (`null` for the
// richer variants, which only gates *editability*), this always resolves.
// Returns a `LocalizedText` the SPA resolves via `resolveLocalized`. See
// `docs/goal/behavior/smtp-server.md` § Email filter rules.
export function emailFilterActionLabel(action: Record<string, unknown> | string): LocalizedText {
  return wasm().emailFilterActionLabel(action) as LocalizedText;
}

export function filterIsEditableFor(filter: EmailFilter, kinds: string[]): boolean {
  return wasm().filterIsEditableFor(filter, kinds) as boolean;
}

export function durationSecsRaw(secs: number): LocalizedText {
  return wasm().durationSecs(secs) as LocalizedText;
}

export function graceCountdownRaw(deadlineMs: number, nowMs: number): LocalizedText | undefined {
  return wasm().graceCountdown(deadlineMs, nowMs) as LocalizedText | undefined;
}

// The three tip formatters MOVED to `#lib/payments` (resolved there rather than
// exposed raw, since `#lib/value-format`'s wrappers moved with them) — see
// `wasmCoreModule` above.

// Shared spam-threshold label band. `fauna_protocol::spam::spam_threshold_band`
// (over wasm) maps a 0.0–1.0 slider value to the canonical `aggressive` /
// `moderate` / `permissive` i18n key — the same buckets every app uses — so
// web stops re-deriving them inline. See `docs/goal/ui/settings.md` § Spam
// threshold slider labels.
export type SpamThresholdBandKey = 'aggressive' | 'moderate' | 'permissive';

export function spamThresholdBand(threshold: number): SpamThresholdBandKey {
  return wasm().spamThresholdBand(threshold) as SpamThresholdBandKey;
}

/** `save-spam-prefs`: `fauna_client_spam::possibility::save_preferences_possibility`
 *  — blocked while the preferences read is out (`pending`/`failed`) and while
 *  both sliders hold what the nest last confirmed (`common.nothing_to_save`). */
export function spamSavePreferencesPossibility(
  read: 'pending' | 'failed' | 'resolved',
  saved: { spam_threshold: number; phishing_threshold: number } | null,
  spam: number,
  phishing: number,
): Possibility {
  return wasm().spamSavePreferencesPossibility(
    read,
    saved?.spam_threshold,
    saved?.phishing_threshold,
    spam,
    phishing,
  ) as Possibility;
}

// Shared probability→per-mille conversion. `fauna_protocol::spam::probability_to_per_mille`
// (over wasm) is the SAME clamp+round math the nest and native apps use for a
// 0.0–1.0 spam/phishing threshold — web stops hand-rolling `Math.round(x * 1000)`.
export function probabilityToPerMille(probability: number): number {
  return wasm().probabilityToPerMille(probability);
}

// `fauna_core::data::InboxMode::to_wire` (over wasm) — the four `inbox-mode-*`
// wire tokens, in the same order tui's and linux's `INBOX_MODES` tables use.
// See `docs/goal/ui/settings.md` § Privacy sub-page item 7.
export function inboxModeValues(): string[] {
  return wasm().inboxModeValues() as string[];
}

// Shared handle-format validation. `fauna_protocol::handle::validate_handle`
// (over wasm) returns the canonical error message for a malformed handle, or
// `null` when valid — the SAME validator the nest enforces and linux/native
// apps call (the UniFFI twin is `fauna_ffi::handle::validate_handle`). The
// Settings change-handle form calls it pre-submit for instant feedback; a taken
// handle stays server-authoritative. See `docs/goal/ui/settings.md`
// § Where logic lives → Handle change.
export function validateHandle(handle: string): string | null {
  return wasm().validateHandle(handle) ?? null;
}

// `fauna_protocol::nostr_relay::relay_url_error` (over wasm) — the message
// for a relay address the user may not add (not `wss://`/`ws://` with a host,
// or a private-network address — `nest/network-exposure.md` § Rulings F7), or
// `null` when it is acceptable; the UniFFI twin is
// `fauna_ffi::nostr_relay::relay_url_error`. The Nostr settings "Add relay"
// control shows it via `resolveLocalized` instead of hand-rolling the check.
// See `docs/goal/ui/nostr.md`.
export function relayUrlError(url: string): LocalizedText | null {
  return (wasm().relayUrlError(url) as LocalizedText | undefined) ?? null;
}

// `fauna_protocol::pending_actions::describe_pending_action` (over wasm) —
// what a scheduled action will do, as one sentence (the
// `pending-action-description` contract). Shared with tui/linux
// (`PendingActionSummary::description` / `pending_description`) so an
// unrecognized `action_type` (client/nest skew) paints the same raw
// fallback everywhere. See `docs/goal/ui/settings.md` § Pending actions.
export function describePendingAction(actionType: string, target: string | null): string {
  return wasm().describePendingAction(actionType, target ?? undefined);
}

// `fauna_protocol::pending_actions::describe_pending_action_with_folder` (over
// wasm) — `describePendingAction` naming the folder an automatic prune targets,
// by the name the folder roster gave (`sessionFolderName`, `#lib/devices-session`);
// `null` paints the neutral sentence. See `docs/goal/ui/settings.md` § Pending
// actions.
export function describePendingActionWithFolder(
  actionType: string,
  target: string | null,
  folderName: string | null,
): string {
  return wasm().describePendingActionWithFolder(
    actionType,
    target ?? undefined,
    folderName ?? undefined,
  );
}

// `fauna_protocol::nostr_relay::trimmed_relay_input` (over wasm) — the
// trimmed relay input, or `null` when that's empty. Shared trim/empty rule
// every "Add relay" control applies (android/apple via the UniFFI twin
// `fauna_ffi::nostr_relay::trimmed_relay_input`). See `docs/goal/ui/nostr.md`.
export function trimmedRelayInput(input: string): string | null {
  return wasm().trimmedRelayInput(input) ?? null;
}

// `fauna_protocol::nostr_relay::relay_list_appending` (over wasm) —
// `existing` with `url` appended, or `null` when `url` is already present.
// Shared dedup-then-append rule every "Add relay" control applies once
// `relayUrlError` has returned null. See `docs/goal/ui/nostr.md`.
export function relayListAppending(existing: string[], url: string): string[] | null {
  return wasm().relayListAppending(existing, url) ?? null;
}

// Shared search-result formatters. `fauna_client_search::render` (over wasm)
// owns the canonical, prefix-aware + nest-accurate `content_type → badge` map
// and the FTS `<b>`-marker/entity snippet cleanup — the same map+cleanup every
// app uses — so web stops re-deriving its own `contentTypeLabel` and stops
// leaking raw `<b>` markers in snippets. `searchContentTypeBadge` returns a
// `LocalizedText` the SPA resolves via `resolveLocalized`. See
// `docs/goal/ui/search.md` § Implementation status today.
export function searchContentTypeBadge(contentType: string): LocalizedText {
  return wasm().searchContentTypeBadge(contentType) as LocalizedText;
}

export function searchCleanSnippet(raw: string): string {
  return wasm().searchCleanSnippet(raw) as string;
}

// `fauna_client_search::TYPE_FILTER_OPTIONS` — the `search-type-filter`
// option tokens, in render order. Shared so the SPA's dropdown can never
// drift from the mapping the manager applies to both search backends. See
// `docs/goal/ui/search.md` § State & data shape.
export function searchTypeFilterOptions(): string[] {
  return wasm().searchTypeFilterOptions() as string[];
}

// `fauna_client_search::type_filter_label` — what each `search-type-filter`
// option is *called*, the companion to `searchTypeFilterOptions`' *which tokens
// exist*. Expressed over the same badge map the result rows carry, so the
// dropdown and its own results can never read differently, and an unrecognised
// token surfaces raw rather than as a second entry reading "All" — which is
// exactly what this page's own closed `typeFilterLabel` match used to do. See
// `docs/goal/ui/search.md` § State & data shape → *Type filter*.
export function searchTypeFilterLabel(token: string): LocalizedText {
  return wasm().searchTypeFilterLabel(token) as LocalizedText;
}

/** Shared content-label badge presentation (`fauna_core::content_category`). */
export interface ContentLabelStyle {
  label: LocalizedText;
  /** Emoji icon. */
  icon: string;
  /** Background-tint base colour (hex) — apply at low alpha. */
  tint: string;
  /** Higher-contrast text/icon accent colour (hex). */
  accent: string;
}

// Shared content-label badge map. `fauna_core::content_category::content_label_style`
// (over wasm) owns the canonical 5-category vocabulary + the `category →
// label/icon/colour` map every app renders, so web stops hard-coding its
// `category-*` CSS + `categoryText`/`categoryIcon` maps (drift #157). Resolve
// `style.label` via `resolveLocalized`. See `moderation.md` § Where logic lives.
export function contentLabelStyle(category: string): ContentLabelStyle {
  return wasm().contentLabelStyle(category) as ContentLabelStyle;
}

/** One classifier verdict on a post or message (`ContentLabelEntry`). */
export interface ContentLabelEntry {
  category: string;
  confidence_per_mille: number;
}

// The `content-label-badge` label for an item's `labels`, in the badge's
// `category:confidence` prop form, or `undefined` when there are none. The PICK is
// the shared `fauna_core::content_category::primary_content_label` over wasm — one
// decision for the feed card and the DM bubble (moderation.md § Per-row badge data
// path), never a per-page reduce.
export function contentLabelBadgeFor(labels: ContentLabelEntry[] | null | undefined): string | undefined {
  if (!labels || labels.length === 0) return undefined;
  const top = wasm().primaryContentLabel(labels) as ContentLabelEntry | undefined;
  return top ? `${top.category}:${top.confidence_per_mille / 1000}` : undefined;
}

// Shared backup-destination row label. `fauna_core::format::backup_destination_label`
// (over wasm) returns the `display_name` when set (non-empty), else the destination
// URL's host (scheme/port/path stripped) — the same `destination_label` glue the
// native apps use — so web stops hand-rolling the `split('://')` host parse in
// `destLabel`. See `docs/goal/ui/backups.md` § State & data shape.
export function backupDestinationLabel(displayName: string | null, destinationNestUrl: string): string {
  return wasm().backupDestinationLabel(displayName ?? undefined, destinationNestUrl) as string;
}

/** `{ label: {key,args}, when?: RelativeTimeDisplay }` — `when` is set only when a real
 *  upload timestamp exists, and substitutes as the label's `{when}` arg. */
export interface BackupLastUploadDisplay {
  label: LocalizedText;
  when: RelativeTimeDisplay | null;
}

// Shared `backup-destination-last-upload-time` row text.
// `fauna_core::format::backup_last_upload_label` (over wasm) owns the never-vs-real key
// selection, the epoch-`0` guard, and the seconds→ms conversion web hand-rolled in
// `lastUploadText`. Pass the status's raw `last_upload_time` (unix **seconds**; absent or
// `0` ⇒ the "never" key, `when: null`). See `docs/goal/behavior/value-formatting.md`
// § Backup destination status labels.
export function backupLastUploadLabel(
  lastUploadSecs: number | null,
  nowMs: number,
): BackupLastUploadDisplay {
  return wasm().backupLastUploadLabel(lastUploadSecs ?? undefined, nowMs) as BackupLastUploadDisplay;
}

// Shared `backup-destination-backlog-count` row text.
// `fauna_core::format::backup_backlog_label` (over wasm) carries the absent-status 0
// baseline every app applied by hand, and returns a complete `LocalizedText` — no
// client-side composition; a row whose `writer_state` is refused reads the
// refusal in place of the count. See `docs/goal/behavior/value-formatting.md`
// § Backup destination status labels.
export function backupBacklogLabel(
  backlogCount: number | null,
  writerState: string | null,
): LocalizedText {
  return wasm().backupBacklogLabel(backlogCount ?? undefined, writerState ?? undefined) as LocalizedText;
}

/** Same `{ label, when? }` shape as `BackupLastUploadDisplay`, and deliberately a
 *  distinct type: the upload row is the *source nest* reporting on its own work,
 *  this one is what the *client's own* audit independently confirmed. A client
 *  rendering one where it meant the other is the confusion the audit exists to
 *  prevent (`fauna_core::format::BackupLastAuditDisplay`). */
export interface BackupLastAuditDisplay {
  label: LocalizedText;
  when: RelativeTimeDisplay | null;
}

// Shared `backup-destination-last-audit-time` row text.
// `fauna_core::format::backup_last_audit_label` (over wasm) owns the never-vs-real key
// selection and the seconds→ms conversion. Pass the audit record's raw
// `last_passed_at` (unix **seconds**; absent or `0` ⇒ the "never" key, `when: null` —
// which is honest and deliberately NOT an alert: a destination enrolled ten minutes
// ago has never passed an audit and is perfectly healthy). See
// `docs/goal/ui/backups.md` § Audit-alert surface.
export function backupLastAuditLabel(
  lastPassedSecs: number | null,
  nowMs: number,
): BackupLastAuditDisplay {
  return wasm().backupLastAuditLabel(lastPassedSecs ?? undefined, nowMs) as BackupLastAuditDisplay;
}

// Shared `backup-destination-last-audit-time` row text for a **client-device
// custodian** row. Same `{ label, when? }` shape as `backupLastAuditLabel` and
// resolved the same way — a separate door all the way down, because the
// owner-side loop and a custodian's self-report answer the same question from
// opposite sides of the trust line (`docs/goal/ui/backups.md`
// § Audit-alert surface → *The client-device arm*). `lastPassedSecs` is the
// status row's raw `last_audit_passed_at` (unix **seconds**; absent or `0` ⇒
// "Self-checked: not yet", never a verdict).
export function backupSelfAuditLabel(
  lastPassedSecs: number | null,
  nowMs: number,
): BackupLastAuditDisplay {
  return wasm().backupSelfAuditLabel(lastPassedSecs ?? undefined, nowMs) as BackupLastAuditDisplay;
}

/** Why one `backup-audit-alert` banner is showing — **opaque to the SPA**. It comes
 *  out of a `backupAuditRunPass` row and goes straight back into
 *  `backupAuditAlertLabel`; web never inspects or constructs one, because which
 *  verdicts are loud (and what each says) is shared Rust's single answer. */
export type BackupAuditAlertReason = unknown;

// Shared `backup-audit-alert` banner text for one failing destination — a complete
// `LocalizedText` naming both the destination and the reason (the banner is indexed,
// so a bare "backup problem" would not say *which* one).
// `fauna_core::format::backup_audit_alert_label` over wasm.
export function backupAuditAlertLabel(
  reason: BackupAuditAlertReason,
  destinationLabel: string,
): LocalizedText {
  return wasm().backupAuditAlertLabel(reason, destinationLabel) as LocalizedText;
}

// Whether a client-device custodian's reported `audit_state` (the status
// row's own field) must raise a `backup-audit-alert`. Absence and an
// unrecognised value both stay quiet — the single shared answer
// (`fauna_core::format::backup_self_audit_is_alerting`), so web cannot drift
// into alerting on a custodian that has simply not audited yet.
export function backupSelfAuditIsAlerting(auditState: string | null): boolean {
  return wasm().backupSelfAuditIsAlerting(auditState ?? undefined) as boolean;
}

// The opaque `BackupAuditAlertReason::SelfReported` value for a
// `backupSelfAuditIsAlerting`-flagged row's banner. Web never constructs a
// reason by hand — every other arm arrives pre-built on an audit row — so
// this is the one door that hands it one, keeping the type opaque above.
export function backupSelfReportedAlertReason(): BackupAuditAlertReason {
  return wasm().backupSelfReportedAlertReason();
}

// Feed the audit's observation high-water from a render path: "this client has
// displayed activity stamped `lastActivityMs`". Returns whether anything was
// persisted, so a caller can keep its own in-memory high-water and skip the call on
// the common no-op (the monotonic shared `observe_local_record` writes nothing when
// the stamp is not newer).
//
// ⚠ **This is the load-bearing half of the audit on every app.** Freshness
// compares the destination against what this client saw *with its own eyes*; a shell
// that renders the audit elements but never calls this ships a permanently-passing
// audit, and nothing about it looks broken. See `docs/goal/ui/backups.md`
// § Audit-alert surface ("each shell must feed it").
export function backupAuditObserve(actorIdHex: string, lastActivityMs: number): boolean {
  return wasm().backupAuditObserve(actorIdHex, lastActivityMs) as boolean;
}

/** Test-only: shift the audit's clock by `offsetSecs`, the `backup_audit_run_now`
 *  agent command's own half (the pass itself is the production `backupAuditRunPass`).
 *  Only *time* is fakeable — the destination connection, its custody reply, and this
 *  client's own observation high-water all stay real.
 *
 *  ⚠ Process-wide, and nothing auto-resets it: an offset left behind silently
 *  subtracts from the next audit test's elapsed time. Zero it at start and end.
 *
 *  The export exists only in the `wasm-core-test` chunk flavor (gated on
 *  `libs/fauna-wasm`'s `test-helpers` feature — testing.md § convention 15), so it
 *  is reached off the module record rather than the generated type, and THROWS on
 *  a production bundle instead of failing silently (convention 11). Same shape as
 *  `enableDnsFakeProviderForTest` above. */
export function backupAuditSetClockOffsetForTest(offsetSecs: number): void {
  const fn = (wasm() as unknown as Record<string, unknown>).backupAuditSetClockOffsetForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'backupAuditSetClockOffsetForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  (fn as (o: number) => void)(offsetSecs);
}

/** Test-only: move the Nests trust facet's RENDER clock (grant liveness and the
 *  auto-renew due decision; never the mint clock) — the wasm half of the
 *  `trust_facet_advance_clock` e2e command (`#lib/trust-clock-e2e`), so a lapse
 *  journey reaches `expiring soon` / `paused` without waiting out the real
 *  ~90-day window (testing.md § convention 14).
 *
 *  ⚠ Module-wide, and nothing auto-resets it: pass `0` once the lapse
 *  assertions are done.
 *
 *  Same two-flavor discipline as `backupAuditSetClockOffsetForTest` above: the
 *  export exists only in the `wasm-core-test` chunk, so it is reached off the
 *  module record and THROWS on a production bundle (convention 11). */
export function trustSetClockOffsetForTest(offsetSecs: number): void {
  const fn = (wasm() as unknown as Record<string, unknown>).trustSetClockOffsetForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'trustSetClockOffsetForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  (fn as (o: number) => void)(offsetSecs);
}

/** Test-only: hold (`true`) or release (`false`) the subscriptions author
 *  drain — the wasm half of the `subscriptions_hold_author_drain` /
 *  `subscriptions_release_author_drain` e2e commands (`#lib/subscriptions-e2e`),
 *  so a payment-backed subscribe request stands in the author's §2 requests
 *  while the test reads its paid badge (`monetization.md` § Pillar 3). The flag
 *  is shared Rust's, read by `subscriptionsDrainAutoApprovals` after its queue
 *  read.
 *
 *  Same two-flavor discipline as `trustSetClockOffsetForTest` above: the exports
 *  exist only in the `wasm-core-test` chunk, so they are reached off the module
 *  record and THROW on a production bundle (convention 11). */
export function subscriptionsSetAuthorDrainHeldForTest(held: boolean): void {
  const name = held ? 'subscriptionsHoldAuthorDrainForTest' : 'subscriptionsReleaseAuthorDrainForTest';
  const fn = (wasm() as unknown as Record<string, unknown>)[name];
  if (typeof fn !== 'function') {
    throw new Error(
      `${name} is absent: this SPA is running the PRODUCTION ` +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  (fn as () => void)();
}

/** Test-only: hold (`true`) or release (`false`) the Folders page's
 *  mail-custody reads — the wasm half of the `folders_hold_custody_reads` /
 *  `folders_release_custody_reads` e2e commands (`#lib/folders-custody-e2e`),
 *  so `folder-webdav-toggle` is read while that read is out (`ui/folders.md`
 *  § Errors & edge cases, *Own-tier and mail gates*). The gate is shared Rust's,
 *  parked in by `foldersCanServeWebdav`.
 *
 *  Same two-flavor discipline as `subscriptionsSetAuthorDrainHeldForTest`
 *  above: the export exists only in the `wasm-core-test` chunk, so it is
 *  reached off the module record and THROWS on a production bundle
 *  (convention 11). */
export function foldersSetCustodyReadsHeldForTest(held: boolean): void {
  const name = 'foldersSetCustodyReadsHeldForTest';
  const fn = (wasm() as unknown as Record<string, unknown>)[name];
  if (typeof fn !== 'function') {
    throw new Error(
      `${name} is absent: this SPA is running the PRODUCTION ` +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  (fn as (h: boolean) => void)(held);
}

/** Test-only: move the submission-token refresh's clock (the 7-day re-mint
 *  cadence and each re-minted token's `issued_at`; never the bearer clock) — the
 *  wasm half of the `mail_token_refresh_advance_clock` e2e command
 *  (`#lib/mail-token-refresh-e2e`, testing.md § convention 14).
 *
 *  ⚠ Module-wide, and nothing auto-resets it: pass `0` once the assertions are
 *  done. Same two-flavor discipline as `trustSetClockOffsetForTest` above. */
export function mailTokenRefreshSetClockOffsetForTest(offsetSecs: number): void {
  const fn = (wasm() as unknown as Record<string, unknown>).mailTokenRefreshSetClockOffsetForTest;
  if (typeof fn !== 'function') {
    throw new Error(
      'mailTokenRefreshSetClockOffsetForTest is absent: this SPA is running the PRODUCTION ' +
        'wasm flavor, which compiles the e2e seams out. Build with `just web-test`.',
    );
  }
  (fn as (o: number) => void)(offsetSecs);
}

/** The submission-token refresh's between-connects tick, in seconds — the shared
 *  `token_refresh::TOKEN_REFRESH_TICK_SECS`, never re-spelled here. */
export function tokenRefreshTickSecs(): number {
  return wasm().tokenRefreshTickSecs();
}

/** Which input widget a `feed-rule-type-select` row's `(value, required)` fields need —
 *  the JS shape of `fauna_client_feed::RuleInputKind`. `Toggle` reads `required` and
 *  ignores `value`; `TextAndNumber` (the label rules) takes both a category `value` and
 *  a 0–10 threshold count. */
export type RuleInputKind = 'Text' | 'Number' | 'Toggle' | 'TextAndNumber';

/** One create-feed rule-type option — the JS shape of `fauna_client_feed::RuleTypeOption`.
 *  `value` is the wire `FilterRule` variant name (never localized — ui.yaml pins it as the
 *  select's value); `label` is the picker's localized text. */
export interface RuleTypeOption {
  value: string;
  label: LocalizedText;
  input_kind: RuleInputKind;
}

// The create-feed rule-builder's shared catalog + label fns (over `fauna_client_feed`) —
// one source for the picker options, the added-rule summary chip, and the
// required/excluded toggle label, so web stops re-deriving a local rule-type map + a
// hand-rolled `ruleLabel` switch. See `docs/goal/ui/feed.md` § Where logic lives ->
// Feed rule-builder presentation.
export function ruleTypeOptions(): RuleTypeOption[] {
  return wasm().ruleTypeOptions() as RuleTypeOption[];
}

/** One built-in create-feed factor option — the JS shape of `fauna_client_feed::FactorOption`.
 *  `value` is the factor key (never localized — the select's value); `label` the picker text. */
export interface FactorOption {
  value: string;
  label: LocalizedText;
}

/** The built-in head of `feed-factor-select` (`engagement`, `trending`) — offered before
 *  the caller's labeler and trained-topic factors (`docs/goal/ui/feed.md` § Where logic
 *  lives → Feed factor-picker built-ins). */
export function builtinFactorOptions(): FactorOption[] {
  return wasm().builtinFactorOptions() as FactorOption[];
}

export function ruleSummaryLabel(ruleType: string, value: string, required: boolean): LocalizedText {
  return wasm().ruleSummaryLabel(ruleType, value, required) as LocalizedText;
}

export function ruleRequiredLabel(required: boolean): LocalizedText {
  return wasm().ruleRequiredLabel(required) as LocalizedText;
}

/** Whether the staged `(inputKind, value, threshold)` create-feed rule inputs are
 *  complete enough to enable `feed-add-rule-button` — apple's `FeedCreateForm
 *  .canAddRule`, lifted (`docs/goal/ui/feed.md` § Add-rule gating). `inputKind` is
 *  a `ruleTypeOptions()` row's own `input_kind` field, passed straight through. */
export function canAddRule(inputKind: RuleInputKind, value: string, threshold: string): boolean {
  return wasm().canAddRule(inputKind, value, threshold) as boolean;
}

/** Short display hex for a byte id (first 4 bytes → 8 lowercase hex) — the backup
 *  restore-source label. Twin of native's `hex_short`; pass a `Uint8Array` (web's
 *  wire `source_member_id` already arrives as one). */
export function hexShort(bytes: Uint8Array): string {
  return wasm().hexShort(bytes) as string;
}

/** Full display hex for a byte id (every byte → lowercase hex) — the
 *  actor/member-id fallback label shown when no handle is available. Twin of
 *  native's `hex_full`; pass a `Uint8Array` (web's wire actor id is `number[]`
 *  → normalize with `toBytes(...)` from `#lib/hex`). */
export function hexFull(bytes: Uint8Array): string {
  return wasm().hexFull(bytes) as string;
}

/** Lowercase-hex `blake3` of a blob's bytes — the content address the nest
 *  computes on ingest (shared `fauna_media::pipeline::bytes_content_hash_hex`).
 *  `uploadBlobMultipart` checks the nest's echoed hash against it. */
export function blobContentHashHex(bytes: Uint8Array): string {
  return wasm().blobContentHashHex(bytes) as string;
}

/** Canonical short display form for a long hex id — 12-char prefix + `…`; ids of
 *  12 or fewer chars pass through unchanged. Twin of native's `short_id`.
 *  See `docs/goal/behavior/value-formatting.md` § Short id. */
export function shortId(hex: string): string {
  return wasm().shortId(hex) as string;
}

/** Build the canonical signed `(ContactRequest, Post)` tuple for an outbound
 *  knock (contact request), ready for the `fauna.inbox.send` kind. Twin of
 *  native's `build_knock_payload` — the `"Knock"` wire sentinel lives in shared
 *  Rust, never as a per-app literal. Both ids are hex.
 *  See `docs/goal/architecture/api-layers.md` § Contacts & Knocks. */
export function buildKnockPayload(secretHex: string, toHex: string, nodeUrl: string): Uint8Array {
  return wasm().buildKnockPayload(secretHex, toHex, nodeUrl) as Uint8Array;
}

/** Head…tail elision of a long hex `nest_actor_id` for a box-recovery row label
 *  (first 8 chars + `…` + last 8; ids of 20 or fewer chars pass through). Twin of
 *  native's `short_nest_id` — distinct from `shortId`, which is a 12-char prefix
 *  with no tail. See `docs/goal/behavior/value-formatting.md` § Short nest id. */
export function shortNestId(id: string): string {
  return wasm().shortNestId(id) as string;
}

/** The account-switcher row title: the cached handle when present and non-empty,
 *  else the canonical `shortId` of the actor id. Twin of native's
 *  `account_display_label` — owns the empty-string-handle fallback web's
 *  `handle ?? actor_id.slice(0, 12)` had drifted from. Pass `null`/`undefined`
 *  for an absent handle. See `docs/goal/behavior/value-formatting.md`
 *  § Account display label. */
export function accountDisplayLabel(handle: string | null | undefined, actorId: string): string {
  return wasm().accountDisplayLabel(handle ?? undefined, actorId) as string;
}

/** The canonical `handle@domain` a principal is named by, or `null` when no
 *  handle was served (absent or empty). An absent or empty domain leaves the
 *  handle bare — a user of the viewer's own nest; a handle with a domain
 *  beside it is a foreign user the viewer's nest bound to that domain's key.
 *  Twin of `fauna_core::format::qualified_handle`; its result feeds
 *  `accountDisplayLabel` as the handle. See `value-formatting.md` § Account
 *  display label. */
export function qualifiedHandle(
  handle: string | null | undefined,
  domain: string | null | undefined,
): string | null {
  return (wasm().qualifiedHandle(handle ?? undefined, domain ?? undefined) as string | undefined) ?? null;
}

/** Whole-percent (half-up) display of a moderation classifier's confidence.
 *  Twin of native's `confidence_percent` — owns the `(per_mille + 5) / 10`
 *  rounding so web can't drift to `.toFixed(0)`/`Math.round(* 100)` truncation.
 *  Input is per-mille (0..=1000, the dag-cbor wire form); web's local classifier
 *  holds a float, so quantize with `Math.round(confidence * 1000)` at the call
 *  site. See `docs/goal/behavior/value-formatting.md` § Confidence percent. */
export function confidencePercent(perMille: number): number {
  return wasm().confidencePercent(perMille) as number;
}

/** A `{used_bytes, max_bytes}` usage pair reduced to a `0..=1` bar-fill fraction.
 *  Twin of native's `quota_fraction` — guards `max_bytes <= 0` (returns `0`, no
 *  divide-by-zero) and clamps to `1` when over-quota, closing a real `NaN`-width
 *  bug the hand-rolled `used / max` had on a zero-quota row. See
 *  `docs/goal/behavior/value-formatting.md` § Quota fraction. */
export function quotaFraction(usedBytes: number, maxBytes: number): number {
  return wasm().quotaFraction(usedBytes, maxBytes) as number;
}

/** Whole-percent (rounded) sibling of {@link quotaFraction}, for a bar-fill
 *  `width` percentage or a text label. Twin of native's `quota_percent`. */
export function quotaPercent(usedBytes: number, maxBytes: number): number {
  return wasm().quotaPercent(usedBytes, maxBytes) as number;
}

/** Total page count for a list paginated by (`pageSize`, `total` items),
 *  ceil-divided and floored to `1` (an empty list still shows `"1 / 1"`).
 *  Twin of native's `total_pages`. `admin/users/+page.svelte`. See
 *  `docs/goal/behavior/value-formatting.md` § Pagination. */
export function totalPages(total: number, pageSize: number): number {
  return wasm().totalPages(total, pageSize) as number;
}

/** 1-based current page number from a 0-based `offset`. Twin of native's
 *  `current_page`. See {@link totalPages}. */
export function currentPage(offset: number, pageSize: number): number {
  return wasm().currentPage(offset, pageSize) as number;
}

/** The offset one page forward, or `undefined` at the last page. Twin of
 *  native's `next_page_offset` — replaces the hand-rolled
 *  `offset + PAGE_SIZE >= total ? undefined : offset + PAGE_SIZE` guard in
 *  `admin/users/+page.svelte`. See {@link totalPages}. */
export function nextPageOffset(offset: number, total: number, pageSize: number): number | undefined {
  return wasm().nextPageOffset(offset, total, pageSize) ?? undefined;
}

/** The offset one page back, or `undefined` at page 1. Twin of native's
 *  `prev_page_offset`. See {@link nextPageOffset}. */
export function prevPageOffset(offset: number, pageSize: number): number | undefined {
  return wasm().prevPageOffset(offset, pageSize) ?? undefined;
}

/** The create-feed factor-weight editor's decimal multiplier (`"2.0"`) → the wire's
 *  signed per-mille `weight_permille`. Twin of native's `parse_weight_permille`.
 *  Replaces the hand-rolled `Math.round(Number.parseFloat(t) * 1000)`, which drifted
 *  from linux/windows on two axes: `parseFloat` is lenient (`"2abc"` → `2000`, vs the
 *  `1000` baseline fallback) and JS `Math.round` is half-**up** (`-0.0025` → `-2`, vs
 *  `-3` half-away-from-zero). A negative weight is a designed case — a strong-negative
 *  factor sinks an item. See `docs/goal/behavior/value-formatting.md` § Factor weight. */
export function parseWeightPermille(text: string): number {
  return wasm().parseWeightPermille(text) as number;
}

/** The inverse of {@link parseWeightPermille}: a wire `weight_permille` → the
 *  create-feed factor chip's display multiplier (`"{name} × {weight}"`). Rounds
 *  to 2 decimal places and strips trailing zeros, so a whole multiplier reads
 *  `"1"`, never `"1.00"`. Replaces the hand-rolled
 *  `(w / 1000).toFixed(2).replace(/\.?0+$/, '')`. Twin of native's
 *  `format_weight_permille`. See `docs/goal/behavior/value-formatting.md` §
 *  Factor weight. */
export function formatWeightPermille(weightPermille: number): string {
  return wasm().formatWeightPermille(weightPermille) as string;
}

/** Shared enforcement-action label for a moderation-queue row's `action`
 *  discriminant (`u8`). Twin of native's `obligation_action_label` — the
 *  rejected/quarantined/suppressed/rate-limited/logged/labeled/flagged →
 *  `LocalizedText` map, so no client hard-codes the action wording. Resolve with
 *  `resolveLocalized`. See `docs/goal/behavior/moderation.md` § Layout & flow (the
 *  optional enforcement-action column on a server obligation row). */
export function obligationActionLabel(action: number): LocalizedText {
  return wasm().obligationActionLabel(action) as LocalizedText;
}

/** One post-decrypt **local detection** — the client's own classification of a
 *  message body only it can read (`moderation.md` § State & data shape). The shared
 *  wire-aligned shape: per-mille confidence (`0..=1000`, the dag-cbor float ban) and
 *  a microsecond-epoch timestamp, matching `ObligationAction`, so the two queue
 *  sources merge and sort consistently. Produced by the Rust receive loop's classify
 *  hook and read back via `moderationLocalDetections()` — never hand-built in TS. */
export interface LocalDetection {
  content_id: string;
  content_type: string;
  category: string;
  confidence_per_mille: number;
  timestamp: number;
}

/** One row of the merged moderation queue. `action` is `null` on a local detection
 *  (the client classifies, it never *enforces* — the blank action column of
 *  `moderation.md` § Layout & flow) and the enforcement discriminant on a server
 *  row; `source` says which half it came from. */
export interface QueueRow {
  content_id: string;
  content_type: string;
  category: string;
  confidence_per_mille: number;
  action: number | null;
  timestamp: number;
  source: 'Server' | 'Local';
  /** The issuing nest's domain on a row another nest delivered; `null` on this
   *  nest's own decision and on a local detection. */
  issuer_nest: string | null;
  /** The row text's suffix naming that nest (`moderation.queue.issued_by`);
   *  `null` exactly when `issuer_nest` is. */
  issued_by: LocalizedText | null;
}

/** The moderation queue = the server's `fauna.moderation.actions` obligation rows
 *  **∪** the client's own post-decrypt local detections, deduped by `content_id`
 *  (server row wins — it carries the enforcement `action`) and newest-first.
 *  Twin of the native UniFFI `moderation_queue` façade over the one shared
 *  `fauna_client_moderation::merge_queue`, so the dedupe/sort rule cannot drift
 *  between web and the natives (priority #2). Pure — no nest hop.
 *  See `docs/goal/behavior/moderation.md` § Layout & flow. */
export function moderationQueue(server: ObligationAction[], local: LocalDetection[]): QueueRow[] {
  return wasm().moderationQueue(server, local) as QueueRow[];
}

/** The visible **legal-takedown tombstone** a client renders in place of a post's
 *  body once it has been taken down under a legal obligation (`moderation.md` §
 *  Categories & enforcement item 1 — "Removed under legal obligation
 *  ({reference})"). Twin of native's `legalTakedownTombstone` over the one shared
 *  `fauna_core::obligation::legal_takedown_tombstone` — no client hand-rolls the
 *  string. Resolve with `resolveLocalized`. Rendered by the quoted-post embed when
 *  `RenderBlock::QuotedPost.legal_takedown_ref` is set (feed manager surfaces it
 *  on the `fauna.posts.get` withheld-body reply). */
export function legalTakedownTombstone(reference: string): LocalizedText {
  return wasm().legalTakedownTombstone(reference) as LocalizedText;
}

/** `fauna_core::scoring::MutedKeywordLevel::of` — the level the muted-words
 *  level picker shows for a row's stored `weight`: `hide` iff the weight
 *  collapses (the full penalty), else `show-less`. The SPA never compares a
 *  weight itself (`content-moderation-and-ranking.md` § Composition). */
export function mutedKeywordLevel(weight: number): MutedKeywordLevel {
  return wasm().mutedKeywordLevel(weight) as MutedKeywordLevel;
}

// The personal form submits' answers (`docs/goal/ui/settings.md` § Errors &
// edge cases, *Personal form submits paint from their draft*): each submit is
// painted from its shared answer and its press asks it again (`#lib/form-gate`).

/** `muted-word-add-button`: `fauna_client_config::muted_word_add_possibility`
 *  — a term to mute, and no change still on its way. */
export function mutedWordAddPossibility(term: string, busy: boolean): Possibility {
  return wasm().mutedWordAddPossibility(term, busy) as Possibility;
}

/** `personalization-trained-factor-create-button` (create and save-name):
 *  `fauna_client_personalization::drafts::factor_name_possibility`. */
export function trainedFactorNamePossibility(name: string, busy: boolean): Possibility {
  return wasm().trainedFactorNamePossibility(name, busy) as Possibility;
}

/** `personalization-trained-factor-publish-button` on one row:
 *  `drafts::publish_open_possibility` — absent with no addressable model,
 *  blocked while the live feed manager is not up. */
export function trainedFactorPublishOpenPossibility(
  hasFactorKey: boolean,
  managerReady: boolean,
  busy: boolean,
): Possibility {
  return wasm().trainedFactorPublishOpenPossibility(hasFactorKey, managerReady, busy) as Possibility;
}

/** `personalization-trained-factor-publish-submit-button`:
 *  `drafts::publish_submit_possibility`. */
export function trainedFactorPublishSubmitPossibility(
  name: string,
  anyKept: boolean,
  busy: boolean,
): Possibility {
  return wasm().trainedFactorPublishSubmitPossibility(name, anyKept, busy) as Possibility;
}

/** `fauna_core::scoring::muted_keywords_collapse` — does a decrypted
 *  conversation `body` collapse behind the user's muted keywords (a
 *  case-insensitive substring match of a term muted at the full penalty; a
 *  softer weight only demotes in a ranked feed; `false` for an empty list)?
 *  Twin of native's `matches_muted_keywords`. The Conversations page calls this
 *  at render, post-decrypt, to collapse a bubble behind `dm-message-muted`
 *  (`moderation.md` § Muted keywords; `content-moderation-and-ranking.md`
 *  § Composition) — a hide/collapse, NOT a spam-queue flag. */
export function matchesMutedKeywords(body: string, mutedKeywords: MutedKeyword[]): boolean {
  return wasm().matchesMutedKeywords(body, mutedKeywords) as boolean;
}

/** `preference_surfaces::refused_as_not_ready` — is a preference page's
 *  load-failure text the first-listing gate's refusal (`common.needs_nest` /
 *  `common.needs_other_device`)? A load that otherwise degrades quietly shows
 *  the text on `error-message` when this holds (`account-client-lifecycle.md`
 *  § The first listing, clauses (4) and (5)). Twin of native's
 *  `refused_as_not_ready`. */
export function refusedAsNotReady(reason: string): boolean {
  return wasm().refusedAsNotReady(reason) as boolean;
}

/** The exact acknowledge phrase the immediate-delete modal requires the user to
 *  type — the protocol constant `IMMEDIATE_DELETE_ACK_TEXT` the nest checks
 *  byte-for-byte (NOT an i18n string: locale-independent). Twin of native's
 *  `immediate_delete_ack_text()`. Requires `ensureWasm()` first (sync). See
 *  `docs/goal/ui/backups.md` § User actions. */
export function immediateDeleteAckText(): string {
  return wasm().immediateDeleteAckText() as string;
}

/** The Backups immediate-delete friction-bar predicate (`backups.md`
 *  Architectural rule 4): true only when both the retyped snapshot id and the
 *  acknowledge phrase match exactly and no delete is already in flight.
 *  `targetId` `''` means no snapshot selected. Shared with windows/android/
 *  apple/linux so every app computes the identical boolean. */
export function immediateDeleteButtonEnabled(
  deleting: boolean,
  confirmId: string,
  targetId: string,
  acknowledgeTyped: string,
): boolean {
  return wasm().immediateDeleteButtonEnabled(
    deleting,
    confirmId,
    targetId,
    acknowledgeTyped,
  ) as boolean;
}

/** A `restore-snapshot-select` option's label: `"{kind} (#{id})"`, kind first
 *  so two same-day snapshots are told apart by what they hold. `messageKind`
 *  `null`/`undefined` (a folder snapshot) reads as an empty kind. Shared with
 *  linux/tui/android/apple/windows so every app renders identical text. */
export function snapshotRestoreOptionLabel(
  messageKind: string | null | undefined,
  id: number,
): string {
  return wasm().snapshotRestoreOptionLabel(messageKind ?? undefined, id) as string;
}

// Shared event-attendee row projection. `fauna_core::ical::attendee_display`
// (over wasm) derives the three `AttendeeRow` display strings — the CN→email
// fallback display name, the generated monogram initial, and the
// email-beneath visibility — the SAME projection the native apps call via
// UniFFI `attendeeDisplay`, so web stops hand-rolling `attendeeMonogram` and
// `att.name || att.email` (which drifted: web/apple/android showed the email
// twice when the CN *was* the email; windows showed `?` for an email-only
// attendee). `secondary_email` is `null` unless the name is a real, distinct CN.
// See `docs/goal/ui/events.md` § Attendee list presentation.
export interface AttendeeDisplay {
  display_name: string;
  monogram: string;
  secondary_email: string | null;
}

export function attendeeDisplay(name: string, email: string): AttendeeDisplay {
  return wasm().attendeeDisplay(name, email) as AttendeeDisplay;
}

// Shared attendee RSVP status→label map. `fauna_core::ical::rsvp_status_label`
// (over wasm) owns the canonical `going`/`interested`/`tentative`/`declined`/
// `waitlisted`/`invited` → `events.rsvp.*` map (unknown → capitalized verbatim) the
// native apps consume via UniFFI — so web stops hand-rolling its own
// `capitalizeStatus` (which bypassed i18n). `status` is the verbatim projected
// status string the attendee roster already carries. Returns a `LocalizedText` the
// SPA resolves via `resolveLocalized`; the trailing color stays a web-local map.
// See `docs/goal/ui/events.md` § Attendee list presentation.
export function rsvpStatusLabel(status: string): LocalizedText {
  return wasm().rsvpStatusLabel(status) as LocalizedText;
}

// Shared reminder preset→label map. `fauna_core::ical::reminder_label` (over
// wasm) owns the canonical `PT15M`/`PT1H`/`P1D` → `events.reminder.*` map (a
// non-preset offset falls back to the raw value rendered verbatim) the native
// apps consume, so web stops hand-rolling its own `REMINDER_PRESETS` label
// strings + `reminderLabel`. Returns a `LocalizedText` the SPA resolves via
// `resolveLocalized`. See `docs/goal/ui/events.md` § Reminders.
export function reminderLabel(offset: string): LocalizedText {
  return wasm().reminderLabel(offset) as LocalizedText;
}

/** One reminder preset option — the JS shape of `fauna_core::ical::reminder_presets`.
 *  `value` is the ISO-8601 offset the `<select>` writes (the cross-app
 *  `select(id, "PT1H")` contract — never localized); `label` is the picker's
 *  localized text, resolved the same way as `reminderLabel`. */
export interface ReminderPresetOption {
  value: string;
  label: LocalizedText;
}

// `fauna_core::ical::reminder_presets` → the canonical `PT15M`/`PT1H`/`P1D`
// reminder preset catalog in picker order, so web stops hand-rolling its own
// `REMINDER_PRESETS` value array. See `docs/goal/ui/events.md` § Reminders.
export function reminderPresets(): ReminderPresetOption[] {
  return wasm().reminderPresets() as ReminderPresetOption[];
}

// Shared contact relationship status→label map. `fauna_core::format::contact_status_label`
// (over wasm) owns the canonical `pending`/`accepted`/`confirmed`/`blocked` →
// `common.*` map (unknown → capitalized verbatim) the native apps consume via
// UniFFI — so web stops rendering the raw lowercase `contact.status` string. `status`
// is the verbatim status the contact row already carries. Returns a `LocalizedText`
// the SPA resolves via `resolveLocalized`; the status icon/color stays a web-local
// render. See `docs/goal/ui/contacts.md` § Where logic lives → Status badge text.
export function contactStatusLabel(status: string): LocalizedText {
  return wasm().contactStatusLabel(status) as LocalizedText;
}

// The roster's status groups in paint order for the statuses its contacts carry
// (one entry per contact) — `fauna_core::format::contact_roster_group_order` owns
// the confirmed → accepted → pending → blocked order, placing any other status
// after it so no contact drops out of the roster. See `docs/goal/ui/contacts.md`
// § Where logic lives → Roster status grouping.
export function contactRosterGroupOrder(statuses: string[]): string[] {
  return wasm().contactRosterGroupOrder(statuses) as string[];
}

// Shared Nostr Connect (bunker) roster-row label decisions
// (`fauna_core::format::{bunker_app_label,bunker_last_used_label}` over wasm) —
// a `nostr-bunker-app-item` row's primary label (own label verbatim, else a
// status-derived placeholder) and last-used sub-label (never used, or the
// caller's own already-formatted time). See nostr.md § The nest as the
// user's NIP-46 signer.
export function bunkerAppLabel(label: string, status: string): LocalizedText {
  return wasm().bunkerAppLabel(label, status) as LocalizedText;
}

export function bunkerLastUsedLabel(formattedTime: string | undefined): LocalizedText {
  return wasm().bunkerLastUsedLabel(formattedTime) as LocalizedText;
}

// The §4 provider-status and §5 claim-status label decisions MOVED to
// `#lib/payments` — see `wasmCoreModule` above.

// Shared task-delegation runner/option label decision
// (`fauna_core::delegation::{runner_label,option_label}` over wasm), resolved
// through `#lib/task-delegation`'s `runnerText`/`pinOptionLabel` (participants.md
// § Task delegation). `labels` crosses as a plain object — `from_js`'s HashMap
// deserialize walks object entries, not a JS `Map`.
export function taskDelegationRunnerLabelRaw(
  runner: RunnerStatus,
  labels: Map<string, string>,
): LocalizedText {
  return wasm().taskDelegationRunnerLabel(runner, Object.fromEntries(labels)) as LocalizedText;
}

export function taskDelegationOptionLabelRaw(
  option: PinOption,
  labels: Map<string, string>,
): LocalizedText {
  return wasm().taskDelegationOptionLabel(option, Object.fromEntries(labels)) as LocalizedText;
}

export function taskDelegationOptionKeyRaw(option: PinOption): string {
  return wasm().taskDelegationOptionKey(option) as string;
}

// Shared conversation thread label display. `fauna_core::format::thread_label_display`
// (over wasm) owns the empty-label fallback: a blank/whitespace-only label resolves to
// the canonical `conversations.detail.no_subject` key (`(no subject)`), a non-empty
// label rides verbatim — so web stops rendering an empty `thread.label`/`detail.label`
// as blank (a latent bug) and shares the native apps' fallback via UniFFI. Returns a
// `LocalizedText` the SPA resolves via `resolveLocalized`; the raw label stays the
// filter/sort/rename value. See `docs/goal/ui/conversations.md` § Where logic lives.
export function threadLabelDisplay(label: string): LocalizedText {
  return wasm().threadLabelDisplay(label) as LocalizedText;
}

/** One picker option for the `unknown_sender_mail` / `feed_sources`
 *  reach-policy knobs — the JS shape of
 *  `fauna_core::format::{unknown_sender_options,feed_sources_options}`.
 *  `value` is the wire value the knob is ultimately saved as; `label` is the
 *  picker's localized text. */
export interface ReachPolicyOption {
  value: string;
  label: LocalizedText;
}

// Shared `unknown_sender_mail` / `feed_sources` reach-policy catalogs
// (`fauna_core::format::{unknown_sender_options,feed_sources_options,
// unknown_sender_label,feed_sources_label,reach_policy_summary}` over wasm) —
// the single source of the picker option *set*, their fail-closed label
// resolution, and the four-line read-only policy summary, also consumed by
// windows/macos/ios/android over UniFFI. See
// `docs/goal/behavior/family-safety.md` § Where logic lives.
export function unknownSenderOptions(): ReachPolicyOption[] {
  return wasm().unknownSenderOptions() as ReachPolicyOption[];
}

// See [unknownSenderOptions].
export function feedSourcesOptions(): ReachPolicyOption[] {
  return wasm().feedSourcesOptions() as ReachPolicyOption[];
}

// One bridge-settings boolean toggle, as [nostrContentToggleOptions] hands it
// over.
export interface BridgeToggleOption {
  // The `fauna.bridges.set_settings` key, and the key the current value is read
  // back under.
  key: string;
  // The `ui.yaml` element id the toggle carries (`data-testid`).
  ui_id: string;
  // What the toggle shows when the bridge reports no value for [key] — the
  // nest's own default. Spelled `default_on`, not `default`, because `default`
  // is a keyword in C# and Swift and this field name is shared with those apps.
  default_on: boolean;
  // The row's title.
  label: LocalizedText;
  // The row's explanatory second line, where the vocabulary has one.
  subtitle: LocalizedText | null;
}

// The shared Nostr content-toggle catalog
// (`fauna_client_bridges::nostr_content_toggle_options` over wasm) — the single
// source of the five flags' element ids, wire keys, defaults and labels, in
// render order. `nostr.md` § Where logic lives. Before this, this component
// spelled the same five keys three times over (read, write, label render).
// Mirrors [roleAddressOptions].
export function nostrContentToggleOptions(): BridgeToggleOption[] {
  return wasm().nostrContentToggleOptions() as BridgeToggleOption[];
}

// One rung of the Bluesky integration-depth ladder, as
// [atprotoDepthLevelOptions] hands it over.
export interface DepthLevelOption {
  // The level's wire spelling — what the snapshot reports and what
  // `select_level` takes.
  level: string;
  // The `ui.yaml` element id this rung carries (`data-testid`).
  ui_id: string;
  title: LocalizedText;
  description: LocalizedText;
  // Whether entering this rung is subject to the hosted gate. Replaces the
  // per-app `level.startsWith('hosted')` sniff.
  hosted: boolean;
}

// The shared Bluesky depth-rung catalog
// (`fauna_atproto_settings_machine::depth_level_options` over wasm) — the
// single source of the four rungs, their order, ids and copy.
// `atproto.md` § Where logic lives already named the machine the owner of
// "level logic … all of it"; every app carried its own copy until this door.
// Mirrors [roleAddressOptions].
export function atprotoDepthLevelOptions(): DepthLevelOption[] {
  return wasm().atprotoDepthLevelOptions() as DepthLevelOption[];
}

// One overridable RFC 2142 role address, as [roleAddressOptions] hands it over.
export interface RoleAddressOption {
  // The `role_address_overrides` storage key — also the reserved local-part,
  // the `<key>@` caption, and the `admin-dns-domain-role-address-<key>-select`
  // element-id suffix.
  key: string;
  // The tag the `SetRoleAddress` action carries and
  // `role_address_overrides[].role` is matched against.
  kind: string;
}

// The shared overridable-role catalog
// (`fauna_client_mail_settings::local_domains::role_address_options` over wasm)
// — the single source of the four roles, their render order, their storage keys
// and their action tags. linux and tui reach the same table by calling
// `RoleAddressKind::as_storage_key` directly. `mail-multidomain.md`
// § Per-domain role-address routing. Mirrors [unknownSenderOptions].
export function roleAddressOptions(): RoleAddressOption[] {
  return wasm().roleAddressOptions() as RoleAddressOption[];
}

// Whether a `LocalDomainAction` (the JSON the local-domain machine's `dispatch`
// takes) moves the DNS record matrix, so the `admin-dns` page runs the DNS
// machine's `recheckMatrix` before its next render
// (`fauna_client_mail_settings::local_domains::local_domain_action_moves_record_matrix`;
// `mail-multidomain.md` § Wizard steps, step 8).
export function localDomainActionMovesRecordMatrix(action: unknown): boolean {
  return wasm().localDomainActionMovesRecordMatrix(action) as boolean;
}

// One `admin-dns-domain-dmarc-policy-select` option, as [dmarcPolicyOptions]
// hands it over.
export interface DmarcPolicyOption {
  // The RFC 7489 tag (`reject` / `quarantine` / `none`) — the `<option value>`.
  value: string;
  label: LocalizedText;
  // The policy the tag names, as serde spells it (`Reject` / `Quarantine` /
  // `Monitor`): what `UpdateConfig.dmarc_policy` carries and
  // `LocalDomainView.dmarc_policy` is compared against. `none` is not a variant
  // name, so never derive this from `value`.
  policy: string;
}

// The shared per-domain DMARC policy catalog
// (`fauna_client_mail_settings::local_domains::dmarc_policy_options` over wasm)
// — the single source of the three options and their paint order.
// `dmarc-reporting.md` § Multi-domain deployments. Mirrors [roleAddressOptions].
export function dmarcPolicyOptions(): DmarcPolicyOption[] {
  return wasm().dmarcPolicyOptions() as DmarcPolicyOption[];
}

// The remove-confirm dialog's title
// (`fauna_client_mail_settings::local_domains::remove_confirm_title` over wasm),
// a `LocalizedText` the page resolves with `resolveLocalized`.
export function removeConfirmTitle(domain: string): LocalizedText {
  return wasm().removeConfirmTitle(domain) as LocalizedText;
}

// The remove-confirm dialog's ratified body, beside [removeConfirmTitle]
// (`fauna_client_mail_settings::local_domains::remove_confirm_body` over wasm).
export function removeConfirmBody(domain: string): LocalizedText {
  return wasm().removeConfirmBody(domain) as LocalizedText;
}

// ── admin-dns `Possibility` faces (`docs/goal/ui/README.md` § Offer only what
// is possible; the ruling is `dns-management.md` § Errors & edge cases) ──────
// Each forwards one shared answer (`fauna_client_dns::affordances`,
// `fauna_client_mail_settings::domain_forms`) over the snapshot JSON the page
// already holds (`null` until that read resolved), so the page paints and
// refuses from the same answer tui and the native apps read — never a
// TypeScript re-derivation.

/** `admin-dns-domain-mode` on `domain`, switching to `managed`. */
export function dnsSetModePossibility(dns: unknown, domain: string, managed: boolean): Possibility {
  return wasm().dnsSetModePossibility(dns, domain, managed) as Possibility;
}

/** `admin-dns-manage-all-toggle`, switching to `managed`, over the DNS read
 *  and the active domain names (`null` = that read has not resolved). */
export function dnsManageAllPossibility(
  dns: unknown,
  activeDomains: string[] | null,
  managed: boolean,
): Possibility {
  return wasm().dnsManageAllPossibility(dns, activeDomains, managed) as Possibility;
}

/** `admin-dns-add-credential-submit-button`: a provider picked and what has
 *  been typed into each of its DNS fields. */
export function dnsCredentialDraftPossibility(providerPicked: boolean, values: string[]): Possibility {
  return wasm().dnsCredentialDraftPossibility(providerPicked, values) as Possibility;
}

/** `admin-dns-cert-issue-button` on `domain`, over the snapshot's `pending_cert`. */
export function dnsCertIssuePossibility(pendingCert: unknown, domain: string): Possibility {
  return wasm().dnsCertIssuePossibility(pendingCert, domain) as Possibility;
}

/** `admin-dns-cert-delegate-button`: blocked until a held credential covers
 *  a zone to delegate to. */
export function dnsDelegatePossibility(credentialZones: string[]): Possibility {
  return wasm().dnsDelegatePossibility(credentialZones) as Possibility;
}

/** `admin-dns-cert-delegate-submit-button`: the shared
 *  `delegate_submit_possibility` — blocked until the picked zone is one a
 *  held credential covers. */
export function dnsDelegateSubmitPossibility(credentialZones: string[], targetZone: string): Possibility {
  return wasm().dnsDelegateSubmitPossibility(credentialZones, targetZone) as Possibility;
}

/** `admin-dns-add-domain-submit-button`. */
export function localDomainAddPossibility(domains: unknown, draft: string): Possibility {
  return wasm().localDomainAddPossibility(domains, draft) as Possibility;
}

/** `admin-dns-domain-remove-button` on one `active` row. */
export function localDomainRemovePossibility(row: unknown): Possibility {
  return wasm().localDomainRemovePossibility(row) as Possibility;
}

/** `admin-dns-domain-rename-button` (the primary row). */
export function localDomainRenamePossibility(domains: unknown): Possibility {
  return wasm().localDomainRenamePossibility(domains) as Possibility;
}

/** `admin-dns-domain-promote-button` (a non-primary row). */
export function localDomainPromotePossibility(domains: unknown): Possibility {
  return wasm().localDomainPromotePossibility(domains) as Possibility;
}

/** `admin-dns-rename-submit-button`. */
export function localDomainRenameDraftPossibility(
  domains: unknown,
  target: string,
  graceDays: string,
): Possibility {
  return wasm().localDomainRenameDraftPossibility(domains, target, graceDays) as Possibility;
}

/** `admin-dns-rename-extend-button`. */
export function localDomainExtendDraftPossibility(days: string): Possibility {
  return wasm().localDomainExtendDraftPossibility(days) as Possibility;
}

// The mail, calendar and aliases forms' draft-validity answers (`admin.md`
// § Errors & edge cases → *A form's submit is live only for a draft the nest
// would accept*; `fauna_client_mail_settings`), folded after the page's read
// gate, painted with `formGate` and asked again at the press.

/** A mail group's save: every `u32` draft (`counts`), `u64` draft
 *  (`countsU64`) and one-number-per-line list (`lists`) of the group parses —
 *  a blank or malformed number is refused, never sent as the stored value. */
export function mailKnobsDraftPossibility(
  counts: string[],
  countsU64: string[],
  lists: string[],
): Possibility {
  return wasm().mailKnobsDraftPossibility(counts, countsU64, lists) as Possibility;
}

/** `admin-mail-microsoft-save-button`: the client id and tenant drafts. */
export function mailMicrosoftDraftPossibility(clientId: string, tenant: string): Possibility {
  return wasm().mailMicrosoftDraftPossibility(clientId, tenant) as Possibility;
}

/** The CalDAV port save: the port draft (1..65535). */
export function caldavPortDraftPossibility(draft: string): Possibility {
  return wasm().caldavPortDraftPossibility(draft) as Possibility;
}

/** The aliases page's forwarder add: domain picked, local part and
 *  destination typed. */
export function forwarderCreateDraftPossibility(
  domain: string,
  pattern: string,
  target: string,
): Possibility {
  return wasm().forwarderCreateDraftPossibility(domain, pattern, target) as Possibility;
}

/** The day count a grace or extend draft names; `null` for a blank draft (the
 *  nest's default). Ask the draft's answer first: an invalid draft is refused
 *  there, never silently defaulted here. */
export function localDomainRenameDays(draft: string): number | null {
  return (wasm().localDomainRenameDays(draft) as number | undefined) ?? null;
}

// The shared DMARC-report window picker (`fauna_client_mail_settings::
// dmarc_report_window_options` over wasm) — the day counts in paint order
// (7 default / 30 / 90). `dmarc-reporting.md` § Admin pane summary surface.
export function dmarcReportWindowOptions(): number[] {
  return wasm().dmarcReportWindowOptions() as number[];
}

// How often an open `admin-dns` page runs the shared machine's
// `backgroundRecheck` (`fauna_client_dns::record_recheck_secs` over wasm) —
// the shared cadence; the page owns only the timer.
export function recordRecheckSecs(): number {
  return wasm().recordRecheckSecs();
}

// The certificate auto-renew tick's cadence (`fauna_client_dns::auto_renew_poll_secs`
// over wasm, six hours) — shared policy; `#lib/cert-auto-renew` owns only the timer.
export function autoRenewPollSecs(): number {
  return wasm().autoRenewPollSecs() as number;
}

// The shared `fcrdns_mode` picker catalog
// (`fauna_client_mail_settings::admin_policy::fcrdns_mode_options` over wasm) —
// the single source of the three values and their render order. tui and linux
// reach the same table via `FcrdnsMode::ORDER`, and the Go MTA's
// `ParseFCrDNSMode` is pinned against the same tokens (the wire value is a
// policy the bridge switches on, not just a picker's value —
// `mail-policy-config.md` § Inbound hardening). Mirrors [unknownSenderOptions].
export function fcrdnsModeOptions(): ReachPolicyOption[] {
  return wasm().fcrdnsModeOptions() as ReachPolicyOption[];
}

// The shared IMAP `delete_nonempty` picker catalog — the same page's other
// raw-value picker. See [fcrdnsModeOptions].
export function imapDeleteNonemptyOptions(): ReachPolicyOption[] {
  return wasm().imapDeleteNonemptyOptions() as ReachPolicyOption[];
}

// The shared DMARC `fo=` picker catalog (`dmarcForensicModeOptions` over wasm):
// the four RFC 7489 tags in render order, the value `DmarcPolicyView.fo_mode`
// holds. See [fcrdnsModeOptions].
export function dmarcForensicModeOptions(): ReachPolicyOption[] {
  return wasm().dmarcForensicModeOptions() as ReachPolicyOption[];
}

// The two receiver-side sender dashboards (`senderDashboardLinks` over wasm):
// `gmail` / `outlook` index key, hard-coded URL and label i18n key, in display
// order — the shared `SENDER_DASHBOARD_LINKS`, so no URL is spelled here.
export interface SenderDashboardLink {
  key: string;
  url: string;
  label_key: string;
}
export function senderDashboardLinks(): SenderDashboardLink[] {
  return wasm().senderDashboardLinks() as SenderDashboardLink[];
}

// Whether a forensic-report retention of `days` earns the page's PII warning
// (`dmarcForensicRetentionWarns` over wasm) — the threshold lives in shared
// Rust, never restated here.
export function dmarcForensicRetentionWarns(days: number): boolean {
  return wasm().dmarcForensicRetentionWarns(days) as boolean;
}

// The localized label for a stored `unknown_sender_mail` wire value, failing
// closed to `hold` for anything unrecognized — never the permissive `allow`.
export function unknownSenderLabelRaw(value: string): LocalizedText {
  return wasm().unknownSenderLabel(value) as LocalizedText;
}

// The localized label for a stored `feed_sources` wire value, failing closed
// to `block`.
export function feedSourcesLabelRaw(value: string): LocalizedText {
  return wasm().feedSourcesLabel(value) as LocalizedText;
}

// `unknown_peer_dm` (family-safety.md § The bridge-DM gate) — same shape as
// [unknownSenderOptions]/[feedSourcesOptions].
export function unknownPeerDmOptions(): ReachPolicyOption[] {
  return wasm().unknownPeerDmOptions() as ReachPolicyOption[];
}

// The localized label for a stored `unknown_peer_dm` wire value, failing
// closed to `hold` — never the permissive `allow`.
export function unknownPeerDmLabelRaw(value: string): LocalizedText {
  return wasm().unknownPeerDmLabel(value) as LocalizedText;
}

/** One rendered line of the read-only `family-policy-summary` — the JS shape
 *  of `fauna_core::format::PolicySummaryLine`. */
export interface PolicySummaryLine {
  label: LocalizedText;
  value: LocalizedText;
  /** The guardian rule's reason as `{ lang → text }` (the `default` entry is
   *  always present), set only on the line a rule of the guardian's document
   *  makes — shown verbatim beside the line (`nest-rules.md` § The shared rule
   *  editor → *The reason is the member's to read*). Absent on every other line. */
  reason?: Record<string, string> | null;
}

/** A summary line's reason in `lang`, falling back to the required `default`
 *  entry — `PolicySummaryLine::reason_text`'s pick over the wire record. `null`
 *  when the line carries none, or an empty one. */
export function policySummaryReasonText(line: PolicySummaryLine, lang: string): string | null {
  const reason = line.reason;
  if (!reason) return null;
  const text = reason[lang] ?? reason['default'];
  return text ? text : null;
}

// The four-line read-only reach-policy summary the supervised side sees, in
// the ratified display order. Both string knobs fail closed via
// [unknownSenderLabelRaw] / [feedSourcesLabelRaw].
export function reachPolicySummaryRaw(
  contactApproval: boolean,
  unknownSenderMail: string,
  federationContact: boolean,
  feedSources: string,
): PolicySummaryLine[] {
  return wasm().reachPolicySummary(
    contactApproval,
    unknownSenderMail,
    federationContact,
    feedSources,
  ) as PolicySummaryLine[];
}

// The full read-only ward policy summary — the four reach-knob lines PLUS one
// line per guardian content category a rule acts on and, when on, the Notify line
// (`ReachPolicy::summary_lines()` over wasm). Pass the whole wire `ReachPolicy`
// object off `familyStatus()`. Superset of [reachPolicySummaryRaw], which showed
// only the four v1 knobs — `family-safety.md` § Content policy (ward transparency).
export function reachPolicySummaryFull(policy: unknown): PolicySummaryLine[] {
  return wasm().reachPolicySummaryFull(policy) as PolicySummaryLine[];
}

/** A content label riding a post/message (`ContentLabelEntry`) — `category` and
 *  per-mille `confidence`, the reduced shape web holds. */
export interface ContentLabelEntry {
  category: string;
  confidence_per_mille: number;
}

/** A guardian content policy — the guardian's rule document only
 *  (`fauna_core::obligation::ContentPolicy`). */
export interface ContentPolicyValue {
  /** The guardian's rule document (`ContentPolicy.document`, an object on the
   *  wasm face; `nest-rules.md` § The shared rule editor (b)); absent on a
   *  policy with no rules. Opaque here: the editor and the engine read it. */
  document?: unknown;
}

/** What a render path should do with an item after composing the viewer's own
 *  thresholds with any guardian floor (`fauna_core::obligation::RenderVerdict`). */
export type ContentRenderVerdict = 'show' | 'badge' | 'collapse' | 'block';

// The client render verdict for a piece of content — the web twin of linux
// `content_policy::verdict_for` (`family-safety.md` § Content policy). Composes,
// strictest-wins, the viewer's OWN spam/phishing thresholds (→ collapse) with,
// when supervised, the guardian's rule document (collapse/block), entirely
// in shared Rust. `contentPolicy` is the object off `familyStatus()` (or
// null/undefined for an unsupervised viewer); the own thresholds are per-mille
// (`Math.round(prefs.threshold * 1000)`, undefined until preferences load).
export function contentRenderVerdict(
  labels: ContentLabelEntry[],
  contentPolicy: ContentPolicyValue | null | undefined,
  ownSpamPermille?: number,
  ownPhishingPermille?: number,
): ContentRenderVerdict {
  return wasm().contentRenderVerdict(
    labels,
    contentPolicy ?? null,
    ownSpamPermille,
    ownPhishingPermille,
  ) as ContentRenderVerdict;
}

/** The placeholder a region verdict paints in place of the item
 *  (`fauna_client_region::RegionPlaceholder`): the verb, the region, its
 *  authority's registry name and the authority's reason, verbatim. */
export interface RegionPlaceholder {
  verb: 'block' | 'collapse';
  region: string;
  authorityName: string;
  reason: string;
}

/** The placeholder a NEST verdict paints in place of the item
 *  (`nest-rules.md` § The nest source in the engine): the verb, the nest's
 *  domain and the admin's reason, verbatim — the region placeholder's twin. */
export interface NestPlaceholder {
  verb: 'block' | 'collapse';
  domain: string;
  reason: string;
}

/** Either source's placeholder; a nest's carries `domain`, a region's `region`. */
export type ItemPlaceholder = RegionPlaceholder | NestPlaceholder;

/** What the guardian's policy paints beside the family-policy frame
 *  (`nest-rules.md` § The shared rule editor → *The reason is the member's to
 *  read*): the verb, and the guardian rule's reason verbatim in the app's
 *  language — `null` when a floor drove the verdict. The frame stays the app's. */
export interface GuardianPlaceholder {
  verb: 'block' | 'collapse';
  reason: string | null;
}

/** One item's render decision with the region and the nest composed in: the
 *  verdict, and the placeholder when the region or the nest drove it (`null`
 *  otherwise). */
export interface ContentRender {
  verdict: ContentRenderVerdict;
  placeholder: ItemPlaceholder | null;
  /** Set when the guardian's policy drove a `block`/`collapse`; `reason` is the
   *  guardian rule's, verbatim, or `null` for a floor. Absent before the region
   *  plane opens (no document composes then). */
  guardianPlaceholder?: GuardianPlaceholder | null;
  /** `block` because the viewer reported the item or its author
   *  (`moderation.md` § Corollary — block also hides): the surface paints
   *  "You reported this" in place of the body. */
  reported?: boolean;
}

/** `contentRenderForItem` — the render decision for one identified item
 *  honouring the viewer's own reports (`hiddenContent` is `loadHiddenContent`).
 *  Region policies are composed separately by the region plane; pass none. */
export function contentRenderForItem(
  hiddenContent: string[],
  itemId: string,
  authorId: string | null,
  labels: ContentLabelEntry[],
  contentPolicy: ContentPolicyValue | null | undefined,
  ownSpamPermille?: number,
  ownPhishingPermille?: number,
): { verdict: ContentRenderVerdict; reported: boolean } {
  return wasm().contentRenderForItem(
    hiddenContent,
    itemId,
    authorId ?? undefined,
    labels,
    contentPolicy ?? null,
    ownSpamPermille,
    ownPhishingPermille,
    [],
  ) as { verdict: ContentRenderVerdict; reported: boolean };
}

/** The show-again control on a reported placeholder (`moderation.md`
 *  § Corollary — the reporter's hide is theirs to undo): the hidden ids one
 *  press of `content-policy-show-again-button` removes and the button's label,
 *  naming the scope. */
export interface ShowAgain {
  ids: string[];
  label: LocalizedText;
}

/** `reportedShowAgain` — the shared `obligation::show_again_for_item`: `null`
 *  when no hidden id matched the item (the placeholder is not the viewer's own
 *  report, so there is nothing of theirs to undo). */
export function reportedShowAgain(
  hiddenContent: string[],
  itemId: string,
  authorId: string | null,
): ShowAgain | null {
  return (wasm().reportedShowAgain(hiddenContent, itemId, authorId ?? undefined) as ShowAgain | null) ?? null;
}

/** The settings region surface's read (`RegionPlane::view`); times are unix
 *  seconds. */
export interface RegionView {
  declared: { code: string; source: string; sourceLabelKey: string } | null;
  policies: {
    region: string;
    authorityName: string;
    sequence: number;
    issuedAt: number;
    state: 'applied' | 'inert' | 'malformed';
    inertVersion: number | null;
  }[];
  lastCheckedAt: number | null;
  stale: boolean;
}

/** The scorer input an item hands the region plane (its bundled scorers run
 *  over the item's own text, tags and media flag). */
export interface RegionItem {
  contentIdHex?: string | null;
  authorHex?: string | null;
  /** The key the viewer's own reports are matched on, when it is not the
   *  region's content id: a conversation message is reported by its plane
   *  record digest, not its `message_id` (`moderation.md` § App surface). */
  reportIdHex?: string | null;
  /** The author a report of this item hides, when the region's `authorHex`
   *  is deliberately null (a conversation message: the sender's actor id). */
  reportAuthorHex?: string | null;
  text: string;
  hashtags: string[];
  hasMedia: boolean;
}

/** The device's region plane — `WasmRegionPlane` (`libs/fauna-wasm/src/region.rs`,
 *  the web twin of the native `FfiRegionPlane`). */
export interface RegionPlaneHandle {
  refresh(client: WsRpcClient): Promise<Uint8Array | null>;
  refreshDue(): boolean;
  clearSession(): void;
  render(
    labels: ContentLabelEntry[],
    contentPolicy: ContentPolicyValue | null,
    ownSpamPermille: number | undefined,
    ownPhishingPermille: number | undefined,
    contentIdHex: string | null | undefined,
    authorHex: string | null | undefined,
    text: string,
    hashtags: string[],
    hasMedia: boolean,
    lang: string,
  ): ContentRender;
  /** `render` with the nest source composed in — the one call for an item read
   *  through the nest `nestId` names (`WasmRegionPlane.renderWithNest`). */
  renderWithNest(
    book: NestRulesBookHandle,
    nestId: string,
    labels: ContentLabelEntry[],
    contentPolicy: ContentPolicyValue | null,
    ownSpamPermille: number | undefined,
    ownPhishingPermille: number | undefined,
    contentIdHex: string | null | undefined,
    authorHex: string | null | undefined,
    text: string,
    hashtags: string[],
    hasMedia: boolean,
    lang: string,
  ): ContentRender & { nestPlaceholder: NestPlaceholder | null };
  view(): RegionView;
}

/** Open the region plane over the leaf (`navigator.language`, parsed in shared
 *  Rust) and the device record last persisted (`null` when none) — loaded
 *  ahead of the first fetch (`region-blocking.md` § How an app obtains its
 *  region's policy). */
export function openRegionPlane(languageTag: string | null, record: Uint8Array | null): RegionPlaneHandle {
  return new (wasm().WasmRegionPlane)(languageTag, record) as unknown as RegionPlaneHandle;
}

// ── The shared rule editor (`rule-editor-*`) and the nest-rules book ──────
//
// `WasmRuleEditor` (`libs/fauna-wasm/src/rule_editor.rs`) is the web twin of
// the UniFFI `FfiRuleEditor`: the working document, the kinds, the level scale,
// every label and defect sentence are shared Rust (`fauna_client_policy`); the
// SPA paints `view()` and forwards the edits (`nest-rules.md` § The shared
// rule editor). The interfaces mirror `fauna_client_policy::view`'s serde shapes.

export type RuleKind = 'category' | 'keywords' | 'labeler' | 'prompt' | 'list';
export type RuleVerdict = 'block' | 'collapse';

export interface RuleRow {
  number: number;
  kind: RuleKind;
  kind_label: LocalizedText;
  read_only: boolean;
  category: string | null;
  keywords: string | null;
  labeler: string | null;
  prompt: string | null;
  verdict: RuleVerdict;
  level_index: number | null;
  reasons: { lang: string; text: string }[];
  reason_code: string;
  inert: LocalizedText | null;
}

export interface RuleEditorView {
  rows: RuleRow[];
  kinds: { kind: RuleKind; label: LocalizedText }[];
  categories: { category: string; label: LocalizedText }[];
  labelers: { name: string }[];
  verdicts: { verdict: RuleVerdict; label: LocalizedText }[];
  levels: { label: LocalizedText; permille: number }[];
  defects: LocalizedText[];
  editable: boolean;
  can_save: boolean;
  reason_default_key: string;
}

/** One option of the labeler picker (`RuleEditor::labeler_choices`). */
export interface LabelerChoice {
  name: string;
  /** `null` for a labeler the document bundles; the hex id of a subscribed one. */
  labeler_id: string | null;
}

export interface RuleEditorHandle {
  view(): RuleEditorView;
  /** `rule-editor-save-button`'s answer (`RuleEditor::save_possibility`, a
   *  `Possibility`): the paint and the save read it, never `view().can_save`. */
  savePossibility(): Possibility;
  addRule(kind: RuleKind): number | undefined;
  removeRule(index: number): boolean;
  setKind(index: number, kind: RuleKind): boolean;
  setCategory(index: number, category: string): boolean;
  setKeywords(index: number, text: string): boolean;
  setKeywordsInline(index: number, text: string): boolean;
  setLabeler(index: number, name: string, module: Uint8Array): boolean;
  labelerChoices(subscribed: string[]): LabelerChoice[];
  chooseBundledLabeler(index: number, name: string): boolean;
  setPrompt(index: number, text: string): boolean;
  setVerdict(index: number, verdict: RuleVerdict): boolean;
  setLevel(index: number, level: number): boolean;
  setReason(index: number, lang: string, text: string): boolean;
  validate(): LocalizedText[];
  documentBytes(): Uint8Array;
  free(): void;
}

/** The admin's editor over this nest's document bytes (`null` on a fresh install). */
export function openRuleEditorForNest(domain: string, document: Uint8Array | null): RuleEditorHandle {
  return wasm().WasmRuleEditor.forNest(domain, document ?? undefined) as unknown as RuleEditorHandle;
}

/** A row's `keywords` (one term per line) as the single-line input shows them. */
export function ruleKeywordsInline(terms: string): string {
  return wasm().WasmRuleEditor.keywordsInline(terms);
}

/** The guardian's editor over a ward's content policy (the `familyStatus`
 *  ward entry's `policy.content_policy`, or `null`). */
export function openRuleEditorForGuardian(contentPolicy: ContentPolicyValue | null): RuleEditorHandle {
  return wasm().WasmRuleEditor.forGuardian(contentPolicy ?? null) as unknown as RuleEditorHandle;
}

/** What one self-description read did (`NestRulesRead`). */
export type NestRulesReadResult =
  | { kind: 'no_rules' }
  | { kind: 'first'; sequence: number }
  | { kind: 'unchanged' }
  | { kind: 'changed'; domain: string; sequence: number }
  | { kind: 'refused'; reason: string };

/** The rules in force for a nest, as the joining and settings surfaces paint
 *  them (`NestRulesSummary`). */
export interface NestRulesSummaryValue {
  domain: string;
  sequence: number;
  issued_at: number;
  rules: {
    verdict: LocalizedText;
    level: LocalizedText | null;
    reason: string;
    inert: LocalizedText | null;
  }[];
  not_applied: string | null;
  /** The member-facing sentence for `not_applied`, painted under the heading
   *  on the joining surface and on the settings rules surface. */
  not_applied_sentence: LocalizedText | null;
}

/** The member's nest-rules book — `WasmNestRulesBook`
 *  (`libs/fauna-wasm/src/nest_rules.rs`). */
export interface NestRulesBookHandle {
  refresh(client: WsRpcClient): Promise<{ nestId: string; domain: string; read: NestRulesReadResult }>;
  summary(nestId: string, lang: string): NestRulesSummaryValue | null;
  forget(nestId: string): void;
  stored(): unknown;
  free(): void;
}

/** A fresh book, or one rebuilt from the records a previous page persisted
 *  (each is verified again). */
export function openNestRulesBook(records: unknown | null): NestRulesBookHandle {
  const w = wasm();
  return (records ? w.WasmNestRulesBook.restore(records) : new w.WasmNestRulesBook()) as unknown as NestRulesBookHandle;
}

// ── The shared feature-policy editor (`feature-policy-editor-*`) ──────────
//
// `WasmPolicyEditor` (`libs/fauna-wasm/src/feature_editor.rs`) is the web twin
// of the UniFFI `FfiPolicyEditor`: the draft, the cell list, the labels, the
// parser and the tier-to-kind choice are shared Rust. The SPA paints
// `view()` and forwards keystrokes (`dynamic-features.md` § Authoring
// surfaces). These interfaces mirror `fauna_client_features::editor`'s
// serde shapes field-for-field.

/** The tiers the SPA opens the editor at. `guardian` is the family page's host:
 *  it opens by ward (`openForWard`), never by `featureAuthoredRows` /
 *  `openFeaturePolicyEditor`, which take the two bare-key tiers only. */
export type FeatureAuthoringTier = 'admin' | 'self' | 'guardian';

/** The tiers that open without a ward. */
export type BareFeatureAuthoringTier = Exclude<FeatureAuthoringTier, 'guardian'>;

/** `fauna_client_features::AuthoredRow` — one registry member's row on an
 *  authoring host: its name and the tier's authored document in words. */
export interface AuthoredRow {
  feature: string;
  name: LocalizedText;
  summary: LocalizedText;
  has_document: boolean;
  unreadable: boolean;
}

/** `fauna_client_features::EditorCell` — one editable cell. */
export interface EditorCell {
  label: LocalizedText;
  text: string;
  note: LocalizedText | null;
  note_magnitude: LocalizedText | null;
}

/** `fauna_client_features::PolicyEditorView` — everything the editor paints. */
export interface PolicyEditorView {
  feature: string;
  tier: string;
  title: LocalizedText;
  on: boolean;
  cells: EditorCell[];
  off_note: LocalizedText | null;
  can_remove: boolean;
  hint: LocalizedText;
}

/** A write's verdict: `status` when it landed (the editor has re-seeded),
 *  `invalid` when the shared parser refused a cell and nothing was sent. */
export interface PolicyEditorVerdict {
  status?: LocalizedText;
  invalid?: LocalizedText;
}

/** The open editor — `WasmPolicyEditor`. */
export interface PolicyEditorHandle {
  view(): PolicyEditorView;
  /** Save's paint — the draft's own validity (a `Possibility`, the form
   *  predicates' serde form); the shared `save` refuses with the same reason. */
  savePossibility(): Possibility;
  setOn(on: boolean): void;
  setCell(index: number, text: string): void;
  save(client: WsRpcClient): Promise<PolicyEditorVerdict>;
  remove(client: WsRpcClient): Promise<PolicyEditorVerdict>;
  free(): void;
}

/** One tier's authored documents as host rows (admin: `fauna.features.policy.get`;
 *  self: `fauna.features.self_limits.get`), joined with the nest's capability
 *  set. */
export function featureAuthoredRows(
  client: WsRpcClient,
  tier: BareFeatureAuthoringTier,
): Promise<AuthoredRow[]> {
  return wasm().WasmPolicyEditor.authoredRows(client, tier) as Promise<AuthoredRow[]>;
}

/** Open the editor over one member at `tier`, seeded from the tier's
 *  authored document. */
export function openFeaturePolicyEditor(
  client: WsRpcClient,
  tier: BareFeatureAuthoringTier,
  feature: string,
): Promise<PolicyEditorHandle> {
  return wasm().WasmPolicyEditor.open(client, tier, feature) as unknown as Promise<PolicyEditorHandle>;
}

/** The guardian host's rows for one ward (`ward` = the ward's actor id bytes,
 *  as `familyPolicyUpdate` takes it). */
export function featureAuthoredRowsForWard(
  client: WsRpcClient,
  ward: Uint8Array,
): Promise<AuthoredRow[]> {
  return wasm().WasmPolicyEditor.authoredRowsForWard(client, ward) as Promise<AuthoredRow[]>;
}

/** Open the editor over one member at the guardian tier for `ward`. */
export function openFeaturePolicyEditorForWard(
  client: WsRpcClient,
  ward: Uint8Array,
  feature: string,
): Promise<PolicyEditorHandle> {
  return wasm().WasmPolicyEditor.openForWard(client, ward, feature) as unknown as Promise<PolicyEditorHandle>;
}

/** One `admin-audit-entry` row of the folded audit section. */
export interface AuditLogRow {
  id: number;
  /** Epoch milliseconds; painted ahead of `text` by `localTimestamp`. */
  ts_ms: number;
  text: LocalizedText;
}

/** The folded `admin-audit-section` (`fauna_client_admin::AuditLogView`):
 *  rows newest first, the chain-check line, and the more cursor (`null` once
 *  the whole record is shown). */
export interface AuditLogView {
  rows: AuditLogRow[];
  integrity_text: LocalizedText;
  more_before_id: number | null;
}

/** The section's state held in wasm — `WasmAuditLog`. */
export interface AuditLogHandle {
  load(): Promise<AuditLogView>;
  more(): Promise<AuditLogView>;
  /** `admin-audit-more-button`'s answer over the held view: blocked, saying
   *  so, once the whole record is shown (`audit_more_possibility`). */
  morePossibility(): Possibility;
  free(): void;
}

/** A fresh, empty audit-log section over `client`'s nest; call `load()`. */
export function openAuditLog(client: WsRpcClient): AuditLogHandle {
  return new (wasm().WasmAuditLog)(client) as unknown as AuditLogHandle;
}

// The guardian-floor categories a piece of content triggers, for Guardian Notify
// counting (`family-safety.md` § Guardian Notify) — the web twin of the shared
// `guardian_enforced_categories`. Returns the subset of `nsfw|spam|phishing|
// commercial` whose guardian rule bites on this item; the ward's own-threshold
// collapses are excluded (Notify is a lens on the guardian's policy), so this takes
// only the guardian `contentPolicy`, never the viewer's thresholds. Same reduced
// `labels` shape as [contentRenderVerdict].
export function guardianEnforcedCategories(
  labels: ContentLabelEntry[],
  contentPolicy: ContentPolicyValue | null | undefined,
): string[] {
  return wasm().guardianEnforcedCategories(labels, contentPolicy ?? null) as string[];
}

// The ≤hourly Guardian Notify batch interval in seconds
// (`NOTIFY_REPORT_MIN_INTERVAL_SECS`), so web batches identically to native.
export function notifyReportMinIntervalSecs(): number {
  return wasm().notifyReportMinIntervalSecs() as number;
}

// Does a region placeholder owe the sealed-item sentence (`region.sealed_note`)?
// The shared rule (`fauna_core::obligation::region_sealed_note_owed_for`) over
// the reduced inputs web holds — linux and tui read it off their engine
// (`region-blocking.md` § Implementation status today). `regionDrove`: the
// placeholder is the region's and the viewer's own report did not hide the
// item; `verdict`: the render's verdict; `encryption`: the open thread's
// `capabilities.encryption`; `notifyCounted`: Guardian Notify counted the item.
export function regionSealedNote(
  regionDrove: boolean,
  verdict: string,
  encryption: unknown,
  notifyCounted: boolean,
): boolean {
  return wasm().regionSealedNote(regionDrove, verdict, encryption, notifyCounted) as boolean;
}

// The shared draft-autosave debounce window in milliseconds
// (`fauna_client_drafts::AUTOSAVE_DEBOUNCE`), so web's composer coalesces
// edits on the same cadence as every other app (priority #2 — one shared
// constant, no per-app drift; `docs/goal/behavior/reserved-folders.md` §
// Drafts Sync). Web's own e2e-mode override stays a deliberate test-mode
// variation, layered on top by `draftSaveDebounceMs()` below.
export function autosaveDebounceMs(): number {
  return wasm().autosaveDebounceMs() as number;
}

/** How long one drafts rail's leave-flush may hold the sign-out door
 *  (`fauna_client_drafts::LEAVE_FLUSH_BUDGET`, the bound tui's doors take).
 *  `0` before the core chunk loads — a tab leave can fire that early, and no
 *  rail can hold a draft to save until it has. */
export function leaveFlushBudgetMs(): number {
  return wasmModule?.leaveFlushBudgetMs() ?? 0;
}

/** Under the Playwright e2e agent, the drafts rails debounce far shorter, so a
 *  restart round-trip test (`test_feed_draft_persistence.py` and its twins)
 *  needn't wait the production window. */
const DRAFT_SAVE_DEBOUNCE_E2E_MS = 150;

/** The one debounce every drafts rail (`#lib/{feed,conversations,event-drafts}`)
 *  schedules its save on: the shared window ({@link autosaveDebounceMs}) in a
 *  shipped page; under the e2e agent, the harness's window seam when the run set
 *  one (`e2eDraftsAutosaveWindowMs` — the `drafts_autosave_window_ms` marker,
 *  which pushes the debounce out past a leave-flush witness so any save it sees
 *  is the door's own), else the 150 ms test cadence. `windowSeam: false` is for
 *  a non-draft save that only borrows the cadence (the MLS replica's), which the
 *  drafts seam must not hold back. */
export function draftSaveDebounceMs(opts: { windowSeam?: boolean } = {}): number {
  const hasAgent =
    __FAUNA_E2E_AUTOMATION__ &&
    typeof window !== 'undefined' &&
    (window as unknown as { __faunaTestAgent?: unknown }).__faunaTestAgent != null;
  if (!hasAgent) return autosaveDebounceMs();
  const seam =
    opts.windowSeam === false
      ? undefined
      : (wasm().e2eDraftsAutosaveWindowMs() as number | undefined);
  return seam ?? DRAFT_SAVE_DEBOUNCE_E2E_MS;
}

/** The events rail's FILL rule (`events.md` § Persistence, *A restore FILLS*):
 *  what the live draft becomes when the launch restore lands — the restored one
 *  when the user has not authored into `live`, else `live` untouched. One rule
 *  for all 7 apps, in `fauna_client_caldav::drafts::EventDrafts::fill`. */
export function fillEventDraft<T>(live: T | null, restored: T): T {
  return wasm().fillEventDraft(live, restored) as T;
}

// The guardian's per-ward Guardian Notify readout line for one (category, count)
// notice — a `{label, value}` PolicySummaryLine (the localized category name + the
// "N flagged today" count), resolved like any other. Category + count only, never
// content (`fauna_core::format::content_notice_line` over wasm).
export function contentNoticeLine(category: string, count: number): PolicySummaryLine {
  return wasm().contentNoticeLine(category, count) as PolicySummaryLine;
}

// The ward's screen-time policy as it rides `familyStatus().policy.screen_time`
// (and, gated on a guardianship, `familyStatus().supervision.screen_time` —
// the copy the lock enforces) — bounds are minutes from the ward's local
// midnight, all fields optional
// (`family-safety.md` § Screen time).
export interface ScreenTimePolicyValue {
  window_start?: number | null;
  window_end?: number | null;
  daily_minutes?: number | null;
}

// The ward's `screen-time-lock` decision AND its `screen-time-lock-message` in
// ONE call (`fauna_core::screen_time::screen_lock_message` over wasm): `null`
// means render no lock, otherwise the `LocalizedText` to paint. Web asks this
// one question exactly as linux does, so the gating rule and the wording cannot
// drift between the two reference legs — no screen-time logic lives in JS.
// `nowLocalMinutes` is minutes since the device's local midnight;
// `usedTodayMinutes` is the day's cross-device total from the last
// `familyUsageReport` reply, `undefined` while not yet known.
export function screenLockMessage(
  policy: ScreenTimePolicyValue | null | undefined,
  nowLocalMinutes: number,
  usedTodayMinutes: number | undefined,
  guardianHandle: string,
): LocalizedText | null {
  return wasm().screenLockMessage(
    policy ?? null,
    nowLocalMinutes,
    usedTodayMinutes,
    guardianHandle,
  ) as LocalizedText | null;
}

// The screen-time usage readout line for one ward's day — a `{label, value}`
// PolicySummaryLine ("Screen time today" / "45 of 120 minutes"). The SAME call
// backs the guardian's `family-ward-usage-today` row and the ward's own summary,
// which is what makes the goal doc's transparency rule ("the ward's summary
// shows the same number") structural rather than a convention
// (`fauna_core::format::usage_today_line` over wasm).
export function usageTodayLine(
  usedMinutes: number,
  budgetMinutes: number | undefined,
): PolicySummaryLine {
  return wasm().usageTodayLine(usedMinutes, budgetMinutes) as PolicySummaryLine;
}

// The ward's screen-time heartbeat (`fauna_core::screen_time::UsageHeartbeat`
// over wasm) — a stateful handle the SPA holds for the session.
//
// Every rule that decides a child's screen time lives behind it in shared Rust:
// what counts as use, the report cadence, what a failed report owes, and how the
// nest's cross-device total combines with minutes this device has not sent yet.
// Web contributes only what a browser alone knows — the clock, the tab's
// visibility, and the UTC offset.
//
// All epoch values cross as plain JS numbers (`f64` on the Rust side): a wasm
// `i64` parameter would arrive as a `bigint` and throw on `Date.now() / 1000`.
export interface UsageHeartbeatHandle {
  setPolicy(policy: ScreenTimePolicyValue | null): void;
  isAccounting(): boolean;
  setActive(active: boolean, nowSecs: number): void;
  seedTotal(usageTodayMinutes: number | undefined): void;
  takeDue(nowSecs: number): number | undefined;
  reportSucceeded(day: number, dayTotalMinutes: number, nowSecs: number): void;
  reportFailed(): void;
  usedTodayMinutes(nowSecs: number): number | undefined;
  reset(): void;
}

export function newUsageHeartbeat(): UsageHeartbeatHandle {
  return new (wasm().UsageHeartbeat)() as UsageHeartbeatHandle;
}

// ── Engagement-cue capture: the shared tracker (engagement-cues.md § Cue
// vocabulary & derivation) — the wasm `WasmCueTracker`. The web shell that
// drives it is `#lib/feed-cues`; all bookkeeping is shared Rust.

/** One probe row — `fauna_feed::CueRow`. `height <= 0` means "not yet
 *  arranged": held, never read as 0-visibility. */
export interface CueRow {
  post_id: string;
  top: number;
  height: number;
  is_media: boolean;
  media_played_pm: number | null;
}

/** One finished exposure — `fauna_feed::CueObservation`, the object
 *  `WasmFeedManager.recordObservation` takes back whole. `ended_by` is how the
 *  tracker saw the exposure end (`fauna_feed::ExposureEnd`); a `skip` derives
 *  only from `"scrolled-past"`. The shell relays it, never chooses it. */
export interface CueExposure {
  content_id: string;
  is_media: boolean;
  media_played_pm: number | null;
  dwell_ms_at_skip_visibility: number;
  dwell_ms_at_long_visibility: number;
  observed_at_ms: number;
  ended_by: 'scrolled-past' | 'window-dropped' | 'drained';
}

export interface CueTrackerHandle {
  sample(
    rows: CueRow[],
    windowPostIds: string[],
    viewportStart: number,
    viewportEnd: number,
    monoNowMs: number,
    wallNowMs: number,
  ): CueExposure[];
  drainAll(wallNowMs: number): CueExposure[];
  /** The feed selection the list shows now (`WasmFeedManager.cueSelectionKey`);
   *  its change drains every exposure — `CueTracker::note_selection`. */
  noteSelection(key: string, wallNowMs: number): CueExposure[];
  /** An inline player's progress reading (seconds) — `CueTracker::note_played`. */
  notePlayed(postId: string, position: number, duration: number): void;
  /** Whether the post's inline player is engaged — `CueTracker::note_playing`. */
  notePlaying(postId: string, playing: boolean): void;
  free(): void;
}

/** A tracker for a container with the given leave model — `"hold-unmeasured"`
 *  for an eager/retained DOM list, `"absence-is-leave"` for a virtualizing one. */
export function newCueTracker(leaveModel: 'hold-unmeasured' | 'absence-is-leave'): CueTrackerHandle {
  return new (wasm().WasmCueTracker)(leaveModel) as unknown as CueTrackerHandle;
}

/** The shared sampling cadence (`CUE_SAMPLE_INTERVAL_MS`), never re-declared. */
export function cueSampleIntervalMs(): number {
  return wasm().cueSampleIntervalMs();
}

// A guardian-typed `"HH:MM"` window bound as minutes from local midnight, for
// the two `family-policy-screen-window-*-input`s. `null` for an empty input
// ("this bound is unset" — how a guardian clears the window); THROWS the reason
// string for anything unparseable, which the editor surfaces on `error-message`.
export function parseTimeOfDay(input: string): number | null {
  return (wasm().parseTimeOfDay(input) ?? null) as number | null;
}

// Minutes from local midnight rendered back as `"HH:MM"` — the inverse of
// [parseTimeOfDay], used to fill the editor from the stored policy.
export function formatTimeOfDay(minutesFromMidnight: number): string {
  return wasm().formatTimeOfDay(minutesFromMidnight) as string;
}

// A guardian-typed daily budget in whole minutes for
// `family-policy-screen-daily-minutes-input`. `null` for empty (no budget);
// THROWS outside `0..=1440`, the same bound the nest enforces at `policy.update`.
export function parseDailyMinutes(input: string): number | null {
  return (wasm().parseDailyMinutes(input) ?? null) as number | null;
}

// The cross-field write rule the nest refuses by at `policy.update` (half-set
// window bounds, `start == end`, an out-of-range bound or budget), run on the
// three PARSED values before the RPC — the parsers above judge one field each,
// only this sees the pair. THROWS the reason string, like the parsers.
export function validateScreenTime(
  windowStart: number | null,
  windowEnd: number | null,
  dailyMinutes: number | null,
): void {
  wasm().validateScreenTime(windowStart ?? undefined, windowEnd ?? undefined, dailyMinutes ?? undefined);
}

// What a `family-approval-item` row should display verbatim, or `null` when
// the caller should render its own localized no-sender placeholder
// (`fauna_core::format::approval_display_text` over wasm —
// `docs/goal/behavior/family-safety.md` § Where logic lives).
export function approvalDisplayTextRaw(
  kind: string,
  peerAddress: string,
  peerHandle: string,
  summary: string,
  bridgeId: string,
  operation: string,
  target: string,
): string | null {
  return wasm().approvalDisplayText(
    kind,
    peerAddress,
    peerHandle,
    summary,
    bridgeId,
    operation,
    target,
  ) as string | null;
}

// The family page's fold of a decision `familyApprovalsDecideOrQueue`
// answered QUEUED: the approvals list without the decided item, matched by its
// item key (`fauna_client_family::approvals_after_queued_decision` over wasm —
// `account-offline-mutation.md` § Implementation status today).
export function approvalsAfterQueuedDecision(
  approvals: FamilyApprovalEntry[],
  decided: FamilyApprovalEntry,
): FamilyApprovalEntry[] {
  return wasm().familyApprovalsAfterQueuedDecision(approvals, decided) as FamilyApprovalEntry[];
}

// The family page's render key for one approvals-queue entry — the shared
// item identity (`fauna_client_family::approval_item_key`), so two items one
// ward holds never share a key (every `dm_hold` row has an empty peer actor).
export function approvalItemKey(entry: FamilyApprovalEntry): string {
  return wasm().familyApprovalItemKey(entry) as string;
}

// When a held mail arrived, beside `approvalDisplayTextRaw`'s sender —
// `fauna_core::format::approval_timestamp_display` over wasm: the
// `conversationTimestampRaw` shape over the entry's `created_at` (unix
// seconds), or `null` for every kind but `mail_hold` and for an unstamped hold
// (`docs/goal/behavior/family-safety.md` § Guardian policy).
export function approvalTimestampRaw(
  kind: string,
  createdAtSecs: number,
  nowMs: number,
  utcOffsetSeconds: number,
): ConversationTimestampDisplay | null {
  return wasm().approvalTimestamp(
    kind,
    createdAtSecs,
    nowMs,
    utcOffsetSeconds,
  ) as ConversationTimestampDisplay | null;
}

// Shared admin-nest host-OS-maintenance status label.
// `fauna_core::format::os_maintenance_status_label` (over wasm) owns the state→key
// decision (no-host-data / reboot-pending / updates-pending / up-to-date, from the
// `os_*` fields on `fauna.setup.status`) the native apps consume via UniFFI — so web shares it
// instead of its own ternary. Returns a `LocalizedText` the SPA resolves via
// `resolveLocalized`. See `installers/vps.md` § Host OS Maintenance § 4.
export function osMaintenanceStatusLabel(
  hostStatusPresent: boolean,
  securityUpdatesPending: number,
  rebootPending: boolean,
): LocalizedText {
  return wasm().osMaintenanceStatusLabel(
    hostStatusPresent,
    securityUpdatesPending,
    rebootPending,
  ) as LocalizedText;
}

// Mail health readout labels (`mail-deliverability.md` § The mail health readout).
// `fauna_core::format::mail_health_*_label` (over wasm) own the state→key and
// heartbeat-bucket decisions the native apps consume via UniFFI. The two state
// labels return a `LocalizedText`; the heartbeat label a `RelativeTimeDisplay`
// (`atSecs` in unix **seconds**, `null` = never → "Never").
export function mailHealthStateLabel(state: string): LocalizedText {
  return wasm().mailHealthStateLabel(state) as LocalizedText;
}

export function mailHealthCheckStateLabel(state: string): LocalizedText {
  return wasm().mailHealthCheckStateLabel(state) as LocalizedText;
}

// The `admin-mail` line for the last secret rotation (`MailPolicySnapshot
// .secret_rotation`): `fauna_client_mail_settings::admin_policy::secret_rotation_text`
// over wasm, a `LocalizedText` the page resolves through `resolveLocalized`.
export function secretRotationText(view: unknown): LocalizedText {
  return wasm().secretRotationText(view) as LocalizedText;
}

export function mailHealthHeartbeatLabelRaw(
  atSecs: number | null,
  nowMs: number,
): RelativeTimeDisplay {
  return wasm().mailHealthHeartbeatLabel(atSecs ?? undefined, nowMs) as RelativeTimeDisplay;
}

// The private contact overlay's face for a tab that hosts no account runtime —
// an empty projection (every name its public label) whose Save is refused. The
// tab that hosts one reads `WasmConversationsManager.contactOverlays()`
// instead; `#lib/conversations`'s `contactOverlays()` picks between them.
// See `docs/goal/ui/contacts.md` § The private overlay.
export function contactOverlaysWithoutRuntime(): OverlayFace {
  return new (wasm().WasmContactOverlays)() as unknown as OverlayFace;
}

// Shared `profile-block-button` toggle label. `fauna_core::format::contact_toggle_block_label`
// (over wasm) owns the `is_blocked ? unblock : block` decision (`profile.unblock` /
// `profile.block`), so web shares the wording instead of its own `$derived` ternary —
// the same map all five apps that surface the button hand-roll. Returns a
// `LocalizedText` the SPA resolves via `resolveLocalized`. The button *style* stays
// web-local. See `docs/goal/ui/profile.md` § Element table.
export function contactToggleBlockLabel(isBlocked: boolean): LocalizedText {
  return wasm().contactToggleBlockLabel(isBlocked) as LocalizedText;
}

// Shared block-state predicate. `fauna_core::format::contact_row_blocks_actor` (over
// wasm) owns the `profile-block-button` state derivation: a `blocked` roster row whose
// `peer_id` matches the target (case-insensitive hex) → blocked. Web folds it over
// `fauna.contacts.list` with `.some(..)` instead of its own
// `c.peer_id === id && c.status === 'blocked'` match. Local-only. See
// `docs/goal/ui/contacts.md` § Where logic lives → Unblock.
export function contactRowBlocksActor(
  rowPeerId: string,
  rowStatus: string,
  targetActorId: string,
): boolean {
  return wasm().contactRowBlocksActor(rowPeerId, rowStatus, targetActorId) as boolean;
}

// Shared `profile-follow-button` label. `fauna_core::format::follow_toggle_label` (over
// wasm) owns the toggle wording (`profile.following` when the viewer already follows,
// else `profile.follow`), so web shares it instead of its own ternary. The bool is
// `isFollowing` below (the optimistic post-press flip stays page-local). See
// `docs/goal/ui/profile.md` § Where logic lives → Follow / unfollow / follow-status.
export function followToggleLabel(isFollowing: boolean): LocalizedText {
  return wasm().followToggleLabel(isFollowing) as LocalizedText;
}

// `fauna_core::format::is_following` (over wasm): following ⇔ the viewer's `status.get`
// names a tier or a follow is pending (`subscriptions.md` § The free followers tier —
// follow and unfollow, rule 4). Replaces web's old `tier === 'followers'` test, which
// read *Follow* for a paid subscriber.
export function isFollowing(tier: string | null, followPending: boolean): boolean {
  return wasm().isFollowing(tier ?? undefined, followPending) as boolean;
}

// `fauna_core::format::unfollow_ends_paid_tier` (over wasm): a press on *Following*
// is confirm-gated when the status names a paid tier, which the unfollow ends too.
export function unfollowEndsPaidTier(tier: string | null): boolean {
  return wasm().unfollowEndsPaidTier(tier ?? undefined) as boolean;
}

// Shared Devices `device-status` label. `fauna_core::format::device_status_label` (over
// wasm) owns the online→label map (`devices.online` when the device's `online` flag is
// set, else `devices.offline`), so web shares it instead of its own ternary — the map
// windows hand-rolled with hardcoded English. Returns a `LocalizedText` the SPA resolves
// via `resolveLocalized`. The status dot *color* stays web-local. See
// `docs/goal/ui/devices.md` § Where logic lives.
export function deviceStatusLabel(online: boolean): LocalizedText {
  return wasm().deviceStatusLabel(online) as LocalizedText;
}

// Shared Devices `device-folder-role-badge` chip label for one device place's
// three flags. `fauna_core::format::device_place_label` (over wasm) composes it
// from the SAME `devices.wizard.place_*` words the wizard's checkboxes use (one
// flag → that word; two/three → the `devices.place_two`/`place_three` template;
// none → `devices.place_none`). The templates' ARGUMENTS are i18n keys, so render
// it with `resolveLocalizedNested` — plain `resolveLocalized` paints raw keys.
// See `docs/goal/ui/devices.md` § Element table (`device-folder-role-badge`).
export function devicePlaceLabel(
  originates: boolean,
  accepts: boolean,
  applies_deletes: boolean,
): LocalizedText {
  return wasm().devicePlaceLabel(originates, accepts, applies_deletes) as LocalizedText;
}

/** Which of the three lifecycle controls an admin Users row offers. */
export interface AdminUserRowControls {
  /** `admin-users-suspend-button` — cut off now, no delete timeline. */
  suspend: boolean;
  /** `admin-users-evict-button` — the timed warn → suspend → delete ladder. */
  evict: boolean;
  /** `admin-users-cancel-eviction-button` — restore, from *either* entry point. */
  restore: boolean;
  /** `admin-users-make-admin-button` — grant the admin role. */
  make_admin: boolean;
  /** `admin-users-remove-admin-button` — revoke the admin role. */
  remove_admin: boolean;
  /** `admin-users-take-over-button` — become a supervised row's guardian at
   *  once (offered when its guardian is not the viewing admin). */
  take_over: boolean;
}

// Shared admin Users row lifecycle controls. `fauna_client_admin::admin_user_row_controls`
// (over wasm) owns the rule — three eviction states crossed with the admin-role guard —
// so no client re-derives it. Two arms are load-bearing and a naive `eviction ? restore :
// evict` branch gets both wrong: Suspend STAYS offered on a mid-eviction `warning` row
// (it promotes the user and clears the pending delete — the no-user-data-loss direction),
// and an admin row offers NO entry control (the nest answers `fauna.admin.conflict`) yet
// still offers restore, so granting the role to a suspended user can't strand them.
// Pass a `fauna.admin.users.list` row. See `docs/goal/behavior/admin.md` § 2 Users →
// *Cutting a user off*.
// Pass the WHOLE row: the wasm side deserializes the full `AdminUser` projection, so a
// partial object is a runtime error, not a type error.
// `viewer` is the viewing admin's raw actor id, which the take-over offer keys
// on (family-safety.md § App surface → Admin take-over); absent, no take-over
// is offered.
export function adminUserRowControls(
  user: AdminUser,
  viewer?: Uint8Array,
): AdminUserRowControls {
  return wasm().adminUserRowControls(user, viewer) as AdminUserRowControls;
}

// The text a supervised row's `admin-users-supervised-by` names its guardian
// by — `fauna_client_admin::admin_user_guardian_label` (over wasm): the handle,
// falling back to the full actor hex; `undefined` on an unsupervised row.
// Pass the WHOLE row, same contract as `adminUserRowControls`.
export function adminUserGuardianLabel(user: AdminUser): string | undefined {
  return (wasm().adminUserGuardianLabel(user) as string | null | undefined) ?? undefined;
}

// The option text an admin picker (guardian, invite-request) offers for `user`.
// `fauna_client_admin::admin_picker_option` (over wasm) owns the rule — the
// handle, falling back to the full actor hex for a handle-less account — so no
// client re-derives it (admin.md § 2 → *What identifies a user in an admin
// picker*). Pass the WHOLE row, same contract as `adminUserRowControls`.
export function adminPickerOption(user: AdminUser): string {
  return wasm().adminPickerOption(user) as string;
}

// The users page's offer-only-what-is-possible answers (admin.md § 2 → *What a
// row offers*, § 3 → *Removing a tier*) — each one shared `fauna_client_admin`
// predicate over wasm, painted with `formGate` and asked again at the click.

/** `admin-users-remove-admin-button`: absent without the role, blocked on the
 *  nest's last superadmin. Pass the WHOLE row. */
export function adminRemoveAdminPossibility(user: AdminUser): Possibility {
  return wasm().adminRemoveAdminPossibility(user) as Possibility;
}

/** The admin entry points (`admin-tab`, the Bridges hosted-plugin section):
 *  absent for a non-admin (`admin.md` § Errors & edge cases, *Role and state
 *  gates answer one `Possibility` too*). */
export function adminEntryPossibility(isAdmin: boolean): Possibility {
  return wasm().adminEntryPossibility(isAdmin) as Possibility;
}

/** A users-row control the shared row decision offers or leaves absent. */
export type AdminUserRowControl = 'suspend' | 'evict' | 'restore' | 'make_admin' | 'take_over';

/** One users-row control's answer — the `AdminUserRowControls::*_possibility`
 *  sibling over the row decision `adminUserRowControls` makes. Pass the WHOLE
 *  row and the viewing admin's raw actor id. */
export function adminUserRowControlPossibility(
  user: AdminUser,
  viewer: Uint8Array | undefined,
  control: AdminUserRowControl,
): Possibility {
  return wasm().adminUserRowControlPossibility(user, viewer, control) as Possibility;
}

/** `admin-nest-web-app-origin-*`: settable only where the shared view says
 *  so, blocked by its status sentence; `null` (before the read) is blocked
 *  "still loading". `draft`, when given, is the mode the save would write: a
 *  `central` draft is blocked with the nest's own refusal while the view's
 *  `central_possibility` is not possible. */
export function adminWebAppOriginSetPossibility(
  view: unknown,
  draft?: 'bundled' | 'central' | null,
): Possibility {
  return wasm().adminWebAppOriginSetPossibility(view ?? null, draft ?? undefined) as Possibility;
}

/** `admin-nest-update-channel-*`: the same contract as the origin's. */
export function adminUpdateChannelSetPossibility(view: unknown): Possibility {
  return wasm().adminUpdateChannelSetPossibility(view ?? null) as Possibility;
}

/** `admin-mail-enabled-toggle`: blocked by the unavailable notice only for a
 *  turn-on on a box that cannot enable mail. */
export function mailEnableTogglePossibility(
  mailEnabled: boolean,
  mailUnavailableHere: boolean,
): Possibility {
  return wasm().mailEnableTogglePossibility(mailEnabled, mailUnavailableHere) as Possibility;
}

/** `mail-lists-add-sheet-submit-button`: the shared `list_submit_possibility`
 *  over the draft — create needs the local part and a domain; a typed
 *  per-send cap must be a whole number. */
export function mailListSubmitPossibility(
  editing: boolean,
  localPart: string,
  domain: string,
  perSendCap: string,
): Possibility {
  return wasm().mailListSubmitPossibility(editing, localPart, domain, perSendCap) as Possibility;
}

/** `mail-list-members-add-sheet-submit-button`: an address typed. */
export function mailListMemberAddPossibility(address: string): Possibility {
  return wasm().mailListMemberAddPossibility(address) as Possibility;
}

/** `mail-list-members-import-sheet-submit-button`: a non-blank line pasted. */
export function mailListMemberImportPossibility(paste: string): Possibility {
  return wasm().mailListMemberImportPossibility(paste) as Possibility;
}

/** `device-p2p-participation-toggle` over the row's published paint. */
export function p2pParticipationPossibility(paint: unknown): Possibility {
  return wasm().p2pParticipationPossibility(paint) as Possibility;
}

/** The primary-domain rename banner's controls: absent outside the states
 *  that take them. Pass the snapshot's whole `active_rename` view. */
export function primaryDomainRenamePossibility(
  view: unknown,
  control: 'complete' | 'extend' | 'abort',
): Possibility {
  return wasm().primaryDomainRenamePossibility(view, control) as Possibility;
}

/** `admin-pending-action-approve-button`: absent on the viewer's own
 *  scheduled action and on one no longer pending. Pass the WHOLE row. */
export function adminPendingApprovePossibility(
  action: AdminPendingAction,
  viewer: Uint8Array,
): Possibility {
  return wasm().adminPendingApprovePossibility(action, viewer) as Possibility;
}

/** The admit and invite forms' age-band selects: blocked until a guardian is
 *  picked. */
export function adminAgeBandPossibility(guardianSelected: boolean): Possibility {
  return wasm().adminAgeBandPossibility(guardianSelected) as Possibility;
}

/** `admin-settings-tier-delete-button`: absent on `free`. */
export function adminTierDeletePossibility(tier: string): Possibility {
  return wasm().adminTierDeletePossibility(tier) as Possibility;
}

/** `admin-users-admit-button`, `create-invite-code-btn` and
 *  `create-invite-confirm-btn`: blocked, naming the Tiers page, while the tier
 *  select offers none. `tiers` is the names the select offers. */
export function adminTierPickPossibility(tiers: string[]): Possibility {
  return wasm().adminTierPickPossibility(tiers) as Possibility;
}

/** `admin-users-prev-page` (`forward` false) / `admin-users-next-page`
 *  (`forward` true): blocked at page 1 / the last page, saying so. */
export function adminUsersPageStepPossibility(
  offset: number,
  total: number,
  pageSize: number,
  forward: boolean,
): Possibility {
  return wasm().adminUsersPageStepPossibility(offset, total, pageSize, forward) as Possibility;
}

/** `admin-settings-membership-clear-button`: blocked, saying nothing is set,
 *  while the row holds no persisted designation. */
export function adminMembershipClearPossibility(hasExisting: boolean): Possibility {
  return wasm().adminMembershipClearPossibility(hasExisting) as Possibility;
}

// The admin forms' draft-validity answers (`admin.md` § Errors & edge cases →
// *A form's submit is live only for a draft the nest would accept*) — each one
// shared `fauna_client_admin` predicate over what has been typed. The page
// folds the answer after its read gate (`andPossibility`), paints the submit
// with `formGate` and asks again at the press (`formRefusal`).

/** `admin-users-registration-save-button`: the free-account ceiling draft
 *  (blank or a whole number). */
export function adminRegistrationCeilingPossibility(raw: string): Possibility {
  return wasm().adminRegistrationCeilingPossibility(raw) as Possibility;
}

/** `admin-users-admit-button`: the account-key draft (64 hex). */
export function adminAdmitActorPossibility(raw: string): Possibility {
  return wasm().adminAdmitActorPossibility(raw) as Possibility;
}

/** A tier row's save: the five cap drafts (inbox, storage, devices, blob
 *  size, feeds). */
export function adminTierCapsPossibility(caps: string[]): Possibility {
  return wasm().adminTierCapsPossibility(caps) as Possibility;
}

/** The add-a-tier form: the name and the five cap drafts. */
export function adminTierCreatePossibility(name: string, caps: string[]): Possibility {
  return wasm().adminTierCreatePossibility(name, caps) as Possibility;
}

/** A membership row's save: the admitted-at tier picked. */
export function adminMembershipSavePossibility(adminTier: string): Possibility {
  return wasm().adminMembershipSavePossibility(adminTier) as Possibility;
}

/** `admin-nest-serving-port-save-button`: the port draft (1..65535). */
export function adminServingPortPossibility(raw: string): Possibility {
  return wasm().adminServingPortPossibility(raw) as Possibility;
}

/** `admin-nest-serving-port-input`: the shared
 *  `serving_port_settable_possibility` — blocked with the fronted hint behind
 *  the cloud router (`setup.status.fronted_by_router`). */
export function adminServingPortSettablePossibility(frontedByRouter: boolean): Possibility {
  return wasm().adminServingPortSettablePossibility(frontedByRouter) as Possibility;
}

/** `admin-nest-serving-port-save-button`: the shared
 *  `serving_port_save_possibility` — settable here, then the port draft. */
export function adminServingPortSavePossibility(frontedByRouter: boolean, raw: string): Possibility {
  return wasm().adminServingPortSavePossibility(frontedByRouter, raw) as Possibility;
}

/** The region save: the region draft. */
export function adminRegionPossibility(raw: string): Possibility {
  return wasm().adminRegionPossibility(raw) as Possibility;
}

// Shared admin Users `admin-users-mail-serving-status` label.
// `fauna_core::format::mail_serving_status_label` (over wasm) owns the enabled→label map
// (`admin.users_page.serving_here` when the user's `mail_serving_enabled` flag is set, else
// `serving_disabled`), so web shares it instead of its own ternary — the same map
// windows/native consume. Returns a `LocalizedText` the SPA resolves via `resolveLocalized`.
// See `docs/goal/behavior/admin.md` § Where logic lives.
export function mailServingStatusLabel(enabled: boolean): LocalizedText {
  return wasm().mailServingStatusLabel(enabled) as LocalizedText;
}

/** One `admin-users-registration-mode-select` option — the JS shape of
 *  `fauna_client_admin::RegistrationModeOption`. `value` is the wire
 *  `RegistrationMode` string (never localized — what the select writes and
 *  what the cross-app `select(id, value)` e2e contract drives); `label`
 *  is the picker's localized text. */
export interface RegistrationModeOption {
  value: string;
  label: LocalizedText;
}

// The admin-users registration-mode picker's shared option catalog (over
// `fauna_client_admin`) — the single source of the `open`/`invite_required`/
// `closed` wire vocabulary + display order + label, so web stops re-listing
// the three `<option>`s by hand. See `docs/goal/behavior/admin.md` § Where
// logic lives.
export function registrationModeOptions(): RegistrationModeOption[] {
  return wasm().registrationModeOptions() as RegistrationModeOption[];
}

/** One age-band picker option — the JS shape of
 *  `fauna_client_admin::AgeBandOption`. `value` is the wire token (`not-set`
 *  or a band), what the select writes and what the cross-app
 *  `select(id, value)` e2e contract drives; `label` is the localized text. */
export interface AgeBandOption {
  value: string;
  label: LocalizedText;
}

// The two admission band pickers' shared catalog (`admin-users-invite-age-band-select`
// / `invite-request-row-age-band-select`: *not set* + the four bands, in the
// ratified order) plus the request-row seed and the band/claim/readout labels —
// all shared Rust, so web never spells the band vocabulary itself
// (`family-safety.md` § App surface → *Age-band surfaces*). Every label args
// key is a nested i18n key: resolve with `resolveLocalizedNested`.
export function ageBandOptions(): AgeBandOption[] {
  return wasm().ageBandOptions() as AgeBandOption[];
}

/** The request row's band-select seed: the applicant's claimed band when
 *  nameable, else the *not set* value. */
export function claimedAgeBandOption(claimed: string | null | undefined): string {
  return wasm().claimedAgeBandOption(claimed ?? undefined) as string;
}

/** `invite-request-row-age-claim` — total ("No app age verification" when none). */
export function ageClaimLabel(
  band: string | null | undefined,
  provenance: string | null | undefined,
): LocalizedText {
  return wasm().ageClaimLabel(band ?? undefined, provenance ?? undefined) as LocalizedText;
}

/** The two family readouts' line (`own` = the ward's own summary), or null
 *  when the band is unnamed — absent, never placeholdered. */
export function ageBandLine(band: string, provenance: string, own: boolean): LocalizedText | null {
  return (wasm().ageBandLine(band, provenance, own) as LocalizedText | null) ?? null;
}

/** A band's label (the `invite-code-item` echo), or null when unnamed. */
export function ageBandLabel(band: string): LocalizedText | null {
  return (wasm().ageBandLabel(band) as LocalizedText | null) ?? null;
}

// Shared `admin-dns` record-matrix verdict label. `fauna_core::format::dns_verdict_label`
// (over wasm) owns the verdict→key decision (`Ok`/`Missing`/`Mismatch` →
// `admin.dns.status_*`, else `status_checking`) the native apps consume via UniFFI —
// so web shares it instead of its own `statusLabel` switch. Pass `verdict?.status ?? ''`
// and `verdict?.observed ?? []` (an absent verdict reads as checking); `observed` is what
// public DNS actually served, which a `Mismatch` renders into the label. Returns a
// `LocalizedText` the SPA resolves via `resolveLocalized`; the verdict CSS class stays
// web-local. See `docs/goal/behavior/value-formatting.md` § DNS verdict label.
export function dnsVerdictLabel(status: string, observed: string[]): LocalizedText {
  return wasm().dnsVerdictLabel(status, observed) as LocalizedText;
}

// Shared `admin-dns` served-cert health-state label. `fauna_core::format::cert_status_label`
// (over wasm) owns the state→key decision (`ValidTrusted` → `status_valid`, `Expiring` →
// `status_expiring`, else `status_on_floor`) the native apps consume via UniFFI — so
// web shares it instead of its own `certStatusText` switch. Only the state word — a badge
// wants `certStatusView`, which composes this with the sub-label that follows it. Returns
// a `LocalizedText` the SPA resolves via `resolveLocalized`. See
// `docs/goal/behavior/value-formatting.md` § Cert status badge.
export function certStatusLabel(state: string): LocalizedText {
  return wasm().certStatusLabel(state) as LocalizedText;
}

// The global `connection-status` indicator's label for a `connectionState()` word.
// `fauna_core::format::connection_state_label` (over wasm) owns the state→key
// decision every app shares, so the SPA no longer re-decides it in a ternary —
// which is what let the fourth state (`unreachable` → "Cannot connect", a settled
// failure rather than a passing blip) fall into web's old "anything not
// connected/connecting is Disconnected" default arm. Returns a `LocalizedText` the
// SPA resolves via `resolveLocalized`. See transport.md § Connection-status indicator.
export function connectionStateLabel(state: string): LocalizedText {
  return wasm().connectionStateLabel(state) as LocalizedText;
}

// The `media-sort-select` option label. `fauna_core::format::media_sort_label`
// (over wasm) owns the value (`"name"`/`"size"`/`"date"`) → key decision the
// native apps share, so the SPA no longer re-decides it in a `switch`. Returns
// a `LocalizedText` the SPA resolves via `resolveLocalized`. See
// `docs/goal/ui/media.md` § Layout & flow.
export function mediaSortLabel(value: string): LocalizedText {
  return wasm().mediaSortLabel(value) as LocalizedText;
}

// The `media-sort-direction` option label for a `descending` flag.
// `fauna_core::format::media_sort_direction_label` (over wasm) owns the
// bool → key decision.
export function mediaSortDirectionLabel(descending: boolean): LocalizedText {
  return wasm().mediaSortDirectionLabel(descending) as LocalizedText;
}

// `fauna_protocol::offline_class::affordance` — W4 (account-data-plane.md § Workstreams) phase 4's UI-desensitizing
// verdict for one wire kind at one connection state (`account-data-plane.md`
// § The offline-mutation contract → *How a surface asks*). `connection_state` is
// the same lowercase word `connectionStateLabel` takes, so the `connection-status`
// indicator and the gate cannot disagree about what "connected" means.
//
// The SPA must NEVER test a class itself: the rule makes three rulings that are
// easy to get backwards (only class 3 desensitizes; an *unregistered* kind stays
// available; only the *known* offline words count as offline), and re-deriving
// them here is the per-app copy priority #2 exists to prevent. The answer is
// the shared `Possibility` (`docs/goal/ui/README.md` § Offer only what is
// possible, rule 6): `possible`, or `blocked` with the reason to paint.
//
// Consumers do not call this directly — they bind it into the `use:offlineGate`
// action (`#lib/offline-gate`), which owns how a reactive tree obeys the verdict.
export function offlinePossibility(kind: string, connectionState: string): Possibility {
  return wasm().offlinePossibility(kind, connectionState) as Possibility;
}

// `fauna_protocol::offline_class::carve_out_affordance` — the offline answer for
// a fetch that has NO wire kind but still needs the nest (the bulk-binary
// carve-out: the mail export's Download GET). Same offline words and reason as
// `offlinePossibility`, so the SPA never passes a made-up kind there nor tests
// the state word itself (`mail-export.md` § Download flow).
export function carveOutPossibility(connectionState: string): Possibility {
  return wasm().carveOutPossibility(connectionState) as Possibility;
}

// `fauna_protocol::offline_class::is_online` — the same rule as
// `offlinePossibility` above, for a caller holding a connection state but no
// kind: is this transport word one the gate treats as ONLINE?
//
// ⚠ Never replace a call to this with `state === 'connected'`. The gate's
// polarity is deliberately asymmetric — online unless the word is a *known*
// offline word, so a future state word leaves controls live rather than greying
// them on a guess — and an equality test inverts that ruling in the direction
// that HANGS a waiter forever on exactly the case the rule was built to
// tolerate. The word list has one owner, in Rust, and this is how TS reaches
// its verdict.
//
// The consumer is the e2e automation surface's `connection` observable
// (`#lib/e2e-automation`), which publishes the boolean beside the word so the
// harness never re-derives the list either.
export function connectionIsOnline(connectionState: string): boolean {
  return wasm().connectionIsOnline(connectionState) as boolean;
}

// The whole `admin-dns` served-cert badge. `fauna_core::format::cert_status_view` (over
// wasm) owns the state word AND which of the two mutually-exclusive sub-labels follows
// it: `(self-signed)` for the floor, or the expiry date for a trusted cert — never both,
// because a floor cert's own far-future expiry would read as reassurance on an untrusted
// cert. Web renders the text assembly and the CSS class; the decision is shared with the
// native apps over UniFFI. See `docs/goal/behavior/value-formatting.md`
// § Cert status badge.
export interface CertStatusView {
  state: LocalizedText;
  show_self_signed: boolean;
  expires_at_unix: number | null;
}
export function certStatusView(
  state: string,
  isFloor: boolean,
  notAfterUnix: number,
): CertStatusView {
  return wasm().certStatusView(state, isFloor, notAfterUnix) as CertStatusView;
}

// One `admin-dns-cert-issuance-error` line. `fauna_client_dns::cert_issuance_error_line`
// (over wasm) owns the wording — the order switch and the sanitized CA text — so web has
// none of its own; the caller passes the failure's date rendered like the cert badge's
// expiry. Paint the result as plain text (the CA's detail is third-party data), never
// `{@html}`. See `docs/goal/architecture/nest/tls-certificates.md` § Keeping the cert
// alive, *The admin sees why issuance is failing*.
export interface CertIssuanceErrorRow {
  order: 'Domain' | 'IpBridge' | null;
  detail: string;
  failed_at_unix: number;
}
export function certIssuanceErrorLine(row: CertIssuanceErrorRow, date: string): string {
  return wasm().certIssuanceErrorLine(row, date) as string;
}

// Shared `subscription-offer-status` badge label. `fauna_core::format::offer_status` +
// `offer_status_label` (over wasm) own the per-tier status derivation
// (`subscriptions.offer_status_*`, precedence Active>Pending>None) the native apps
// consume as an `OfferStatus` enum via UniFFI — so web shares the precedence + label map
// instead of its own inline `offerStatusLabel`. `statusTier` is the viewer's confirmed
// held tier (`status.get`, `null` if none); `pending` a transient post-click flag
// (`status.get` carries no pending discriminant). Web's Subscribe button is
// status-independent, so it needs only the label. Returns a `LocalizedText` the SPA
// resolves via `resolveLocalized`. See `docs/goal/ui/profile.md` § Layout & flow /
// `docs/goal/behavior/monetization.md` § Pillar 1.
export function offerStatusLabel(
  tierName: string,
  statusTier: string | null,
  pending: boolean,
): LocalizedText {
  return wasm().offerStatusLabel(tierName, statusTier ?? undefined, pending) as LocalizedText;
}

// Shared pending-bridge display name. `fauna_client_mail_settings::bridge_display_name`
// (over wasm) owns the canonical role→name map (MDA = "Mail & calendar bridge",
// MTA = "Mail bridge", unknown = "Bridge") that linux/windows already consume and
// android/apple are being migrated onto — so web stops hand-rolling its own
// `bridgeDisplayName`. Returns a `LocalizedText` the SPA resolves via
// `resolveLocalized`. See `docs/goal/architecture/apps/bridges.md` § Active bridges.
export function bridgeDisplayName(role: string): LocalizedText {
  return wasm().bridgeDisplayName(role) as LocalizedText;
}

// Shared follow display name. `fauna_client_bridges::follow_display` (over wasm)
// owns the rule — the petname if set and non-blank, else the raw external id —
// that linux, tui and android already consume, so the bridge card's follow row
// reads the same on every app. See `docs/goal/behavior/bridges.md` § Follows.
export function followDisplay(id: string, petname?: string | null): string {
  return wasm().followDisplay(id, petname ?? undefined) as string;
}

// Shared Nostr signing-mode label. `fauna_client_bridges::nostr_key_source_label`
// (over wasm) owns the canonical `generated`/`imported`/`remote`/`nip07` →
// `nostr.account.mode_*` map (unknown/placeholder → verbatim) that linux already
// consumes — so the Nostr settings page stops rendering the raw stored `mode`
// enum. `mode` is the verbatim `fauna.bridges.list` `mode` field the snapshot
// already carries. Returns a `LocalizedText` the SPA resolves via
// `resolveLocalized`. See `docs/goal/ui/nostr.md` § User actions.
export function nostrKeySourceLabel(mode: string): LocalizedText {
  return wasm().nostrKeySourceLabel(mode) as LocalizedText;
}

// Shared Nostr link-*request*-mode label — the request-mode twin of
// `nostrKeySourceLabel`. `fauna_client_bridges::nostr_link_mode_label` (over
// wasm) owns the canonical `generate`/`import`/`remote`/`nip07` → label map
// (`generate`/`import_nsec`/`nip07` keys, `remote` reusing the stored-mode
// `nostr.account.mode_remote` key) that linux/tui/android/apple/windows
// already consume — so the `nostr-link-mode` picker stops hand-writing its
// own `t.nostr.link_account.*` lookups. Returns a `LocalizedText` the SPA
// resolves via `resolveLocalized`. See `docs/goal/ui/nostr.md` § Account
// linking → *Link-mode picker labels*.
export function nostrLinkModeLabel(mode: string): LocalizedText {
  return wasm().nostrLinkModeLabel(mode) as LocalizedText;
}

// Shared unified-Bridges-page membership predicate.
// `fauna_client_bridges::is_unified_bridges_page_bridge` (over wasm) owns the
// rule — Nostr has its own dedicated page, so it's excluded from the generic
// Bridges surface even though it rides the same `fauna.bridges.list` wire.
// See `docs/goal/behavior/bridges.md` § Scope.
export function isUnifiedBridgesPageBridge(id: string): boolean {
  return wasm().isUnifiedBridgesPageBridge(id) as boolean;
}

// Why a bridge's Link control is not actionable — `null` means it IS.
// `fauna_client_bridges::link_block` (over wasm) owns the rule, so web cannot
// drift from the other six apps on what a mode-less bridge means.
// `provider_error` carries the nest's own sentence: render it verbatim, never
// swapped for the localized generic. See `docs/goal/behavior/bridges.md`
// § Errors & edge cases.
export type BridgeLinkBlock =
  | { kind: 'provider_error'; message: string }
  | { kind: 'no_applicable_mode' };

/** `bridge-action-button` (Link): blocked by the reason
 *  `bridge-link-blocked-reason` paints (`bridges.md` § Errors & edge cases,
 *  rule 4). */
export function bridgeLinkPossibility(
  linked: boolean,
  error: string | null,
  applicableModes: number,
): Possibility {
  return wasm().bridgeLinkPossibility(linked, error ?? undefined, applicableModes) as Possibility;
}

export function bridgeLinkBlock(
  linked: boolean,
  error: string | null,
  applicableModes: number,
): BridgeLinkBlock | null {
  return wasm().bridgeLinkBlock(linked, error ?? undefined, applicableModes) as
    | BridgeLinkBlock
    | null;
}

// Does one declared link mode apply on `platform`? The shared platform
// string-match (`fauna_client_bridges::mode_applies`) — lifted 2026-08-15 from
// the seven per-app copies, so web cannot drift on which scoped modes it
// renders. Web passes 'web'; its nip07 extension probe stays local (a runtime
// browser capability), ANDed after this.
export function bridgeModeApplies(modePlatform: string | undefined, platform: string): boolean {
  return wasm().bridgeModeApplies(modePlatform, platform) as boolean;
}

// A Bridges page network row's title — `"<emoji> <name>"` for a consented
// bridge app declaring a glyph, the bare name otherwise. The shared
// `fauna_client_bridges::bridge_card_title` composes it with the one
// `SourceGlyph::emoji` map (bridges.md § Coverage contract, outcome 11).
export function bridgeCardTitle(name: string, glyph: string | null | undefined): string {
  return wasm().bridgeCardTitle(name, glyph ?? undefined) as string;
}

// Which control a bridge setting's `setting_type` paints — the shared
// classifier (`fauna_client_bridges::setting_control`), so web does not
// hand-list the spellings providers use (`bool`/`boolean`/`toggle`,
// `text`/`string`). `unknown` is the read-only fallback.
export type BridgeSettingControl = 'toggle' | 'select' | 'number' | 'text' | 'unknown';
export function bridgeSettingControl(settingType: string): BridgeSettingControl {
  return wasm().bridgeSettingControl(settingType) as BridgeSettingControl;
}

// Shared mail-list member status label. `fauna_client_mail_settings::member_status_label`
// (over wasm) owns the canonical Subscribed/Unsubscribed label map that the native
// apps consume — so web stops hand-rolling its own `memberStatusBadge`. `status`
// is the serde variant-name string the members snapshot already carries. Returns a
// `LocalizedText` the SPA resolves via `resolveLocalized`. See
// `docs/goal/behavior/mail-mass-mailing.md`.
export function memberStatusLabel(status: string): LocalizedText {
  return wasm().memberStatusLabel(status) as LocalizedText;
}

// Shared mail-settings enum→badge label maps. `fauna_client_mail_settings`
// (over wasm) owns the canonical alias-kind / spam-training-label /
// spam-training-source / export-format maps the native apps consume — so web
// stops hand-rolling `kindBadge` / `labelBadge` / `sourceBadge` / `formatLabel`.
// Each arg is the serde variant-name string the matching snapshot already carries;
// each returns a `LocalizedText` the SPA resolves via `resolveLocalized`. See
// `docs/goal/behavior/{mail-aliases,mail-spam,mail-export}.md`.
/** `mail-aliases-list-item-hits` count text (`mail_aliases.hits` /
 *  `mail_aliases.hits_with_last`) as a `LocalizedText` the caller resolves via
 *  `resolveLocalized`. The last-hit `date` is passed in pre-formatted (web keeps
 *  its JS locale date — a local-tz concern); only the template is shared. Twin of
 *  native's `alias_hits_label`. */
export function aliasHitsLabel(hitCount: number, lastHitDate: string | null): LocalizedText {
  return wasm().aliasHitsLabel(hitCount, lastHitDate ?? undefined) as LocalizedText;
}

/** `mail-aliases-list-item-expires-at` text, or `null` for an alias with no
 *  expiry; the expiry date is passed in pre-formatted (the `aliasHitsLabel`
 *  split). Twin of native's `alias_expiry_label`. */
export function aliasExpiryLabel(expiresAtMs: number | null, nowMs: number, expiryDate: string): LocalizedText | null {
  return (wasm().aliasExpiryLabel(expiresAtMs ?? undefined, nowMs, expiryDate) as LocalizedText | null) ?? null;
}

/** Whether the row shows `mail-aliases-list-item-extend-button`. Twin of
 *  native's `alias_is_extendable`. */
export function aliasIsExtendable(
  kind: string,
  expiresAtMs: number | null,
  usesRemaining: number | null,
  nowMs: number,
): boolean {
  return wasm().aliasIsExtendable(kind, expiresAtMs ?? undefined, usesRemaining ?? undefined, nowMs) as boolean;
}

/** Whether saving this archive link must first ask once (it is off the user's own
 *  domains and not the link the list already stores). Twin of native's
 *  `archive_url_needs_confirm`; the add/edit sheet's Submit arms on it. */
export function archiveUrlNeedsConfirm(
  archiveUrl: string,
  savedArchiveUrl: string | null,
  localDomains: string[],
): boolean {
  return wasm().archiveUrlNeedsConfirm(archiveUrl, savedArchiveUrl ?? undefined, localDomains) as boolean;
}

export function aliasKindBadge(kind: string): LocalizedText {
  return wasm().aliasKindBadge(kind) as LocalizedText;
}
export function trainingLabelBadge(label: string): LocalizedText {
  return wasm().trainingLabelBadge(label) as LocalizedText;
}
export function trainingSourceBadge(source: string): LocalizedText {
  return wasm().trainingSourceBadge(source) as LocalizedText;
}
export function exportFormatLabel(format: string): LocalizedText {
  return wasm().exportFormatLabel(format) as LocalizedText;
}
/** The mail export confirm step's three figures over the selected mailboxes
 *  (`fauna_client_mail_settings::export_confirm_estimate`): the message total,
 *  the estimated bytes and the estimated seconds. `sealed_bytes === 0` with
 *  `messages > 0` is a nest that reports no sizes. */
export interface ExportConfirmEstimate {
  messages: number;
  sealed_bytes: number;
  secs: number;
}
export function exportConfirmEstimate(
  mailboxes: { name: string; selected: boolean; message_count: number; sealed_bytes: number }[],
): ExportConfirmEstimate {
  return wasm().exportConfirmEstimate(mailboxes) as ExportConfirmEstimate;
}
/** The shared elapsed time / time left of a mail export or import session
 *  (`fauna_client_mail_settings::transfer_timing`); a field is absent when it
 *  has no answer (no session, nothing processed yet, not running). */
export interface TransferTiming {
  elapsed_secs?: number | null;
  remaining_secs?: number | null;
}
export function transferTiming(
  startedAt: number,
  lastProgressAt: number,
  running: boolean,
  processed: number,
  total: number,
  nowSecs: number,
): TransferTiming {
  return wasm().transferTiming(startedAt, lastProgressAt, running, processed, total, nowSecs) as TransferTiming;
}
// The `mail-import` wizard's two picker vocabularies, from the same shared map
// every other app reads (`import_source_kind_label` / `import_tls_mode_label`)
// — the export twin's precedent, so a seventh app cannot hand-roll a sixth copy.
// The source picker's kinds in painted order (`fauna_client_mail_settings::
// SOURCE_KINDS`), the snapshot's `source_kind` words — never a TS copy.
export function importSourceKinds(): string[] {
  return wasm().importSourceKinds() as string[];
}
export function importSourceKindLabel(kind: string): LocalizedText {
  return wasm().importSourceKindLabel(kind) as LocalizedText;
}
export function importTlsModeLabel(mode: string): LocalizedText {
  return wasm().importTlsModeLabel(mode) as LocalizedText;
}
// The Confirm step's sum (`MailImportSnapshot::selected_totals`) — shared Rust,
// so the SPA never re-sums `message_count`.
export function importSelectedTotals(snapshot: unknown): ImportTotals {
  return wasm().importSelectedTotals(snapshot) as ImportTotals;
}

// The Source step's ordered commit-then-Connect action list
// (`fauna_client_mail_settings::connect_actions`) — tui's and linux's shared
// builder, which web's own hand-rolled TS sequence named as its model without
// ever calling. Each returned action is exactly the shape `machine.dispatch`
// already accepts (`{ SetHost: { value } }` / the `"Connect"` unit string).
export function mailImportConnectActions(
  kind: string,
  host: string,
  port: string,
  username: string,
  password: string,
): unknown[] {
  return wasm().mailImportConnectActions(kind, host, port, username, password) as unknown[];
}

// Shared mail-credential kind label. `fauna_client_mail_settings::credential_kind_badge`
// (over wasm) owns the canonical Password/Bearer label map that the native apps
// consume — so web stops hard-coding the English `'Password'`/`'Bearer token'`
// strings (it had bypassed i18n). `kind` is the serde variant-name string
// (`'Plain'` / `'OAuthBearer'`) the credential row already carries. Returns a
// `LocalizedText` the SPA resolves via `resolveLocalized`. See
// `docs/goal/behavior/mail-credentials.md`.
export function credentialKindBadge(kind: string): LocalizedText {
  return wasm().credentialKindBadge(kind) as LocalizedText;
}

// Shared mail-settings status-indicator label. `fauna_client_mail_settings::
// settings_status_label` (over wasm) owns the `SettingsStatus`(+enabled) → key
// decision the native apps consume via UniFFI — so web shares it instead of
// its own `statusLabel` ternary. `status` is the snapshot's serde `SettingsStatus`
// (`'Idle'`/`'Syncing'`/`{ RotationInProgress: { credentials_remaining } }`),
// `undefined` before hydrate (→ `Idle`, reading `status_disabled` while
// `enabled` is false). Returns a `LocalizedText` the SPA resolves via
// `resolveLocalized`. See `docs/goal/ui/mail-settings.md` § the status indicator.
export function settingsStatusLabel(status: unknown, enabled: boolean): LocalizedText {
  return wasm().settingsStatusLabel(status, enabled) as LocalizedText;
}

// `fauna_client_mail_settings::mail_usable_unbuilt` (over wasm): the mail-usable
// answer for an SPA whose mail machine failed to build — blocked with its own
// reason (`docs/goal/ui/mail-settings.md` § Errors & edge cases, the
// mail-usable gate; `mail-usable.ts`).
export function mailUsableUnbuilt(): Possibility {
  return wasm().mailUsableUnbuilt() as Possibility;
}

// `fauna_client_mail_settings::mail_usable_unread` (over wasm): the answer
// while the session's mail machine is still being built — blocked with the
// shared "checking" reason (`mail-usable.ts`).
export function mailUsableUnread(): Possibility {
  return wasm().mailUsableUnread() as Possibility;
}

// The read-state answers (`docs/goal/ui/README.md` § Offer only what is
// possible, rule 5: unknown is not possible). The read word is the one the
// page tracks its read with (`#lib/read-gate`'s `ReadWord`); the reasons
// (`common.still_loading`, `common.load_failed`, …) are the shared crates', so
// the SPA never spells them. Painted and asked again through `#lib/form-gate`.

/** `fauna_core::possibility::Possibility::from_read` — the answer a read alone
 *  gives (profile follow and block). */
export function readPossibility(read: 'pending' | 'failed' | 'resolved'): Possibility {
  return wasm().readPossibility(read) as Possibility;
}

/** `personalization-share-signals-toggle`'s answer —
 *  `fauna_client_personalization::engagement::share_signals_possibility`:
 *  blocked feed-not-ready while the tab's feed manager is not up, then the
 *  `signal_share.status` read's answer (`engagement-cues.md` § Layer B). */
export function engagementShareSignalsPossibility(
  managerReady: boolean,
  read: 'pending' | 'failed' | 'resolved',
): Possibility {
  return wasm().engagementShareSignalsPossibility(managerReady, read) as Possibility;
}

/** `personalization-clear-engagement-data-button`'s answer —
 *  `clear_engagement_possibility`: blocked while the feed manager is not up. */
export function engagementClearPossibility(managerReady: boolean): Possibility {
  return wasm().engagementClearPossibility(managerReady) as Possibility;
}

/** `member-review-remove-button`'s answer —
 *  `fauna_core::data::member_review_remove_possibility`: blocked until the
 *  tab's conversations session is up (`succession-propagation.md`
 *  § Propagation). */
export function memberReviewRemovePossibility(conversationsReady: boolean): Possibility {
  return wasm().memberReviewRemovePossibility(conversationsReady) as Possibility;
}

/** `fauna_core::possibility::Possibility::for_write` — the answer a control
 *  that WRITES what a page's own read decides gives (`admin.md` § Errors &
 *  edge cases, *Controls wait for their read*): the read's answer first, then
 *  `common.in_flight` while the control's own change is on its way (`idle`
 *  false). admin-nest's reflective read and admin-settings' tier read. */
export function writeAfterReadPossibility(
  read: 'pending' | 'failed' | 'resolved',
  idle: boolean,
): Possibility {
  return wasm().writeAfterReadPossibility(read, idle) as Possibility;
}

/** `fauna_client_features::gate_possibility` over the `featuresStatus` rows the
 *  page holds (`null` until that read answered) — the zap-signer designate and
 *  the claim redeem. A blocked reason carries a nested i18n key: paint it with
 *  `resolveLocalizedNested`. */
export function featuresGatePossibility(rows: FeatureRow[] | null, feature: string): Possibility {
  return wasm().featuresGatePossibility(rows, feature) as Possibility;
}

/** `notification-mark-read`: `fauna_client_notifications::mark_all_read_possibility`
 *  over the first read and the unread count the badge renders. */
export function notificationsMarkAllReadPossibility(
  read: 'pending' | 'failed' | 'resolved',
  unread: number,
): Possibility {
  return wasm().notificationsMarkAllReadPossibility(read, unread) as Possibility;
}

/** `notification-clear`: `fauna_client_notifications::clear_all_possibility`
 *  over the first read and the rows the page shows. */
export function notificationsClearAllPossibility(
  read: 'pending' | 'failed' | 'resolved',
  rows: number,
): Possibility {
  return wasm().notificationsClearAllPossibility(read, rows) as Possibility;
}

// The form-validity predicates (`docs/goal/ui/README.md` § Offer only what is
// possible, rule 4's form case; `feed.md`, `search.md`, `nostr.md` § Errors &
// edge cases): one shared predicate per form submit, painted and asked again
// on submit through `#lib/form-gate`. The native twins are
// `libs/fauna-ffi/src/forms.rs`.

/** `post-submit-button`: `fauna_feed::forms::post_submit_possibility`. */
export function feedPostSubmitPossibility(text: string): Possibility {
  return wasm().feedPostSubmitPossibility(text) as Possibility;
}

/** `feed-reply-submit-button`: `fauna_feed::forms::reply_submit_possibility`. */
export function feedReplySubmitPossibility(text: string): Possibility {
  return wasm().feedReplySubmitPossibility(text) as Possibility;
}

/** `create-feed`: `fauna_feed::forms::create_feed_possibility`. */
export function feedCreatePossibility(name: string): Possibility {
  return wasm().feedCreatePossibility(name) as Possibility;
}

/** `bridge-form-subscribe-button`: `fauna_feed::forms::bridge_subscribe_possibility`. */
export function feedBridgeSubscribePossibility(kind: string, uri: string): Possibility {
  return wasm().feedBridgeSubscribePossibility(kind, uri) as Possibility;
}

/** `search-submit-button`: `fauna_client_search::query_possibility`. */
export function searchQueryPossibility(query: string): Possibility {
  return wasm().searchQueryPossibility(query) as Possibility;
}

/** `nostr-link-button`: `fauna_client_bridges::link_possibility` over the
 *  picker's link-request mode and the typed fields. */
export function nostrLinkPossibility(mode: string, nsec: string, bunkerUrl: string): Possibility {
  return wasm().nostrLinkPossibility(mode, nsec, bunkerUrl) as Possibility;
}

/** `bridge-add-follow-button`: `fauna_client_bridges::bridge_forms::bridge_follow_possibility`. */
export function bridgeFollowPossibility(id: string): Possibility {
  return wasm().bridgeFollowPossibility(id) as Possibility;
}

/** `bridge-plugin-install-submit`: `fauna_client_bridges::bridge_forms::plugin_install_possibility`. */
export function bridgePluginInstallPossibility(documentUrl: string): Possibility {
  return wasm().bridgePluginInstallPossibility(documentUrl) as Possibility;
}

/** `custody-mint-button`: `fauna_client_conversations::custody_mint_possibility`
 *  over the candidates the page read (`null` before the read). */
export function custodyMintPossibility(candidates: unknown[] | null): Possibility {
  return wasm().custodyMintPossibility(candidates) as Possibility;
}

/** `custody-mint-confirm-button`: `custody_mint_confirm_possibility`. */
export function custodyMintConfirmPossibility(hostPicked: boolean): Possibility {
  return wasm().custodyMintConfirmPossibility(hostPicked) as Possibility;
}

/** `nests-add-submit-button`: `fauna_client_pair::link_input_possibility`. */
export function linkInputPossibility(raw: string): Possibility {
  return wasm().linkInputPossibility(raw) as Possibility;
}

/** `nests-forward-retry-button` / `nests-forward-discard-button`:
 *  `fauna_client_pair::forward_queue_actions_possibility` over the snapshot's
 *  `forward_queue` (absent with nothing queued). */
export function forwardQueueActionsPossibility(queue: unknown | null | undefined): Possibility {
  return wasm().forwardQueueActionsPossibility(queue ?? null) as Possibility;
}

/** `nests-custody-restore-submit-button`:
 *  `fauna_client_pair::custody_restore_submit_possibility` (blocked on a blank
 *  address). */
export function custodyRestoreSubmitPossibility(address: string): Possibility {
  return wasm().custodyRestoreSubmitPossibility(address) as Possibility;
}

/** `nests-item-unlink-button`: `LinkedNestRow::unlink_possibility` over a
 *  snapshot row (absent on the home row). */
export function linkedNestUnlinkPossibility(row: unknown): Possibility {
  return wasm().linkedNestUnlinkPossibility(row) as Possibility;
}

/** `nest-trust-blessed-toggle`: `LinkedNestRow::blessed_possibility` (absent
 *  on a pairing row). */
export function linkedNestBlessedPossibility(row: unknown): Possibility {
  return wasm().linkedNestBlessedPossibility(row) as Possibility;
}

/** `nest-trust-grant-mint-button`: `LinkedNestRow::mint_possibility` (absent
 *  with an empty mint catalog). */
export function linkedNestMintPossibility(row: unknown): Possibility {
  return wasm().linkedNestMintPossibility(row) as Possibility;
}

/** `nest-trust-grant-keep-button`: `TrustGrantRow::keep_possibility` (absent
 *  unless the grant is unattested). */
export function trustGrantKeepPossibility(grant: unknown): Possibility {
  return wasm().trustGrantKeepPossibility(grant) as Possibility;
}

/** `nest-trust-generation-restore`: `TrustGenerationRow::restore_possibility`
 *  (absent on an unreachable row). */
export function trustGenerationRestorePossibility(generation: unknown): Possibility {
  return wasm().trustGenerationRestorePossibility(generation) as Possibility;
}

/** `nest-trust-custody-revoke-button` and `custody-holder-revoke-button`:
 *  `CustodyHolderRowView::revoke_possibility` (blocked while pending). */
export function custodyHolderRevokePossibility(row: unknown): Possibility {
  return wasm().custodyHolderRevokePossibility(row) as Possibility;
}

/** `mail-add-credential-submit-button`:
 *  `fauna_client_mail_settings::add_credential_submit_possibility` (blocked on
 *  an empty PLAIN password; the display name is optional). */
export function addCredentialSubmitPossibility(kind: string, password: string): Possibility {
  return wasm().addCredentialSubmitPossibility(kind, password) as Possibility;
}

/** `mail-list-members-list-item-unsubscribe-button`:
 *  `member_unsubscribe_possibility` over the row's `status`. */
export function memberUnsubscribePossibility(status: string): Possibility {
  return wasm().memberUnsubscribePossibility(status) as Possibility;
}

/** `mail-list-members-list-item-resubscribe-button`:
 *  `member_resubscribe_possibility` over the row's `status`. */
export function memberResubscribePossibility(status: string): Possibility {
  return wasm().memberResubscribePossibility(status) as Possibility;
}

/** `mail-aliases-list-item-{disabled-toggle,edit-button,revoke-button,overflow-menu}`:
 *  `AliasView::row_controls_possibility` over a snapshot row (absent on the
 *  canonical row). */
export function mailAliasRowControlsPossibility(view: unknown): Possibility {
  return wasm().mailAliasRowControlsPossibility(view) as Possibility;
}

/** `nest-trust-mint-confirm-button`: `fauna_client_pair::mint_draft_possibility`
 *  over the picked option (`null` before one) and the holder pick. */
export function mintDraftPossibility(o: TrustMintOptionShape | null, picked: string | null): Possibility {
  return wasm().mintDraftPossibility(o, picked || undefined) as Possibility;
}

/** `fauna_client_pair::mint_holder` — the holder a mint of `o` targets, or
 *  `null` until a still-listed one is picked among several. */
export function mintHolder(o: TrustMintOptionShape, picked: string | null): string | null {
  return (wasm().mintHolder(o, picked || undefined) ?? null) as string | null;
}

/** `nostr-add-follow`: `fauna_client_bridges::add_follow_possibility`. */
export function nostrAddFollowPossibility(pubkey: string): Possibility {
  return wasm().nostrAddFollowPossibility(pubkey) as Possibility;
}

/** `nostr-zap-signer-add-btn`'s draft half:
 *  `fauna_client_bridges::zap_signer_add_possibility`. */
export function nostrZapSignerAddPossibility(pubkey: string): Possibility {
  return wasm().nostrZapSignerAddPossibility(pubkey) as Possibility;
}

/** The Nostr page's *Connected apps* (NIP-46 bunker) section, over the stored
 *  signing mode (`undefined` with no linked account):
 *  `fauna_client_bridges::connected_apps_possibility`. */
export function nostrConnectedAppsPossibility(signingMode?: string): Possibility {
  return wasm().nostrConnectedAppsPossibility(signingMode) as Possibility;
}

/** `nostr-add-relay`: `fauna_protocol::nostr_relay::add_relay_possibility`
 *  over the relays already listed and the typed draft. */
export function nostrAddRelayPossibility(existing: string[], input: string): Possibility {
  return wasm().nostrAddRelayPossibility(existing, input) as Possibility;
}

// The family, folders and profile form predicates (`family-safety.md`,
// `folders.md`, `profile.md` § Errors & edge cases) — the same rule-4 form case,
// painted and asked again on submit through `#lib/form-gate`.

/** `family-contact-add-button`: `fauna_client_family::forms::contact_add_possibility`. */
export function familyContactAddPossibility(input: string): Possibility {
  return wasm().familyContactAddPossibility(input) as Possibility;
}

/** `family-transfer-button`: `fauna_client_family::forms::transfer_possibility`
 *  (its own reason keys, never the contact-add string). */
export function familyTransferPossibility(input: string): Possibility {
  return wasm().familyTransferPossibility(input) as Possibility;
}

/** `family-policy-save-button`: `fauna_client_family::forms::policy_save_possibility`
 *  over the three screen-time cells (an empty cell is "unset"). */
export function familyPolicySavePossibility(windowStart: string, windowEnd: string, daily: string): Possibility {
  return wasm().familyPolicySavePossibility(windowStart, windowEnd, daily) as Possibility;
}

/** The Family tab gate: `fauna_client_family::forms::has_family_surface` —
 *  supervised, guarding a ward, or named on an incoming transfer. */
export function familyHasSurface(supervised: boolean, wards: number, incomingTransfers: number): boolean {
  return wasm().familyHasSurface(supervised, wards, incomingTransfers) as boolean;
}

/** `folder-follow-confirm`: `fauna_client_folders::forms::follow_possibility`
 *  (`ready` = the devices machine and the identity secret held). */
export function folderFollowPossibility(handle: string, name: string, ready: boolean): Possibility {
  return wasm().folderFollowPossibility(handle, name, ready) as Possibility;
}

/** `folder-share-confirm`: `fauna_client_folders::forms::share_possibility`
 *  (`ready` = those AND the live conversations session). */
export function folderSharePossibility(recipient: string, ready: boolean): Possibility {
  return wasm().folderSharePossibility(recipient, ready) as Possibility;
}

/** `subscription-tier-form-save`: `fauna_client_subscriptions::forms::tier_form_possibility`. */
export function subscriptionTierFormPossibility(name: string): Possibility {
  return wasm().subscriptionTierFormPossibility(name) as Possibility;
}

/** `subscription-claim-redeem-button`'s draft half:
 *  `fauna_client_subscriptions::forms::redeem_code_possibility`. */
export function subscriptionRedeemCodePossibility(code: string): Possibility {
  return wasm().subscriptionRedeemCodePossibility(code) as Possibility;
}

// The own-tier and mail gates (`docs/goal/ui/folders.md` § Errors & edge
// cases, *Own-tier and mail gates*; `docs/goal/ui/profile.md` § Errors & edge
// cases, *A tier before what sells it*): the read crosses as the page's
// `ReadWord`, so a pending or failed read answers still loading / the failure,
// never "no tier" / "no mail key". The native twins are
// `libs/fauna-ffi/src/forms.rs`.

/** `folder-paywall-tier-select`: `own_tiers_possibility`, use `Paywall`. */
export function folderPaywallPossibility(read: 'pending' | 'failed' | 'resolved', ownTiers: number): Possibility {
  return wasm().folderPaywallPossibility(read, ownTiers) as Possibility;
}

/** `subscription-claim-mint-button`: `own_tiers_possibility`, use `ClaimCode`. */
export function subscriptionClaimMintPossibility(
  read: 'pending' | 'failed' | 'resolved',
  ownTiers: number,
): Possibility {
  return wasm().subscriptionClaimMintPossibility(read, ownTiers) as Possibility;
}

/** `subscription-provider-add-button`: `own_tiers_possibility`, use
 *  `PaymentProvider` — the provider form never opens unless possible. */
export function subscriptionProviderAddPossibility(
  read: 'pending' | 'failed' | 'resolved',
  ownTiers: number,
): Possibility {
  return wasm().subscriptionProviderAddPossibility(read, ownTiers) as Possibility;
}

/** `folder-webdav-toggle`: `fauna_client_folders::webdav_provision::webdav_serve_possibility`
 *  over the mail-custody read (`holdsMsek` is read only once it resolved). */
export function folderWebdavServePossibility(
  read: 'pending' | 'failed' | 'resolved',
  holdsMsek: boolean,
): Possibility {
  return wasm().folderWebdavServePossibility(read, holdsMsek) as Possibility;
}

/** `wizard-next-button`: the folders machine's `wizard_next_possibility` over
 *  the wizard snapshot the Devices machine handed the page. */
export function folderWizardNextPossibility(wizard: WizardSnapshot): Possibility {
  return wasm().folderWizardNextPossibility(wizard) as Possibility;
}

/** `folder-add-button`: the folders machine's `folder_add_possibility` over
 *  whether the devices machine is held ("still loading" until then). Throws
 *  until `ensureWasm()` resolves — ask it through `#lib/form-gate`'s
 *  `askPossibility`. */
export function folderAddPossibility(machineReady: boolean): Possibility {
  return wasm().folderAddPossibility(machineReady) as Possibility;
}

/** `folder-member-remove-button`: the folders machine's
 *  `folder_member_remove_possibility` over the set's roster channel id (`null`
 *  while none is known — blocked with its reason). */
export function folderMemberRemovePossibility(channelId: string | null): Possibility {
  return wasm().folderMemberRemovePossibility(channelId ?? undefined) as Possibility;
}

/** `folder-leave-button` on a member row: the folders machine's
 *  `folder_leave_possibility` over the row's MLS group id (absent without one). */
export function folderLeavePossibility(mlsGroupId: string | null): Possibility {
  return wasm().folderLeavePossibility(mlsGroupId ?? undefined) as Possibility;
}

/** `folder-destination-attach-button`: the shared
 *  `folder_destination_attach_button_possibility` over the row's destination
 *  read, the places it answered and the attach select's pick. */
export function folderDestinationAttachButtonPossibility(
  read: 'pending' | 'resolved' | 'failed',
  places: readonly FolderDestinationPlace[],
  selection: string,
): Possibility {
  return wasm().folderDestinationAttachButtonPossibility(read, places, selection) as Possibility;
}

/** `wizard-create-button`: the folders machine's `wizard_create_possibility`. */
export function folderWizardCreatePossibility(wizard: WizardSnapshot): Possibility {
  return wasm().folderWizardCreatePossibility(wizard) as Possibility;
}

// Web-content authoring view projections — `fauna_client_web::subdomain_view` +
// `fauna_core::web::apex_url` over wasm. The reserved-label rule + the
// `<handle>.<domain>` / apex URLs live in shared Rust (one source of truth with
// the nest's routing), so the web-settings + admin-web pages never re-derive them
// (priority #2). The native twin is `fauna-ffi`'s `webSubdomainView`/`webApexView`.
// See `docs/goal/behavior/web-content-hosting.md` § Admin apex hosting /
// § Published-post management.
export type SubdomainDisabledReason = 'NoHandle' | 'ReservedLabel' | 'NoServingDomain';
export interface SubdomainView {
  enabled: boolean;
  /** The live `https://<handle>.<domain>/` URL, or `null` when it can't serve
   *  (see `disabled_reason`). */
  url: string | null;
  disabled_reason: SubdomainDisabledReason | null;
}

/** The `web-settings` subdomain-toggle render state for `(enabled, handle, domain)`.
 *
 *  ⚠ `domain` MUST be the nest's own serving domain (`webServingDomain` on the
 *  RPC client), never the identity store's cached sign-in `domain`: that value
 *  is the `"localhost"` placeholder on a domainless nest, and `<handle>.localhost`
 *  is exactly the host the nest's resolver never strips. */
export function webSubdomainView(
  enabled: boolean,
  handle: string | null,
  domain: string,
): SubdomainView {
  return wasm().webSubdomainView(enabled, handle ?? undefined, domain) as SubdomainView;
}

/** The `https://<domain>/` URL the apex serves at, for the `admin-web` info line. */
export function webApexUrl(domain: string): string {
  return wasm().webApexUrl(domain) as string;
}

/** The `admin-web-apex-info` line (`fauna_client_web::apex_info_text`): where
 *  the apex serves, or why there is no address — never `https:///`. */
export function webApexInfoText(domain: string): LocalizedText {
  return wasm().webApexInfoText(domain) as LocalizedText;
}

/** `web-settings-subdomain-toggle`'s answer
 *  (`fauna_client_web::subdomain_toggle_possibility`): not enabled before the
 *  read resolves, absent on a nest with no serving domain, blocked with the
 *  step on no or a reserved handle; switching off is always possible. */
export function webSubdomainTogglePossibility(
  read: 'pending' | 'failed' | 'resolved',
  view: SubdomainView | null,
): Possibility {
  return wasm().webSubdomainTogglePossibility(read, view ?? null) as Possibility;
}

// ── Published-post management: the link surface (web-content-hosting.md
//    § Published-post management) — shared by the `web-settings`
//    Published-posts section and the feed ⋯-overflow verbs. ────────────────

export type SiteLinkDisabledReason =
  | 'SubdomainDisabled'
  | 'NoHandle'
  | 'ReservedLabel'
  | 'NoServingDomain';
export interface SiteLinkView {
  /** The serving origin with a trailing slash, or `null` — see `disabled_reason`. */
  origin: string | null;
  disabled_reason: SiteLinkDisabledReason | null;
}

/** Resolve the origin a creator's copy-link affordances should build on —
 *  active custom domain beats an enabled subdomain
 *  (`fauna_client_web::site_link_view`). `domains` is `webDomainGet`'s reply,
 *  passed straight through. */
export function webSiteLinkView(
  domains: Array<{ domain: string; status: string }>,
  subdomainEnabled: boolean,
  handle: string | null,
  domain: string,
): SiteLinkView {
  return wasm().webSiteLinkView(domains, subdomainEnabled, handle ?? undefined, domain) as SiteLinkView;
}

/** Both published-post copy buttons' answer
 *  (`fauna_client_web::site_link_copy_possibility`) over a `webSiteLinkView`. */
export function webSiteLinkCopyPossibility(link: SiteLinkView): Possibility {
  return wasm().webSiteLinkCopyPossibility(link) as Possibility;
}

/** The public page URL for a published post — the *Copy web link* value. */
export function webPostPageUrl(origin: string, slug: string): string {
  return wasm().webPostPageUrl(origin, slug) as string;
}

/** The full-access URL for a minted paywall link — the *Copy paywall link*
 *  value. `path` must be the mint reply's own `path`, never a client-rebuilt one. */
export function webTokenedUrl(origin: string, path: string, token: string): string {
  return wasm().webTokenedUrl(origin, path, token) as string;
}

/** The "your posts have no public address, and here's why" line for a
 *  `SiteLinkView` with no origin — resolve via `resolveLocalized`. */
export function webDisabledReasonText(reason: SiteLinkDisabledReason | null): LocalizedText {
  return wasm().webDisabledReasonText(reason ?? undefined) as LocalizedText;
}

// Shared recipient-input classification. `fauna_core::resolve::classify_recipient`
// (over wasm) returns a flat `[kind, actorId, user, domain]` array; this wraps it in a
// named, discriminated object so `resolve.ts` shares the 64-hex actor-id check + the
// `user@domain` handle split with android/linux instead of re-implementing them. A bare
// localpart is a `handle` with an empty `domain`, which `findUser` reads as the home nest.
export type RecipientClassification =
  | { kind: 'actor_id'; actorId: string }
  | { kind: 'handle'; user: string; domain: string }
  | { kind: 'invalid' };

export function classifyRecipient(input: string): RecipientClassification {
  const [kind, actorId, user, domain] = wasm().classifyRecipient(input) as string[];
  switch (kind) {
    case 'actor_id':
      return { kind: 'actor_id', actorId };
    case 'handle':
      return { kind: 'handle', user, domain };
    default:
      return { kind: 'invalid' };
  }
}

// NIP-23 article Markdown → HTML, via the shared `fauna_core::markdown` parser (over
// wasm), so web renders the same Markdown subset the native apps parse from the same
// crate instead of maintaining its own converter. See `docs/goal/ui/feed.md` § Article.
export function markdownToHtml(md: string): string {
  return wasm().markdownToHtml(md) as string;
}

// Markdown body → the shared semantic `RenderDocument` (`fauna_core::render::markdown_to_document`
// over wasm). The Feed page paints a post body through the SAME `documentToHtml` walker the
// Conversations page uses (render-model.md § D6); the snapshot's `PostSummary.document` is the
// preview document, and this produces a document from the longer decoded body web augments with.
export function markdownToDocument(md: string): RenderDocument {
  return wasm().markdownToDocument(md) as RenderDocument;
}

// Whether a `RenderDocument` carries ≥1 un-revealed remote image — the `load-remote-content-button`
// gate (`fauna_core::render::RenderDocument::has_blocked_remote_images` over wasm; render-model.md
// § D3/§ D4). The browser twin of the native UniFFI `render_document_has_blocked_remote_images`
// face (linux native / windows UniFFI), so the reveal-gate walk (a body `RemoteImage`, or a
// `Resolved` link-preview og:image at any nesting depth) is single-sourced across all 7 apps
// instead of re-walked in TS. Callers guard `undefined` before calling (see `documentHasBlockedRemoteImages`).
export function renderDocumentHasBlockedRemoteImages(doc: RenderDocument): boolean {
  return wasm().renderDocumentHasBlockedRemoteImages(doc) as boolean;
}

// The folded feed quote-post embed, or null (`fauna_core::render::RenderDocument::quoted_post`
// over wasm; render-model.md § D6). The browser twin of the native UniFFI
// `render_document_quoted_post` face. Also the fire-once guard for `resolveQuotedPost`: fire only
// while the post has a `quoted_post_id` and this is null, so the manager's idempotent re-emit
// settles instead of driving a render loop.
// `None` crosses `serde_wasm_bindgen` as `undefined`, not `null` (same as
// `renderDocumentFirstImageHash` below, whose generated `.d.ts` says so outright) — normalize so
// the declared type is honest and callers can compare against one absent value.
export function renderDocumentQuotedPost(doc: RenderDocument): QuotedPostEmbed | null {
  return (wasm().renderDocumentQuotedPost(doc) as QuotedPostEmbed | null | undefined) ?? null;
}

// The content hash of the first trusted `Image` block, or null
// (`fauna_core::render::RenderDocument::first_image_hash` over wasm; render-model.md § D6) — the
// feed's lazily-resolved media, folded in by `resolve_media`. Only the hash crosses: the shared
// model deliberately carries no byte loader (the async-byte-load-stays-client idiom), so the page
// paints `post-image` through its own blob loader. The browser twin of the native UniFFI
// `render_document_first_image_hash` face.
export function renderDocumentFirstImageHash(doc: RenderDocument): string | null {
  return (wasm().renderDocumentFirstImageHash(doc) as string | null | undefined) ?? null;
}

// The content hash of the first trusted `Video` block, or null
// (`fauna_core::render::RenderDocument::first_video_hash` over wasm) — the twin of
// `renderDocumentFirstImageHash`, painted as `video-thumbnail` through the page's own blob
// loader. The browser twin of the native UniFFI `render_document_first_video_hash` face.
export function renderDocumentFirstVideoHash(doc: RenderDocument): string | null {
  return (wasm().renderDocumentFirstVideoHash(doc) as string | null | undefined) ?? null;
}

// Every `ProxiedImage` block in body order as `{path, alt}` records
// (`fauna_core::render::RenderDocument::proxied_images` over wasm; render-model.md § D6c) — a
// bridged post's own pictures, each a nest-relative path the page fetches with its authenticated
// `fetch`. The browser twin of the native UniFFI `render_document_proxied_images` face.
export function renderDocumentProxiedImages(doc: RenderDocument): { path: string; alt: string }[] {
  return (wasm().renderDocumentProxiedImages(doc) as { path: string; alt: string }[] | undefined) ?? [];
}

// The `{path, alt}` a post's `post-image` slot paints when it is a bridged picture — the first
// `ProxiedImage` of a post with no blob image, else null
// (`fauna_core::render::RenderDocument::proxied_post_image_ref` over wasm; render-model.md § D6c).
// The browser twin of the native UniFFI `render_document_proxied_post_image` face.
export function renderDocumentProxiedPostImage(doc: RenderDocument): { path: string; alt: string } | null {
  return (wasm().renderDocumentProxiedPostImage(doc) as { path: string; alt: string } | null | undefined) ?? null;
}

// Every trusted media block (`Image` / `Video` / `ProxiedImage` / `ProxiedVideo`) in body order
// (`fauna_core::render::RenderDocument::media_blocks` over wasm) — what web paints its media
// row from, since web renders EVERY attachment (the richest existing pattern, priority #4).
export function renderDocumentMediaBlocks(doc: RenderDocument): RenderBlock[] {
  return (wasm().renderDocumentMediaBlocks(doc) as RenderBlock[] | undefined) ?? [];
}

// The urls of link previews still `Resolving`, in body order
// (`fauna_core::render::RenderDocument::resolving_link_preview_urls` over wasm;
// render-model.md § D4) — fire `resolveLinkPreview` for each. Fire-once by construction: a
// resolved block no longer yields its url. The browser twin of the native UniFFI
// `render_document_resolving_link_preview_urls` face.
export function renderDocumentResolvingLinkPreviewUrls(doc: RenderDocument): string[] {
  return wasm().renderDocumentResolvingLinkPreviewUrls(doc) as string[];
}

// The `Resolved` link previews, in body order (`fauna_core::render::RenderDocument::resolved_link_previews`
// over wasm; render-model.md § D4) — one `link-preview-card` per entry. The og:image is
// reveal-gated: paint `image_hash` only when `revealed` (the D3 twin). The browser twin of the
// native UniFFI `render_document_resolved_link_previews` face.
export function renderDocumentResolvedLinkPreviews(doc: RenderDocument): ResolvedLinkPreview[] {
  return wasm().renderDocumentResolvedLinkPreviews(doc) as ResolvedLinkPreview[];
}

// Every link preview in body order with its state name — `resolving` / `resolved` /
// `failed`, whatever the state (`fauna_core::render::RenderDocument::link_previews` over
// wasm; render-model.md § D4). The e2e state dump publishes it as
// `data.feed.posts[].link_previews`, so a test can tell a FAILED preview (no card, for
// good) from one still resolving (no card, yet). The browser twin of the native UniFFI
// `render_document_link_previews` face.
export interface LinkPreviewState {
  url: string;
  state: string;
}

export function renderDocumentLinkPreviews(doc: RenderDocument): LinkPreviewState[] {
  return (wasm().renderDocumentLinkPreviews(doc) as LinkPreviewState[]) ?? [];
}

// Compose-toolbar inline-style wrap, shared with the native toolbars
// (`fauna_core::markdown::wrap_selection` over wasm): keeps a selection's edge
// whitespace OUTSIDE the markers so a double-click word-selection's trailing space
// doesn't produce `*italic *` and collide into `*italic ***bold**`. Returns the
// replacement for the selected region plus the pieces to re-select the wrapped core
// (`beforeCore` = leading whitespace + opening marker). Empty selection wraps the
// placeholder.
export function wrapMarkdownSelection(
  selected: string,
  prefix: string,
  suffix: string,
  placeholder: string,
): { replacement: string; beforeCore: string; core: string } {
  const [replacement, beforeCore, core] = wasm().wrapMarkdownSelection(
    selected,
    prefix,
    suffix,
    placeholder,
  ) as string[];
  return { replacement, beforeCore, core };
}

// Compose-field inline-styling decoration map — the styled-content + marker byte
// ranges over the RAW compose source, from the shared `fauna_core::markdown::decoration_map`
// (over wasm). The same inline scanner feeds `markdownToHtml`, so the compose preview and
// the sent message never disagree on what is styled. `#lib/markdown-decorations` converts
// these byte ranges to UTF-16 CodeMirror positions for the `MarkdownEditor` applier (the
// web twin of linux's `gtk::TextTag` applier / the native FFI `FfiMdDecoration`).
// See `docs/goal/ui/conversations.md` § Compose-field inline markdown styling.
export function decorationMap(src: string): MdDecoration[] {
  return wasm().decorationMap(src) as MdDecoration[];
}

// Notes editor caret-edge reveal set — the inline-emphasis marker byte ranges to UN-HIDE
// for a caret at byte offset `caret`, from the shared `fauna_core::markdown::inline_reveal_ranges`
// (over wasm). A markers-never-shown (Notes) editor conceals every marker `decorationMap`
// returns and reveals only these (the run the caret is in) so its raw markdown can be edited;
// structural block markers are never returned. One shared policy so web + native can't drift
// on which markers reveal. `#lib/markdown-decorations` maps the byte ranges to UTF-16 positions.
export function inlineRevealRanges(src: string, caret: number): MdRevealRange[] {
  return wasm().inlineRevealRanges(src, caret) as MdRevealRange[];
}

// Compose hide-by-default marker treatment (over `fauna_core::markdown::compose_decoration_plan`)
// — which inline markers to conceal vs which to dim, for a caret at byte offset `caret`. The
// inline/structural split + the caret-edge reveal decision are shared Rust (one policy for web +
// native — priority #2; design tracked internally); the web only
// converts the byte ranges to UTF-16 + styles content from `decorationMap` (see `#lib/notes-editor`
// `composeMarkPlan`).
export function composeDecorationPlan(src: string, caret: number): ComposeMarkerPlan {
  return wasm().composeDecorationPlan(src, caret) as ComposeMarkerPlan;
}

// Compose "show markers" (dimmed live-preview) mode reveal policy (over
// `fauna_core::markdown::compose_show_markers_dim_ranges`) — the marker byte ranges to DIM for
// a caret at byte offset `caret`: every inline-emphasis/structural marker whose source line
// differs from the caret's line (markers on the caret's line are revealed, i.e. absent here).
// Replaces `#lib/markdown-decorations`' hand-rolled `caretLine`/`lineOfUtf16` marker filter —
// one shared caret-line rule for web + native (windows/android/linux already consume it). See
// `docs/goal/ui/conversations.md` § the compose "show markers" (dim) mode.
export function composeShowMarkersDimRanges(src: string, caret: number): MdRevealRange[] {
  return wasm().composeShowMarkersDimRanges(src, caret) as MdRevealRange[];
}

/** `{ token, label }` for the `recipient-resolve-status` element — `token` drives
 *  `data-state`; `label` is `null` for idle (renders empty). */
export interface ResolveStatusView {
  token: string;
  label: LocalizedText | null;
}

// Shared recipient-picker resolve status.
// `fauna_conversations::compose::recipient_resolve_status_from_variant` (over wasm) owns
// the state→(token, label) map that all five apps hand-rolled and drifted on (apple's
// share-sheet copy covered only 3 arms, blanking a resolved/not-found status). Pass the
// compose snapshot's `resolve_state` serde variant name verbatim (`"Resolved"`,
// `"NotFound"`, …); an unknown/absent value degrades to idle, never a false state. The
// status line's styling stays web-local. See `docs/goal/ui/conversations.md`
// § Errors & edge cases.
export function recipientResolveStatus(state: string | undefined): ResolveStatusView {
  return wasm().recipientResolveStatus(state) as ResolveStatusView;
}

// Shared thread-list sort cycle. `fauna_conversations::snapshot::next_sort_order_from_variant`
// (over wasm) owns the canonical latest-activity → oldest-first → unread → latest-activity
// advance, so the SPA never enumerates the orders itself (a 2-way ternary previously left
// `Unread` unreachable). Pass the snapshot's `sort` serde variant name verbatim; an
// unknown/absent value restarts the cycle at the default. See `docs/goal/ui/conversations.md`
// § Where logic lives → the Thread-list sort cycle.
export function nextSortOrder(current: string | undefined): string {
  return wasm().nextSortOrder(current) as string;
}

// The order in force, named — `SortOrder::label` over wasm, a `LocalizedText` for
// `resolveLocalized`. Pass the snapshot's `sort` serde variant name verbatim; an
// unknown/absent value reads as the default order. `conversation-sort` paints it as its
// tooltip so a cycle names the value in force (e2e-systematic-ui-walks.md, layer (c)).
export function sortOrderLabel(current: string | undefined): { key: string; args?: Record<string, string> } {
  return wasm().sortOrderLabel(current) as { key: string; args?: Record<string, string> };
}

// The reaction quick-set, in the one shared order — `fauna_conversations::QUICKSET_EMOJIS`
// over wasm, the twin of the UniFFI face the native apps read. Web used to re-type the six
// emoji in `conversations/+page.svelte`; the ORDER is a cross-app contract
// (`dm-reaction-option` is indexed, so an e2e tapping index 0 asserts 👍 everywhere), and a
// hand-kept copy had nothing to catch it drifting. See `docs/goal/ui/conversations.md`
// § Reactions & message delete.
export function quicksetEmojis(): string[] {
  return wasm().quicksetEmojis() as string[];
}

// The fuller picker's twenty-emoji shortcut grid, in the shared order —
// `fauna_conversations::MORE_GRID_EMOJIS` over wasm, the list windows reads over UniFFI.
// The picker WIDGET is per-platform glue (a free-entry field on web); the list beside it
// is not (`docs/goal/ui/conversations.md` § Reactions & message delete → *Rendering /
// picker glue*).
export function moreGridEmojis(): string[] {
  return wasm().moreGridEmojis() as string[];
}

// Settings → Encryption's read-only low flag — the shared
// `fauna_conversations::keypackages_low` (`direct-messages.md` § Key Package
// Management: fewer than five, a display flag only, never an auto-mint
// trigger), the SAME predicate tui and linux call directly, so the SPA carries
// no threshold literal of its own.
export function keypackagesLow(count: number): boolean {
  return wasm().keypackagesLow(count) as boolean;
}

// ── The room model's render mappings (`ui/conversations.md` § Element IDs) ──
//
// Over `fauna_conversations::room`'s twins — the SAME mappings tui and linux
// call directly and apple/android/windows reach through UniFFI, so the SPA
// hand-types no token, label or choice list (priority #2). Each takes the
// serde spelling the thread state already carries (`"EndToEnd"`, `"Owner"`,
// …), so a caller feeds back what it just read off `detail.room`.
export interface RoomEditorChoice {
  token: string;
  label: string;
}

// `thread-room-class` / `recipient-picker-class`'s sentence.
export function roomClassLabel(klass: string): string {
  return wasm().roomClassLabel(klass) as string;
}

// …and its driver-facing `class` attribute (`end-to-end` / `community` /
// `transport-only`).
export function roomClassAttrToken(klass: string): string {
  return wasm().roomClassAttrToken(klass) as string;
}

// `conversation-guardian-state`'s text on a bridged room…
export function guardianStateLabel(state: string): string {
  return wasm().guardianStateLabel(state) as string;
}

// …and its driver-facing `state` attribute (`held` / `blocked`).
export function guardianStateAttrToken(state: string): string {
  return wasm().guardianStateAttrToken(state) as string;
}

// `thread-member-chip[i]`'s `role` attribute (`owner` / `admin` / `member`).
export function roomRoleAttrToken(role: string): string {
  return wasm().roomRoleAttrToken(role) as string;
}

// `thread-member-chip[i]`'s text: the display name plus the localized
// owner/admin mark on a governed room. `null` role → the bare display name.
export function roomMemberChipText(display: string, role: string | null): string {
  return wasm().roomMemberChipText(display, role) as string;
}

// The `fauna_conversations::ThreadControl` set: every thread and room control
// a role or the rail decides (`ui/conversations.md` § Errors & edge cases →
// *Controls this person can never use*).
export type ThreadControl =
  | 'invite'
  | 'remove_member'
  | 'set_policy'
  | 'appoint_admins'
  | 'transfer_ownership'
  | 'leave_room'
  | 'local_remove'
  | 'subject';

// `ThreadCapabilities::possibility(control, my_role)`: the one answer the
// paint and the handler both ask for a role- or rail-gated control.
// `capabilities` is the thread detail's `capabilities`, `myRole` the room's
// `my_role` (`null`/`undefined` on a policy-less thread). No capabilities (no
// detail read yet) → absent: nothing is offered on a guess.
export function threadControlPossibility(
  capabilities: unknown,
  control: ThreadControl,
  myRole: string | null | undefined,
): Possibility {
  if (!capabilities) return { state: 'absent' };
  return wasm().threadControlPossibility(capabilities, control, myRole ?? null) as Possibility;
}

// `ThreadCapabilities::send_possibility`: whether the reply bar
// (`dm-text-field`, `dm-send-button`) can send now — blocked by the room
// notice's own sentence (`conversations.unified.room_notice_bridge_disconnected`)
// when the rail cannot take a send. `capabilities` is the thread detail's
// `capabilities` as the snapshot ships it.
export function threadSendPossibility(capabilities: unknown): Possibility {
  return wasm().threadSendPossibility(capabilities) as Possibility;
}

// The `fauna_conversations::NewThreadControl` set: the new-thread composer's
// controls whose possibility follows the recipient (`ui/conversations.md`
// § Errors & edge cases → *The new-thread composer offers only what it can
// send*): `dm-send-button`, `attachment-button`, `topic-toggle-button`.
export type NewThreadControl = 'send' | 'attach' | 'topic';

// `new_thread_possibility(compose, control)`: the one answer the paint and the
// handler both ask for a new-thread composer control. `compose` is the
// snapshot's `new_thread_compose` (`null`/`undefined` with no composer open →
// absent).
export function newThreadControlPossibility(
  compose: unknown,
  control: NewThreadControl,
): Possibility {
  return wasm().newThreadControlPossibility(compose ?? null, control) as Possibility;
}

// `room-join-rule-select`'s options, in the one order all seven editors offer.
export function roomJoinRuleEditorChoices(): RoomEditorChoice[] {
  return wasm().roomJoinRuleEditorChoices() as RoomEditorChoice[];
}

// `room-history-policy-select`'s options, likewise.
export function roomHistoryPolicyEditorChoices(): RoomEditorChoice[] {
  return wasm().roomHistoryPolicyEditorChoices() as RoomEditorChoice[];
}

// The draft's staged rule/policy as the token its picker round-trips. A native
// app reads the draft's field as a typed enum and maps it with its own twin;
// the SPA reads the same field off the serialized draft and maps it here, so
// neither hand-types a token.
export function roomJoinRuleToken(rule: string): string {
  return wasm().roomJoinRuleToken(rule) as string;
}

export function roomHistoryPolicyToken(policy: string): string {
  return wasm().roomHistoryPolicyToken(policy) as string;
}

// The class of the room the new-thread picker is about to create, or `null`
// before the first chip is committed (`recipient-picker-class`).
export function roomProspectiveClass(
  chips: unknown[],
  includeHomeNest: boolean,
): string | null {
  return wasm().roomProspectiveClass(chips, includeHomeNest) as string | null;
}

// `thread-room-notice`: which standing notice (if any) the room states, from
// the four facts the projected room carries — the shared
// `RoomNotice::for_facts`, so no app re-decides precedence.
export function roomNoticeFor(
  awaitingKey: boolean,
  severanceOwed: boolean,
  moderationUnverified: boolean,
  bridgeDisconnected: boolean,
): string | null {
  return wasm().roomNoticeFor(
    awaitingKey,
    severanceOwed,
    moderationUnverified,
    bridgeDisconnected,
  ) as string | null;
}

// …its text, and its driver-facing `state` attribute
// (`moderation-unverified` / `awaiting-key`).
export function roomNoticeLabel(notice: string): string {
  return wasm().roomNoticeLabel(notice) as string;
}

export function roomNoticeAttrToken(notice: string): string {
  return wasm().roomNoticeAttrToken(notice) as string;
}

// `room-invitation[i]`'s sentence off a snapshot `room_invitations` entry, and
// `room-pending-invite[i]`'s off a `room.pending_invites` entry.
export function roomInvitationText(invitation: unknown): string {
  return wasm().roomInvitationText(invitation) as string;
}

export function roomPendingInviteText(invite: unknown): string {
  return wasm().roomPendingInviteText(invite) as string;
}

// Whether a community room may name a labeler of this artifact kind — the
// filter over the catalog before a `room-labeler-toggle` row is painted.
export function roomMayNameLabelerKind(kind: string): boolean {
  return wasm().roomMayNameLabelerKind(kind) as boolean;
}

// Notes editor block model (over `fauna_core::notes`) — the substrate-agnostic editor layer
// the Notes WYSIWYG surface binds to. `parseNote` (markdown buffer → blocks) and `serializeNote`
// (blocks → markdown buffer) are the Fork-1 lowering's ends; `applyStructuralGesture` is the
// pure bullets-first gesture engine (Enter/Tab/Shift-Tab/Backspace/checkbox); `applyEdits` is
// the Fork-1 reference lowering of the edits it returns. One shared policy for all 7 apps
// (priorities #1/#2). See `#lib/notes` for the model types + the design spec.
export function parseNote(md: string): NoteDocument {
  return wasm().parseNote(md) as NoteDocument;
}

/** `fauna_core::notes::note_line_map` — the per-buffer-line structural projection (byte offsets;
 *  `mapNoteLines` in `#lib/notes-editor` remaps to CodeMirror UTF-16). `blocks` is the array
 *  `parseNote` returns. The shared structural derivation (code folding, checkbox indexing,
 *  ordered-list numbering, prefix range) every app's Notes view turns into chrome + per-line
 *  styling — computed once, never per client (priority #2). */
export function noteLineMap(value: string, blocks: Block[]): WasmNoteLine[] {
  return wasm().noteLineMap(value, blocks) as WasmNoteLine[];
}

/** `fauna_core::notes::caret_to_block_caret` — map a whole-buffer UTF-8 **byte** caret to a shared
 *  `{block, offset}` `BlockCaret` (or `null` for an empty buffer). The block lookup / prefix skip /
 *  code-body accumulation is shared Rust; web converts CodeMirror's UTF-16 caret to a byte offset
 *  first (`utf16ToByte` — the only seam web keeps). `blocks` is the `parseNote` array. */
export function caretToBlockCaret(value: string, blocks: Block[], caretByte: number): BlockCaret | null {
  return wasm().caretToBlockCaret(value, blocks, caretByte) as BlockCaret | null;
}

/** `fauna_core::notes::block_caret_to_byte` — the inverse: map a shared `BlockCaret` (e.g. a
 *  gesture's returned caret) back to a whole-buffer UTF-8 **byte** offset against the post-gesture
 *  `(value, blocks)`. Web converts the byte offset back to a CodeMirror UTF-16 caret at the seam. */
export function blockCaretToByte(value: string, blocks: Block[], caret: BlockCaret): number {
  return wasm().blockCaretToByte(value, blocks, caret) as number;
}

export function serializeNote(doc: NoteDocument): string {
  return wasm().serializeNote(doc) as string;
}

export function applyStructuralGesture(
  doc: NoteDocument,
  caret: BlockCaret,
  gesture: StructuralGesture,
  newId: BlockId,
): GestureResult {
  return wasm().applyStructuralGesture(doc, caret, gesture, newId) as GestureResult;
}

export function applyEdits(doc: NoteDocument, edits: BlockEdit[]): NoteDocument {
  return wasm().applyEdits(doc, edits) as NoteDocument;
}

// Markdown → HTML for an **untrusted inbound** body (mail / DM): remote `![]()` images
// render BLOCKED — emitted as `<img data-remote-src=… class="blocked-remote-image">` with
// no `src`, so the browser issues no request (the privacy perimeter; html-mail.md
// § Security & privacy). Use this — not `markdownToHtml` (fetch mode) — for the
// conversations bubble; a per-message reveal re-renders that one message in fetch mode.
export function markdownToHtmlBlocked(md: string): string {
  return wasm().markdownToHtmlBlocked(md) as string;
}

// How many blocked remote images a body carries — gates the per-message
// `load-remote-content-button` (shown iff `> 0` and not yet revealed). Same shared count
// the blocked renderer emits, so the button and the placeholders agree by construction.
export function countRemoteImages(md: string): number {
  return wasm().countRemoteImages(md) as number;
}

// A raw `TypedAddress` (the externally-tagged snapshot object) → its canonical
// per-rail display string, via the shared `fauna_conversations::TypedAddress::display`
// (over wasm). The wasm twin of the native FFI `typedAddressDisplay`
// (windows/android/apple) + linux's direct `.display()` — so web's conversations
// page stops carrying its own variant→string switch (priority #2/#4). See
// `docs/goal/ui/conversations.md` § Where logic lives.
export function typedAddressDisplay(addr: unknown): string {
  return wasm().typedAddressDisplay(addr) as string;
}

// The `dm-message-warmup-deferred` line for a sent mail the fresh-IP warm-up
// holds (`MessageSnapshot.warmup_hold`; mail-deliverability.md § Enforcement at
// submission time): the shared wording and queue count over wasm
// (`fauna_conversations::message::warmup_deferred_text_at`), with only the
// release time formatted here in the browser's local clock — wasm has no
// timezone database (the native apps call the `local-clock` twin). `null` once
// the release has come.
export function warmupDeferredText(hold: { release_at_secs: number }): string | null {
  return (
    (wasm().warmupDeferredTextAt(
      hold,
      Math.floor(Date.now() / 1000),
      localTimestamp(hold.release_at_secs * 1000),
    ) as string | undefined) ?? null
  );
}

// Identity-import field parsing (a bare 64-hex secret, the `fauna://identity?secret=&handle=`
// query form, or the iOS colon form) via the shared `fauna_core::identity_qr` parser (over
// wasm), shared with iOS/android instead of hand-rolled per client. Returns `null` on a
// parse failure (empty array from the wasm face).
export function parseIdentityImport(input: string): { secret: string; handle: string | null } | null {
  const parts = wasm().parseIdentityImport(input) as string[];
  if (parts.length === 0) return null;
  const [secret, handle] = parts;
  return { secret, handle: handle && handle.length > 0 ? handle : null };
}

// Register the SPA's aftermath progress callback for LEG 3, the `__mls` re-seal
// (succession-aftermath.md § Re-key scope, the BackupKey corpus row).
//
// Separate from `runSuccessionAftermath`'s callback parameter, which carries the other
// five legs, purely because of WHEN leg 3 reports: it is a barrier inside the
// conversations replica's own load, so the sink must be in place before that plane is
// built — earlier than the post-auth pass runs. Same `(leg, line | null) => void` shape,
// and it files under `mlsReseal`, so the SPA keeps ONE progress channel for all six.
//
// Pass `undefined` to clear it.
export function setMlsResealSink(
  onProgress: ((leg: string, line: LocalizedText | null) => void) | undefined,
): void {
  wasm().setMlsResealSink(onProgress);
}

// The export half of the same loop: build exactly the URI `parseIdentityImport` accepts, so
// export → scan → import is closed end-to-end. A handle-less client writes the bare secret
// form (settings.md § Identity export). Note the JS name is snake_case — the Rust export
// carries no `js_name`, unlike the two QR faces below.
export function identityQrEncode(secretHex: string, handle?: string | null): string {
  return wasm().identity_qr_encode(secretHex, handle ?? undefined) as string;
}

// A QR code as a square, row-major grid of dark/light modules — `modules[y * size + x]`.
// The shared `fauna_core::qr_matrix` encoder (over wasm), the SAME one the five native
// apps call over UniFFI: the SPA paints the grid itself rather than pulling a JS QR
// library, so there is one encoder for six apps (priorities #1/#2).
//
// The grid carries NO quiet zone — pad by `qrQuietZoneModules()` on all four sides when
// drawing, or scanners refuse the code.
export interface QrMatrix {
  size: number;
  modules: boolean[];
}

export function qrMatrix(data: string): QrMatrix {
  return wasm().qrMatrix(data) as QrMatrix;
}

// The mandatory quiet-zone margin, in modules — the shared
// `fauna_core::qr_matrix::QUIET_ZONE_MODULES`, so the SPA doesn't hard-code its own `4`.
export function qrQuietZoneModules(): number {
  return wasm().qrQuietZoneModules() as number;
}

// Structured-post field projection. `fauna_core::structured::structured_view`
// (over wasm) projects a decoded `PostBody::Structured` into the typed feed-card
// view its schema declares — so web stops re-deriving the per-schema field keys
// in TS and shares one contract with the nostr bridge writer (priority #2/#4).
// Returns `null` for any non-structured body (plain / media / video posts and
// the `nostr/kind-N` unknown-kind fallback). Sync: `decoded` only exists after
// `decodePostFetchedAs`, which has already awaited `ensureWasm()`. See
// `docs/goal/ui/feed.md` § Post content types + § Where logic lives.
export type StructuredView =
  | { kind: 'article'; title: string; summary: string; image: string; content: string }
  | { kind: 'community'; name: string; description: string; identifier: string; rules: string }
  | { kind: 'classified'; title: string; price: string; location: string; condition: string; content: string }
  | { kind: 'live-activity'; title: string; status: string; streaming_url: string; participants: string; summary: string };

export function structuredView(decoded: unknown): StructuredView | null {
  if (decoded == null) return null;
  return (wasm().structuredView(decoded) as StructuredView | null) ?? null;
}

// Post source classification (badges). `fauna_feed::classify_sources` (over
// wasm) parses the comma-separated wire `source` field (e.g. `"fauna, bluesky"`)
// into an ordered, deduplicated list of `{ id, label, glyph }` badges — the single
// classification contract shared with linux/native (`source_label`) and the
// per-app `protocolIcon`/`protocolLabel`/`ProtocolBadge`/`build_protocol_badge`
// switches it replaced (priority #2/#4). Web keeps only its `SourceGlyph → emoji`
// map (`#lib/source-glyph` `sourceGlyphEmoji`) keyed off the precomputed `glyph`
// concept — the SAME map the conversations rail uses, so the badge and the rail
// can't drift (render-model.md § Deltas → D5); the `label` is the canonical shared
// `SourceKind::label`. Sync: every caller renders a post that only exists after
// `decodePostFetchedAs`, which has already awaited `ensureWasm()`. See `docs/goal/ui/feed.md`
// § Where logic lives.
export interface SourceBadge {
  /** Stable icon-map key: `fauna | bluesky | nostr | activitypub | email | other`. */
  id: string;
  /** Canonical user-facing label (e.g. "Fediverse" for activitypub). */
  label: string;
  /** Shared source-icon concept (`SourceKind::glyph()`), serialized to its
   *  lowercase id (`fox | envelope | butterfly | bolt | globe | unknown | archive | bridge`); the
   *  key for `#lib/source-glyph` `sourceGlyphEmoji`. */
  glyph: string;
  /** `SourceKind::badge_paints_label`: true for a third-party bridge's badge,
   *  whose glyph does not name it. Web paints every badge's label already. */
  paints_label: boolean;
}

/** One entry of the feed snapshot's `bridge_roster` (`fauna_core`
 *  `BridgeIdentitySnapshot`): a bridge's manifest id — the source token its
 *  posts carry — with its declared label and glyph. */
export interface BridgeIdentity {
  id: string;
  label: string;
  glyph: string;
}

/** `bridgeRoster` is the snapshot's `bridge_roster`: a token naming a listed
 *  bridge classifies as that bridge, with its declared label and glyph
 *  (`ui/feed.md` § Implementation status today, `SourceKind::Bridged`). */
export function classifySources(sourceField: string, bridgeRoster: BridgeIdentity[]): SourceBadge[] {
  return (wasm().classifySources(sourceField, bridgeRoster) as SourceBadge[]) ?? [];
}

/** Whether a post whose wire `source` field is `source` offers *View thread*
 *  (`feed-post-view-thread-button`) — the shared
 *  `fauna_feed::PostSummary::offers_thread_view`, never a page-side
 *  `source === 'bluesky'` (`bridges.md` § Bluesky-native thread view). Sync
 *  for the same reason as `classifySources`. */
export function postOffersThreadView(source: string): boolean {
  return wasm().postOffersThreadView(source) === true;
}

/** What a post card's `gated-post-badge` paints — the shared
 *  `fauna_feed::PostSummary::card_gate`: the row's own gate, else, on a repost
 *  row, its target's (`behavior/restricted-posts.md` § Encryption at rest,
 *  ruling 3). `null` = no badge. Sync for the same reason as `classifySources`. */
export function postCardGate(post: {
  gated_tier?: string | null;
  room_label?: string | null;
  reposted_gated_tier?: string | null;
  reposted_room_label?: string | null;
}): { tier: string; room_label: string | null } | null {
  const gate = wasm().postCardGate(
    post.gated_tier ?? undefined,
    post.room_label ?? undefined,
    post.reposted_gated_tier ?? undefined,
    post.reposted_room_label ?? undefined,
  ) as { tier: string; room_label: string | null } | null | undefined;
  return gate ?? null;
}

/** Which arm of the own-post Nostr advertisement verb pair the ⋯ overflow
 *  offers — the shared `fauna_feed::PostSummary::nostr_advertise_verb`
 *  (`monetization.md` § The Nostr advertisement of a sold post → *What the
 *  author sees and agrees to*), never a page-side copy. `null` = neither.
 *  `canAdvertise` = the build's `zaps` member AND the nest's capability AND
 *  the confirm sentence in the catalog. Sync, like `postCardGate`. */
export function postNostrAdvertiseVerb(
  post: { author: string; gated_tier?: string | null; nostr_advertised_at?: number | null },
  viewer: string,
  canAdvertise: boolean,
): 'advertise' | 'stop_advertising' | null {
  const verb = wasm().postNostrAdvertiseVerb(
    post.author,
    post.gated_tier ?? undefined,
    post.nostr_advertised_at ?? undefined,
    viewer,
    canAdvertise,
  ) as 'advertise' | 'stop_advertising' | null | undefined;
  return verb ?? null;
}

/** Whether a post is sold as the feed read tells — the shared
 *  `fauna_feed::PostSummary::is_sold_post` over the post's `gated_tier`
 *  (the *Change price…* verb's presence rule). Sync, like `postCardGate`. */
export function postIsSoldPost(post: { gated_tier?: string | null }): boolean {
  return wasm().postIsSoldPost(post.gated_tier ?? undefined) === true;
}

/** The *Change price…* dialog's two pre-filled fields from the selling tier —
 *  the shared `sale_price_prefill`, never a page-side copy. Sync. */
export function salePricePrefill(tier: {
  price_hint: string | null;
  asking_price_sats: number | null;
}): { priceHint: string; askingPrice: string } {
  return wasm().salePricePrefill(tier.price_hint ?? undefined, tier.asking_price_sats ?? undefined) as {
    priceHint: string;
    askingPrice: string;
  };
}

/** The home a post's own bytes are fetched from — the shared
 *  `fauna_feed::PostSummary::blob_home`, so the SPA never decides what a blank
 *  home means. `null` = this nest; otherwise handed back UNCHANGED to the
 *  post-blob plane (`#lib/rpc`'s `postBlobGet`). Sync, like `postCardGate`. */
export function postBlobHome(post: {
  home_nest_url?: string | null;
  home_nest_actor_id?: string | null;
}): unknown | null {
  return wasm().postBlobHome(post.home_nest_url ?? undefined, post.home_nest_actor_id ?? undefined) ?? null;
}

/** One entry of the feed snapshot's `thread.posts` (`fauna_feed::ThreadPostView`). */
export interface ThreadPostView {
  at_uri: string;
  author_handle: string;
  author_display_name: string | null;
  text: string;
  created_at: string;
  is_focal: boolean;
}

/** How the thread page names a post's author — the shared
 *  `ThreadPostView::author_label` (display name, else `@handle`). */
export function threadPostAuthorLabel(post: ThreadPostView): string {
  return wasm().threadPostAuthorLabel(post) as string;
}

// The i18n key for a feed-manager error that is a STATED REFUSAL (today only
// `feed.reference_restricted` — words under a restricted post, `ui/feed.md` §
// Encryption at rest, ruling 6), `undefined` for every other error text. The
// verbs reject with the refusal's stable text, and `fauna_feed::refusal_i18n_key`
// is the one place that recognizes it. Sync for the same reason as
// `classifySources`: a verb that rejected has already awaited `ensureWasm()`.
export function feedRefusalI18nKey(err: string): string | undefined {
  return wasm().feedRefusalI18nKey(err) ?? undefined;
}

// ── Calendar / date math (shared `fauna_core::caltime`) ──────────────────────
//
// Raw thunks over the wasm boundary; the JS-`Date`-friendly adapters (0↔1-indexed
// month conversion, `Date` construction) live in `#lib/caltime`. Months are
// **1-indexed** (1 = January) and weekday is **0 = Mon … 6 = Sun** here, matching
// `fauna_core::caltime` — the canonical Gregorian date math the native apps
// consume (linux re-exports the same module), so the web Events month-grid +
// week-range layout stops re-deriving it in JS `Date` arithmetic (priority #2/#4).
// See `docs/goal/ui/events.md` § Where logic lives — "web's events read-path is
// the first expected consumer". Sync: callers run after `ensureWasm()` (the
// Events page awaits it before gating the calendar UI on `ready`).

/** A `(year, month, day)` date — month 1-indexed. */
export interface CalDate {
  year: number;
  month: number;
  day: number;
}

/** A `(year, month)` pair — month 1-indexed. */
export interface YearMonth {
  year: number;
  month: number;
}

/** `caltime::month_grid` — the 42-cell (6×7) month grid, padded with prev/next-
 *  month days. `weekStart` is `0 = Mon … 6 = Sun`. */
export function monthGrid(year: number, month: number, weekStart: number): CalDate[] {
  return wasm().monthGrid(year, month, weekStart) as CalDate[];
}

/** `caltime::prev_month` — the `{ year, month }` before, year-wrapped at January. */
export function prevMonth(year: number, month: number): YearMonth {
  return wasm().prevMonth(year, month) as YearMonth;
}

/** `caltime::next_month` — the `{ year, month }` after, year-wrapped at December. */
export function nextMonth(year: number, month: number): YearMonth {
  return wasm().nextMonth(year, month) as YearMonth;
}

/** `caltime::week_start_date` — the `{ year, month, day }` of the `weekStart` day
 *  (`0 = Mon … 6 = Sun`) of the week containing the given date. */
export function weekStartDate(year: number, month: number, day: number, weekStart: number): CalDate {
  return wasm().weekStartDate(year, month, day, weekStart) as CalDate;
}

/** `caltime::add_days` — the `{ year, month, day }` `n` days away (`n` may be
 *  negative), crossing month/year boundaries. */
export function addDays(year: number, month: number, day: number, n: number): CalDate {
  return wasm().addDays(year, month, day, n) as CalDate;
}

/** The shared `calendar-view-*` vocabulary — `caltime::CalendarViewMode::as_wire`.
 *  One spelling for the SPA's view state, its toggle ids and the wasm boundary;
 *  the SPA's historical `'list'` for the agenda is deliberately not part of it
 *  (`caltime::CalendarViewMode::from_wire` rejects it, and `pan`/`visibleDays`
 *  throw rather than silently selecting nothing). */
export type CalendarViewMode = 'agenda' | 'month' | 'week' | 'day';

/** `caltime::pan` — one `events-prev/next-month` click in `mode`, moving **one
 *  visible range**: a month in month view, a week in week, a day in day, and
 *  nothing in the date-unfiltered agenda. `forward` picks the direction
 *  (`false` = prev). Throws on an unknown `mode`. */
export function pan(
  mode: CalendarViewMode,
  year: number,
  month: number,
  day: number,
  forward: boolean,
): CalDate {
  return wasm().pan(mode, year, month, day, forward) as CalDate;
}

/** `caltime::pan_possibility` — whether the pan pair can do anything in `mode`:
 *  blocked with `events.pan_none_in_agenda` in the date-unfiltered agenda,
 *  possible in month/week/day. Paint it with `paintPossibility`; the pan action
 *  asks it again (ui/README § Offer only what is possible, rule 6). Throws on an
 *  unknown `mode`. */
export function panPossibility(mode: CalendarViewMode): Possibility {
  return wasm().panPossibility(mode) as Possibility;
}

/** `caltime::visible_days` — the dates `mode` shows for the anchor: the month
 *  grid's 42 cells, the week's 7 columns, the single day, or `[]` for the
 *  date-unfiltered agenda. `weekStart` is `0 = Mon … 6 = Sun`. */
export function visibleDays(
  mode: CalendarViewMode,
  year: number,
  month: number,
  day: number,
  weekStart: number,
): CalDate[] {
  return wasm().visibleDays(mode, year, month, day, weekStart) as CalDate[];
}

/** A 24-hour time of day. */
export interface TimeOfDay {
  hour: number;
  minute: number;
}

/** `caltime::WORKING_DAY_START` — the day cell's double-click compose prefill
 *  hour (events.md § User actions), shared with tui/linux. */
export function workingDayStart(): TimeOfDay {
  return wasm().workingDayStart() as TimeOfDay;
}

/** `fauna_client_caldav::resolve_calendar_selection` (events.md § Where logic
 *  lives → "Which calendars the page is scoped to"): resolve the Events
 *  page's calendar selection against the calendars that actually exist right
 *  now. Returns the id back unchanged when still live, or `undefined` (the
 *  no-selection union) when it has vanished — deleted here, or by a CalDAV
 *  MUA against the same `bridge_caldav_*` store — rather than stranding the
 *  page on a permanently blank list. Resolve at READ time on every query,
 *  never by clearing the stored selection on a calendar-list refresh (the
 *  poll would otherwise drop a live selection every cadence interval). */
export function resolveCalendarSelection(
  selected: string | null | undefined,
  existingIds: string[],
): string | undefined {
  return wasm().resolveCalendarSelection(selected ?? undefined, existingIds);
}

/** `fauna_client_caldav::calendar_is_displayed` (events.md § Where logic lives
 *  → *Which calendars display*): does an event on `calendarId` belong on the
 *  page right now? The whole scope composition in one call — a live
 *  `selected` calendar wins outright (visibility never applies to a
 *  selection, and the staleness rule runs inside so pass the *raw* stored
 *  selection); with none, `visibleCalendars` filters the union, an **empty**
 *  set meaning "no filter" (the full union), never "hide everything". */
export function calendarIsDisplayed(
  selected: string | null | undefined,
  existingIds: string[],
  visibleCalendars: string[],
  calendarId: string,
): boolean {
  return wasm().calendarIsDisplayed(selected ?? undefined, existingIds, visibleCalendars, calendarId);
}

/** One timed event's sub-column assignment in a week/day time grid. Block width
 *  is `1 / totalColumns` of the day column; block x-offset is `columnIndex`. */
export interface OverlapColumn {
  eventIndex: number;
  columnIndex: number;
  totalColumns: number;
}

/** `caltime::find_overlaps` — side-by-side column packing for overlapping timed
 *  event blocks. `intervals` are `[startMinutes, endMinutes]` pairs (minutes
 *  from midnight); the i-th result corresponds to the i-th interval. */
export function findOverlaps(intervals: [number, number][]): OverlapColumn[] {
  return wasm().findOverlaps(intervals) as OverlapColumn[];
}

/** One event's placement in a week/day time-grid day column — the JS shape of
 *  `fauna_core::caltime::EventPlacement` (flattened). `allDay: true` → an
 *  all-day-band chip (the minute/column fields are 0 and meaningless);
 *  otherwise a positioned timed block. */
export interface DayEventPlacement {
  allDay: boolean;
  startMin: number;
  endMin: number;
  columnIndex: number;
  totalColumns: number;
}

/** `caltime::day_column_layout` — the complete all-day/timed layout for one day
 *  column: `isAllDay` classification, timed minute geometry (an event crossing
 *  midnight renders start → midnight everywhere, end clamped to 1440 — never
 *  the collapsed 30-minute block a per-event `minutesOfDay(dtend)` derivation
 *  produces), and `findOverlaps` column packing, in one call. `events` are
 *  `[dtstart, dtend]` ISO pairs; the date filter (which events fall on this
 *  day) stays client-side. The i-th result corresponds to the i-th event. */
export function dayColumnLayout(events: [string, string | null][]): DayEventPlacement[] {
  return wasm().dayColumnLayout(events) as DayEventPlacement[];
}

/** `caltime::normalize_event_datetime_input` — the one shared rule turning the
 *  `event-dtstart` / `event-dtend` `YYYY-MM-DDTHH:MM` input into the
 *  seconds-bearing wall-clock datetime the API takes (events.md § Where logic
 *  lives). Wall-clock on purpose: it is what every app's time grid reads back,
 *  so a midnight-to-midnight event stays all-day wherever the browser is. */
export function normalizeEventDatetimeInput(input: string): string {
  return wasm().normalizeEventDatetimeInput(input);
}

// ── box-recovery: the local read (nest-less) ────────────────────────────
//
// box-recovery.md § The plane-era recovery floor, (b) The reads: a pre-login
// recovery surface reads this device's own account store JOINED with a cold
// read from a reachable nest (`rpc.ts`'s `deploymentSeeds()` /
// `recoverSelfhostedCommand()` do both). When no nest client exists — no nest
// URL is stored, or the stored one (in the case recovery exists for, the dead
// box) does not answer — these free functions (no `WsRpcClient`) are the local
// read alone, over the same IndexedDB store the account runtime opens.

/** One custodied box read from this device's own account store — same shape
 *  as `rpc.ts`'s `DeploymentSeedBox`. The custodied seed never crosses into
 *  JS, identical to the reachable-nest getter. */
export interface RecoveryBoxLocal {
  nestActorId: string;
  domain: string | null;
}

/** The custodied deployment-seed box list read from this device's own account
 *  store — no nest round-trip, no `WsRpcClient`, no account runtime. A store
 *  that does not exist yields `[]` (it is never created); rejects on a store
 *  that fails to open or a row that does not decode. */
export async function recoveryBoxesLocal(secretHex: string): Promise<RecoveryBoxLocal[]> {
  const raw = (await wasm().recoveryBoxesLocal(secretHex)) as Array<{
    nest_actor_id: string;
    domain: string | null;
  }>;
  return raw.map((e) => ({ nestActorId: e.nest_actor_id, domain: e.domain ?? null }));
}

/** What the `nest_retire` page hands its machine from the signed-in account's
 *  DNS record (`fauna.state.dns`, read through this tab's account runtime):
 *  every held credential as the index-paired bags `setHeldDnsJson` takes, and
 *  the remembered slot names as the three JSON objects `setRememberedSlotsJson`
 *  takes (nest-retirement.md § Credential stance (b), § DNS cleanup). */
export interface RetireHeldDns {
  providerIds: string[];
  credsJson: string[];
  dkim: string;
  atproto: string;
  faunaSelf: string;
}

/** The read's outcome: `null` when no account runtime runs in this tab (the
 *  launch entry, before any session — nothing to pass), `{ error, notReady }`
 *  when the read failed (`notReady`: the first-listing gate's refusal, which
 *  the page surfaces rather than reading as "the account holds none"). */
export type RetireHeldDnsRead = RetireHeldDns | { error: string; notReady: boolean } | null;

export async function retireHeldDns(): Promise<RetireHeldDnsRead> {
  const raw = (await wasm().retireHeldDnsJson()) as string | undefined;
  return raw ? (JSON.parse(raw) as RetireHeldDnsRead) : null;
}

/** The `recover-selfhosted-command` line read from this device's own account
 *  store — the nest-less twin of `rpc.ts`'s `recoverSelfhostedCommand()`.
 *  Rejects when the store custodies no seed for that box. */
export function recoverSelfhostedCommandLocal(
  secretHex: string,
  nestActorIdHex: string,
): Promise<string> {
  return wasm().recoverSelfhostedCommandLocal(secretHex, nestActorIdHex) as Promise<string>;
}


// ── Client-device destination kind (backups.md § Third destination kind) ──

/** One arm of `backup-destination-kind-select`: the `kind` a chosen option writes
 *  to the row, and the text to paint for it — deliberately the *same*
 *  `LocalizedText` that row's badge will carry. */
export interface BackupDestinationKindOption {
  value: string;
  label: LocalizedText;
}

// Shared `backup-destination-kind-badge` text for one destination row.
// `fauna_core::format::backup_destination_kind_label` over wasm. Pass the row's raw
// `kind`; an unrecognised kind renders *as itself* (the raw string interpolated)
// rather than collapsing into a generic word — a row a newer client wrote is exactly
// when the user needs to see what this build cannot drive.
export function backupDestinationKindLabel(kind: string): LocalizedText {
  return wasm().backupDestinationKindLabel(kind) as LocalizedText;
}

// Shared `backup-destination-kind-select` option catalog, in paint order (nest first
// — it is the kind that actually satisfies "off-site").
// `fauna_core::format::backup_destination_kind_options` over wasm. Do NOT pair a
// hand-written option list against `backupDestinationKindLabel`: the property this
// catalog exists for is that the option a user picks and the badge they get back are
// the same text. The ratified-but-deferred S3 kind is absent rather than
// present-and-disabled.
export function backupDestinationKindOptions(): BackupDestinationKindOption[] {
  return wasm().backupDestinationKindOptions() as BackupDestinationKindOption[];
}

// Which destination rows carry `backup-destination-reseed-button` (ui/backups.md
// § Restore after losing the nest): the shared `reseed_rows` over the legs web
// hosts, asked as a browser that holds no custodian store — so a surviving
// nest-kind row and no other. Pass the rows as `backupDestinationList` gave them.
export function backupReseedRows(destinations: BackupDestination[]): string[] {
  return wasm().backupReseedRows(destinations) as string[];
}

// Whether the confirm armed on `destinationId`'s row runs the nest-held pull-back
// — the shared `reseed_runs_pull_back`, read at press time so the page never
// re-derives it from the row's kind.
export function backupReseedRunsPullBack(
  destinations: BackupDestination[],
  destinationId: string,
): boolean {
  return wasm().backupReseedRunsPullBack(destinations, destinationId) as boolean;
}

// ── Trained-factor publish kind (topic-factors.md § Publishing a trained
// factor, v2) — the `personalization-trained-factor-publish-kind-select`
// catalog and the shared Model-review faces both halves (publisher review +
// subscriber inspect) read.

/** One arm of `personalization-trained-factor-publish-kind-select`: the
 *  `artifact_kind` a chosen option writes, and the text to paint for it — the
 *  `BackupDestinationKindOption` shape verbatim. RAW-VALUE: the `<option
 *  value>` an SPA renders is `value` itself, never the resolved label. */
export interface PublishKindOption {
  value: string;
  label: LocalizedText;
}

// `fauna_core::format::publish_kind_options` over wasm — the
// `personalization-trained-factor-publish-kind-select` catalog, in paint
// order (List first — the weaker disclosure, so it is what an unattended
// default picks). Do NOT pair a hand-written option list against
// `publishKindLabel`: the option a user picks and the words they read back
// must be the same text.
export function publishKindOptions(): PublishKindOption[] {
  return wasm().publishKindOptions() as PublishKindOption[];
}

// `fauna_core::format::publish_kind_label` over wasm — the kind-select
// option's text for one wire value. Paint-only: the select round-trips the
// wire discriminator, so this never becomes a driver contract.
export function publishKindLabel(kind: string): LocalizedText {
  return wasm().publishKindLabel(kind) as LocalizedText;
}

// `fauna_core::format::ngram_direction_label` over wasm — the Model review
// row's class-direction text, shared by the publisher's
// `…-publish-ngram-direction` and the subscriber's
// `labeler-inspect-model-entry-direction`, so the two cannot disagree about
// what "more"/"less" means.
export function ngramDirectionLabel(more: number, less: number): LocalizedText {
  return wasm().ngramDirectionLabel(more, less) as LocalizedText;
}

// `fauna_core::format::ngram_doc_count_label` over wasm — the Model review
// row's class-blind distinct-document count (`more + less`), the quantity
// the 3-post privacy floor bounds.
export function ngramDocCountLabel(more: number, less: number): LocalizedText {
  return wasm().ngramDocCountLabel(more, less) as LocalizedText;
}

// `fauna_core::format::text_model_needs_newer_app` over wasm — the
// `labeler-catalog-item-kind` badge's override text, or `null` to paint the
// raw `artifact_kind` verbatim (every ordinary row). The one non-passthrough
// field: a subscribed `text-model` this build's tokenizer contract does not
// implement says so here, over the SAME predicate the compose seam's inert
// branch reads, so the badge cannot disagree with the scorer.
export function textModelNeedsNewerApp(
  artifactKind: string,
  artifactVersion: number,
): LocalizedText | null {
  return wasm().textModelNeedsNewerApp(artifactKind, artifactVersion) as LocalizedText | null;
}

/** `{ label, held?, cap? }` — resolve `held`/`cap` first (they are themselves
 *  byte-size `LocalizedText`s) and substitute them as `label`'s `{held}`/`{cap}`
 *  args, the same two-level shape as `BackupLastUploadDisplay`. */
export interface BackupUsageDisplay {
  label: LocalizedText;
  held: LocalizedText | null;
  cap: LocalizedText | null;
}

// Shared `backup-destination-usage` row text (client-device rows only): held bytes
// against the user-set cap. `fauna_core::format::backup_usage_label` over wasm.
//
// ⚠ `capState` is READ, never inferred. Pass the status row's `cap_state` through; do
// not re-derive cap-reached from `held >= cap`. A pull pass that stopped at its cap
// ends *below* the cap (a segment larger than the remaining headroom stops the pass
// without filling it), so inferring the verdict renders "healthy, with room to spare"
// for a backup that has silently stopped advancing.
//
// `heldBytes: null` is "this custodian has never checked in", which reads as *nothing
// held yet* rather than *0 bytes held*.
export function backupUsageLabel(
  heldBytes: number | null,
  capacityCapBytes: number | null,
  capState: string | null,
): BackupUsageDisplay {
  return wasm().backupUsageLabel(
    heldBytes ?? undefined,
    capacityCapBytes ?? undefined,
    capState ?? undefined,
  ) as BackupUsageDisplay;
}

// Shared `backup-destination-capacity-input` parse — the inverse of `byteSize`.
// `fauna_core::format::parse_byte_size` over wasm. Liberal about what a person types
// ("50 GB", "50GB", "1,5 TB", a bare "1024") and strict about what counts as a number;
// units are 1024-based, matching `byteSize`'s own scaling, so a cap round-trips through
// the two unchanged instead of drifting every repaint.
//
// `null` is a REFUSAL to surface on `error-message`, never a substituted default:
// silently recording a cap the user did not choose is the class of guess that fills a
// device's disk.
export function parseByteSize(input: string): number | null {
  return (wasm().parseByteSize(input) as number | undefined) ?? null;
}

// Shared `backup-sole-client-destination-warning` predicate: does every configured
// destination hold its copy on one of the owner's own devices?
// `fauna_core::data::every_row_is_a_client_device` over wasm — pass the array
// `backupDestinationList` returned, unchanged.
//
// Shared because it is a POLICY answer, not a rendering one, and both arms are the
// conservative direction: an empty list is NOT sole-client (painting a durability
// warning on an account with no backup at all is simply false), and a row whose kind
// this build does not implement counts as NOT a client device (it may well BE the
// off-site copy the warning would otherwise deny the user has).
export function everyDestinationIsAClientDevice(destinations: readonly BackupDestination[]): boolean {
  return wasm().everyDestinationIsAClientDevice(destinations) as boolean;
}

// The Notifications page's per-row icon: `notif_type` wire string → display
// emoji. `fauna_core::notification_glyph::notification_type_emoji` over wasm
// — the shared mapping lifted out of this file's own hand-written
// `notificationIcon()` switch (linux had the identical duplicate; both now
// delegate). See `docs/goal/behavior/notifications.md` § Where logic lives.
export function notificationTypeGlyph(notifType: string): string {
  return wasm().notificationTypeGlyph(notifType) as string;
}

/** What a notification row says — see `notificationText`. */
export type NotificationText =
  | ({ kind: 'localized' } & LocalizedText)
  | { kind: 'verbatim'; text: string };

// What a notification row says: the localized body, the English `summary`, or
// the default — `fauna_client_notifications::notification_text` over wasm
// (`docs/goal/behavior/notifications.md` § Localized body). Pass the row AS IT
// ARRIVES from `notificationsList`. Never paint `body` or `summary` yourself: a
// key this build's catalog lacks must lose to `summary`, and "is the key known"
// is the shared decision's to answer.
export function notificationText(row: unknown): NotificationText {
  return wasm().notificationText(row) as NotificationText;
}

// `notificationText`, with a fauna-native row's sender named as the viewer calls
// them (`fauna_client_notifications::notification_text_naming` over the overlay
// projection `overlays` reads; `behavior/notifications.md` § Localized body →
// *The sender arg*). The Notifications page paints this one.
export function notificationTextNaming(row: unknown, overlays: OverlayFace): NotificationText {
  // Every OverlayFace is a `WasmContactOverlays` underneath (`conversations.ts`,
  // `contactOverlaysWithoutRuntime`): the face is only its TS shape.
  return wasm().notificationTextNaming(row, overlays as unknown as WasmContactOverlays) as NotificationText;
}

// Whether a notification row's dismiss is greyed — a `security.notice` inside
// its retention window (`fauna_client_notifications::notification_retained`
// over wasm; `behavior/notifications.md` § Retention rule 2). Pass the row AS IT
// ARRIVES from `notificationsList`; `nowMicros` is epoch microseconds.
export function notificationRetained(row: unknown, nowMicros: number): boolean {
  return wasm().notificationRetained(row, nowMicros) as boolean;
}

/** Where a notification row goes when opened — see `notificationDestination`. */
export type NotificationDestination =
  | { Post: { post_id: string } }
  | { Knock: { sender_id: string } }
  | 'Family'
  | { External: { url: string } };

// Where a notification row leads, or `null` for an honestly inert row —
// `fauna_client_notifications::notification_destination` over wasm
// (`docs/goal/behavior/notifications.md` § Deep-link destinations). Pass the row
// AS IT ARRIVES from `notificationsList` (before the SPA renames `notif_type` to
// `type`). Never switch on the row's type yourself: the decision is keyed on
// `source` then `notif_type`.
export function notificationDestination(row: unknown): NotificationDestination | null {
  return (wasm().notificationDestination(row) ?? null) as NotificationDestination | null;
}

/** Does a muted word collapse this notification row behind `notification-muted`
 *  and its reveal (`notifications.md` § Muted words)? Twin of native's
 *  `notification_muted_for` over the one shared
 *  `fauna_client_notifications::notification_muted`. `row` is one element of a
 *  `notificationsList` reply as it arrived; `mutedKeywords` is the list the
 *  conversation collapse reads. Which text is matched and which rows are exempt
 *  (a security notice never collapses) is the shared decision's, never the SPA's. */
export function notificationMuted(row: unknown, mutedKeywords: MutedKeyword[]): boolean {
  return wasm().notificationMuted(row, mutedKeywords) as boolean;
}

/** The knock toast to raise for one `fauna.knock` push — `null` when a muted
 *  word withholds it (`notifications.md` § Muted words rule 6), else the knock
 *  row's own sentence (§ Localized body, *The knock toast*). The shared
 *  `fauna_client_notifications::knock_toast`, the natives' knock arms' twin.
 *  `payload` is the push payload as `onPushEvent` hands it over. */
export function knockToast(payload: unknown, mutedKeywords: MutedKeyword[]): NotificationText | null {
  return (wasm().knockToast(payload, mutedKeywords) ?? null) as NotificationText | null;
}

/** `fauna_client_notifications::KNOCK_TOAST_REPLACE_ID` — the one id every
 *  knock toast is raised under; web's `Notification` tag is derived from it. */
export function knockToastReplaceId(): number {
  return wasm().knockToastReplaceId() as number;
}

/** Test-only: the shared `KnockNotices` log's two writes (`observe` before the
 *  muted gate, `record` after the toast was handed over). No-ops on a
 *  production bundle, which compiles the log out. */
export function knockNoticesObserveForTest(): void {
  const fn = coreTestExport('knockNoticesObserveForTest');
  if (fn) (fn as () => void)();
}
export function knockNoticesRecordForTest(key: string | null, text: string, replaceId: number | null): void {
  const fn = coreTestExport('knockNoticesRecordForTest');
  if (fn) (fn as (k: string | undefined, t: string, r: number | undefined) => void)(key ?? undefined, text, replaceId ?? undefined);
}

/** The `knock_notices` observable (`fauna_e2e_agent::KNOCK_NOTICES_KEY`), or
 *  `null` where this bundle has no leg — which the witness refuses loudly. */
export function knockNoticesForTest(): unknown {
  const fn = coreTestExport('knockNoticesForTest');
  return fn ? JSON.parse((fn as () => string)()) : null;
}

// The conversations rail / feed badge source icon: glyph id → display emoji.
// `fauna_core::source_glyph::source_glyph_emoji` over wasm — the shared map
// lifted out of this app's own hand-written `sourceGlyphEmoji()` switch, which
// all seven apps had a copy of. See `render-model.md` § Deltas → D5.
export function sourceGlyphEmoji(glyphId: string): string {
  return wasm().sourceGlyphEmoji(glyphId) as string;
}

// ── Settings → Sessions (`docs/goal/ui/sessions.md`) ────────────────────────
//
// The wasm twin of the UniFFI sessions face (`libs/fauna-wasm/src/sessions.rs`):
// one shared pass acts, re-reads and re-folds; the rows, their order, kinds,
// marks and the lock's word gate are all shared Rust. Every call resolves —
// never rejects — to the re-folded page beside whether a lock landed.

/** One `session-card` — `SessionRowView` across the boundary. Times are epoch
 *  seconds; the SPA formats them itself (`format_unix_local` is native-only). */
export interface SessionRow {
  tokenId: string;
  kind: LocalizedText;
  mark: LocalizedText | null;
  createdAt: number;
  lastUsedAt: number;
  expiresAt: number;
  ipAddress: string | null;
  canRevoke: boolean;
}

export interface SessionsSnapshot {
  rows: SessionRow[];
  error: LocalizedText | null;
}

export interface SessionsPage {
  snapshot: SessionsSnapshot;
  /** The lock landed: every session is gone, this tab's too. */
  locked: boolean;
}

/** What every call reads besides the act (`SessionsInput` in the twin). */
export interface SessionsInput {
  ownTokenIds: string[];
  currentTokenId: string | null;
  devices: { deviceId: string; principal: string | null; label: string }[];
  thisDeviceRow: string | null;
  previous: SessionsSnapshot | null;
}

export function sessionsLoad(client: WsRpcClient, input: SessionsInput): Promise<SessionsPage> {
  return wasm().sessionsLoad(client, input) as Promise<SessionsPage>;
}

export function sessionsRevoke(
  client: WsRpcClient,
  input: SessionsInput,
  tokenId: string,
): Promise<SessionsPage> {
  return wasm().sessionsRevoke(client, input, tokenId) as Promise<SessionsPage>;
}

export function sessionsRevokeOthers(client: WsRpcClient, input: SessionsInput): Promise<SessionsPage> {
  return wasm().sessionsRevokeOthers(client, input) as Promise<SessionsPage>;
}

/** `confirmWord` is the confirm field verbatim — checked in Rust (the action
 *  arm), so a wrong word refuses on `error` and reaches no nest. */
export function sessionsLockout(
  client: WsRpcClient,
  input: SessionsInput,
  confirmWord: string,
): Promise<SessionsPage> {
  return wasm().sessionsLockout(client, input, confirmWord) as Promise<SessionsPage>;
}

/** The lock's confirm word, `LOCK` — for the render's enable check only. */
export function sessionsLockoutConfirmWord(): string {
  return wasm().sessionsLockoutConfirmWord() as string;
}

/** `sessions-revoke-others-button`'s answer —
 *  `sessions_view::revoke_others_possibility` over the page painted last
 *  (`null` before the first load resolved) and whether an act is in flight
 *  (`docs/goal/ui/sessions.md` § Errors & edge cases): still loading, failed
 *  to load, no other sign-ins to end, or in flight. The button paints from it;
 *  the arm and the confirm ask it again. */
export function sessionsRevokeOthersPossibility(
  snapshot: SessionsSnapshot | null,
  busy: boolean,
): Possibility {
  return wasm().sessionsRevokeOthersPossibility(snapshot ?? null, busy) as Possibility;
}

/** `identity-stolen-button` on the locked launch surface — the stolen-identity
 *  ceremony with NO session, over an anonymous connection of its own
 *  (`devices.md` § The two panic buttons, point 5). `nestUrl` is the nest the
 *  successor's row is bound to, `dialUrl` where the sockets go — as for
 *  `succeedIdentityWithHeldKit`. */
/** `identity-stolen-button`'s draft answer over the pasted kit and the typed
 *  confirm word — `fauna_client_recovery::ceremony::stolen_entry_possibility`
 *  (the kit first, then the word). Both surfaces of the ceremony (Settings and
 *  the locked door) paint the button from it and ask it again before the
 *  ceremony starts; neither compares the word itself. Throws until
 *  `ensureWasm()` resolves — ask it through `#lib/form-gate`'s `askPossibility`. */
export function stolenEntryPossibility(phrase: string, confirmWord: string): Possibility {
  return wasm().stolenEntryPossibility(phrase, confirmWord) as Possibility;
}
/** `settings-delete-account-button`'s answer over the typed confirm word —
 *  `fauna_client_account::delete_account_possibility` (blocked with the prompt
 *  until the field holds the never-localized word). The button paints from it
 *  and the delete asks it again; the SPA compares no word itself. Throws until
 *  `ensureWasm()` resolves — ask it through `#lib/form-gate`'s `askPossibility`. */
export function deleteAccountPossibility(confirmWord: string): Possibility {
  return wasm().deleteAccountPossibility(confirmWord) as Possibility;
}

export function succeedStolenIdentityLockedWasm(
  secretHex: string,
  phrase: string,
  nestUrl: string,
  dialUrl: string,
): Promise<StolenOutcome> {
  return wasm().succeedStolenIdentityLocked(secretHex, phrase, nestUrl, dialUrl) as Promise<StolenOutcome>;
}

/** `fauna_client_caldav::event_create_possibility` over the page's calendar
 *  read (`caldavReadCalendars`): can a compose open now? (events.md § Errors &
 *  edge cases → *No calendar to hold an event*, ruling 3). */
export function eventCreatePossibility(read: unknown): Possibility {
  return wasm().eventCreatePossibility(read) as Possibility;
}

/** `fauna_client_caldav::calendar_write_possibility` over the page's calendar
 *  read: can a calendar be created, or an `.ics` imported, now? (events.md
 *  § Errors & edge cases → *The other calendar writes*). */
export function calendarWritePossibility(read: unknown): Possibility {
  return wasm().calendarWritePossibility(read) as Possibility;
}

/** `fauna_client_caldav::event_create_target`: the calendar the create goes to
 *  (`{ id }`), or the reason it is refused (`{ reason }`). */
export function eventCreateTarget(
  read: unknown,
  selected: string | null,
): { id: string } | { reason: LocalizedText } {
  return wasm().eventCreateTarget(read, selected ?? undefined) as
    | { id: string }
    | { reason: LocalizedText };
}

/** One Settings-search result: the sub-page's nav slug, the setting's element
 *  id (`null` for a page hit), its label and the sub-page's title. */
export interface SettingsSearchHit {
  nav: string;
  element: string | null;
  label: string;
  pageTitle: string;
}

/** Settings search — `fauna_client_settings_search::search_offered` over the
 *  shared index (`docs/goal/ui/README.md` § Placement, cost and explanation,
 *  rule 9). `offeredNavs` is the nav slugs the Settings rail shows, so a hit
 *  never opens a sub-page this person cannot reach. Best first; a blank query
 *  gives `[]`. The match lives in Rust only. */
export function settingsSearch(query: string, offeredNavs: string[]): SettingsSearchHit[] {
  return wasm().settingsSearch(query, offeredNavs) as SettingsSearchHit[];
}
