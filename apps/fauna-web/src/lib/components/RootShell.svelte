<script lang="ts">
  // The app shell — every route's frame, launch routing, the session-start
  // feeders. It used to be the root `+layout.svelte`; it moved here so the root
  // layout can render the identity store's unlock gate in its place, and none
  // of this script (whose registry reads would see a locked store as "no
  // account") runs before the store serves reads (`UnlockGate.svelte`;
  // `web.md` § Identity store at rest → *Unlock comes before launch routing*).
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { onMount } from 'svelte';
  import { identity, contacts, connectionStatus, onSignedInActorChange, signedInIdentity, familyTabGated, familyStatusTick } from '#lib/store';
  import { t } from '#lib/i18n/strings';
  import {
    selfHealDeploymentSeedCustody,
    reportHostAddress,
    refreshMailEpochSchedule,
    refreshMailSubmissionTokens,
    publishSubscriberEncapsKey,
    runCriticalAlertSweep,
    runSealBackfillSweep,
    familyStatus,
    spamGetPreferences,
    type FamilyStatus,
  } from '#lib/rpc';
  import MessageBanner from '#lib/components/MessageBanner.svelte';
  import CriticalAlertsBanner from '#lib/components/CriticalAlertsBanner.svelte';
  import AppShellFrame from '#lib/components/AppShellFrame.svelte';
  import { readAdminGate } from '#lib/api';
  import { applyAdminGateRead } from '#lib/admin-gate';
  import { accountsAutoEnableRequireConfirm, accountsTabSessionMaterial } from '#lib/accounts';
  import { tabPin } from '#lib/tabPin';
  import { createConnectEdge } from '#lib/connectEdge';
  import { loadPendingFactoryReset } from '#lib/onboarding/pending-factory-reset-store';
  import { ensureLogging, ensureWasm, tokenRefreshTickSecs } from '#lib/wasm';
  import ConnectionStatusIndicator from '#lib/components/ConnectionStatusIndicator.svelte';
  import { resolveLocalized, type LocalizedText } from '#lib/i18n/localized';
  import { startReceivePoll } from '#lib/conversations';
  import { flushCuesNow } from '#lib/feed-cues';
  import { flushDraftRailsNow } from '#lib/drafts-leave-flush';
  import { startSubscriptionsAuthorPump } from '#lib/subscriptionsAuthor';
  import { rearmPush } from '#lib/push';
  // The post-succession aftermath pass — see its registration below.
  import { runSuccessionAftermath } from '#lib/rpc';
  import { successionKitOwed, staleSurfacesForPushKind, familyHasSurface } from '#lib/wasm';
  import { adminEntryPossibility } from '#lib/wasm';
  import { askPossibility } from '#lib/form-gate';
  import { onPushEvent } from '#lib/rpc';
  import { subscribeKnockToasts } from '#lib/knock-toast';
  import { clearMutedWords, loadMutedWords } from '#lib/muted-words';
  import { configStageSettled, recordAftermathLeg } from '#lib/succession-aftermath';
  import { refreshMemberReviewRoster } from '#lib/member-reviews';
  import {
    restoreSupervisionSnapshot,
    restoredGuardian,
    clearRestoredSupervision,
  } from '#lib/supervision.svelte';
  import { setGuardianHalf, setSpamPreferences } from '#lib/contentPolicy.svelte';
  import { openRegion, refreshRegion } from '#lib/region.svelte';
  import { openNestRules, refreshNestRules } from '#lib/nestRules.svelte';
  import NestRulesNotice from '#lib/components/NestRulesNotice.svelte';
  import { setWardAsksFromStatus } from '#lib/wardAsks.svelte';
  import {
    currentLockMessage,
    setWardScreenTime,
    tickUsageHeartbeat,
  } from '#lib/screenTime.svelte';
  import { IDS } from '#lib/generated/uiIds';
  import { layout, startLayoutObserver } from '#lib/layout.svelte';
  import { NAV_TABS, BAR_TABS, MORE_PATH, onBar, gatedTabs } from '#lib/nav-tabs.svelte';

  let { children } = $props();

  if (typeof window !== 'undefined') {
    // The SPA's one width observer (`#lib/layout`): it decides the layout
    // class from the window through the shared core and writes it on the root
    // element, which every shell and page keys its CSS on.
    startLayoutObserver();
    // Install the ring-only logging subscriber at SPA boot (observability.md
    // § Surfaces / § Persistence & privacy — Web): the shared `fauna_log::RingLayer`
    // + browser console, no on-disk file. Seeds a startup line so the Settings →
    // Logs page is never empty on first open. Memoized + awaitable (the Logs
    // page awaits the same promise before reading the ring, so the read never
    // races this async install). Fire-and-forget here.
    void ensureLogging();
    // Start the app-wide conversations receive poll (both rails: the FaunaMls MLS
    // DM backstop — drainInbox + pollConversations — and the SMTP receive rail).
    // Started here (not gated on the current route / a present session) because
    // the layout mounts once: if the app first loaded before login, an
    // onMount-gated start would never fire on a later login. The loop self-gates
    // — it no-ops each tick until an identity appears; the FaunaMls drain runs
    // whenever the real backend is wired, the SMTP poll waits for mail-enable.
    // Fire-and-forget; idempotent.
    void startReceivePoll();
    // Start the app-wide author auto-approve pump (the browser twin of linux's
    // AuthSuccess `subscriptions_author::start` + windows `SubscriptionsAuthorPump`):
    // on connect it runs one shared `subscriptionsReconcileOnce` tick (resume then
    // drain), then re-ticks on the same receive cadence. This is what grants a
    // queued encrypted-mode FOLLOW with no manual approve — the nest can't mint the
    // KeyBlob, so the author's own client must (monetization.md § grant path 2).
    // Self-gating (no-ops until an identity appears); fire-and-forget; idempotent.
    void startSubscriptionsAuthorPump();
    // Keep this browser's push subscription pointed at whoever is signed in
    // now (succession-aftermath.md § Implementation status today — "a
    // successor's own device does not re-subscribe to push"). The handler
    // fires on every identity settle, first load included, so a reload after
    // a succession lands here with no Settings visit required; the handler
    // itself no-ops unless this browser already holds a push subscription.
    //
    // All three handlers here are `onSignedInActorChange`, not `onActorChange`:
    // each dials the home nest, and an identity the wizard committed before its
    // account exists has none — its dial would reach the box about to be
    // claimed and stop the WS-RPC client for good on `not_registered`. They are
    // held back until the `LoggedIn` terminal records the nest and delivers
    // them.
    // Run the post-succession aftermath — the ordered pass
    // a successor's first authenticated session owes (`succession-aftermath.md`
    // § Re-key scope → the `BackupKey` corpus row; `succession-aftermath.md`
    // owns the wider pass). The browser twin of tui's `session.rs` hook, over
    // the same shared driver.
    //
    // The legs restore backups, trusts and drafts, and burn the mail
    // credentials the retired seed's holder would otherwise keep reading with.
    // (Before the `__config` rail retired at closure step (6), a leg 1 also
    // re-sealed the blob; see `docs/goal/architecture/config-dissolution.md`.)
    //
    // Registered FIRST among the actor-change handlers on purpose — they fire
    // in insertion order, and the account-state readers elsewhere in the app
    // benefit from the pass starting ahead of them. ⚠ That is a HEAD START, not a
    // barrier: this is fire-and-forget (as is every other handler here), so a
    // reader can still lose the race by a round trip. What makes that
    // acceptable rather than hidden is that those readers self-heal — they
    // re-read on the nav edge or the next poll tick. tui's hook declares the
    // same residual for the same reason. (The barriers *inside* the pass are
    // real ones; that is what the shared driver exists to state once.)
    //
    // Free for an identity that never succeeded (no predecessors ⇒ it returns
    // before any round trip), which is why this is unconditional rather than
    // gated on detecting a succession. Idempotent, so a reload after a
    // completed pass costs one `get` per plane. Log-only: a failure here must
    // not break launch, and the next actor settle retries.
    onSignedInActorChange(async (id) => {
      try {
        // Logged UNCONDITIONALLY, including the boring `not-a-successor`. The
        // browser console ring is bridge-captured and readable from a test
        // (`drivers/web.py::console_log`), and every failure mode of this pass
        // is silent by construction — "not-a-successor" is what a MISSING
        // predecessor link looks like, and it is indistinguishable from a
        // healthy non-successor unless the line is here. That exact ambiguity
        // cost a 30-minute e2e cycle on 2026-08-20.
        console.info(
          '[succession] aftermath:',
          await runSuccessionAftermath(id.secretHex, recordAftermathLeg),
        );
      } catch (e) {
        console.warn('[succession] aftermath failed; will retry on next sign-in:', e);
      }
    });
    // The unattested-member roster, read BEHIND the raise — the first of the
    // two refresh points `succession-aftermath.md` § Propagation → *MLS
    // groups* fixes, and what makes a successor's FIRST session show the
    // marks the ceremony it just ran produced. The raise is the
    // post-store-ready pass's (the roster rests on the succession ledger in
    // this tab's account store), which reports `configStageSettled` when its
    // raises have had their turn — unconditionally, because items raised by
    // *earlier* ceremonies are already at rest and a refused raise must not
    // also leave a flagged person unmarked.
    configStageSettled.subscribe((settled) => {
      const id = $identity;
      if (settled > 0 && id) void refreshMemberReviewRoster();
    });
    onSignedInActorChange((id) => void rearmPush(id));

    // Leave-flush (`reserved-folders.md` § The leave-flush promise, row 481):
    // web's leave door is the tab-leave events the browser actually
    // delivers — `visibilitychange` to `hidden` fires reliably (backgrounding
    // a tab, not necessarily closing it — the browser twin of a phone app
    // moving to the background) and `pagehide` is the last signal before an
    // actual unload. The goal doc states plainly that a browser grants no
    // reliable async work after either event, so this is deliberately
    // best-effort — same posture as every other handler in this block
    // (fire-and-forget), just with no guarantee the write lands before the
    // tab is gone. Each rail's own flush is a no-op when nothing is open on
    // that rail (no manager / no held draft). Sign-out is the other leave door
    // and awaits the same body (`#lib/drafts-leave-flush`).
    // The engagement-cue rollup rides the same last signal
    // (engagement-cues.md § At rest: put on background/close): end the live
    // capture's exposures, then put the sealed rollup.
    const flushAllNow = () => {
      void flushDraftRailsNow();
      flushCuesNow();
    };
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'hidden') flushAllNow();
    });
    window.addEventListener('pagehide', flushAllNow);
    // The succession's CLOSING ACT — land this launch where the kit renders.
    //
    // Only the NAVIGATION is here; the mint is the Recovery Kit section's own,
    // from its hydrate, so the secret lands in the state that renders it. That
    // split is apple's (each target's launch sets `selectedSettingsPage =
    // .account`; `RecoveryKitVM.dischargeOwedSuccessionKit` mints) and it is
    // forced by the order the goal doc makes load-bearing: entering Account
    // CLEARS any kit on screen (the shown-once custody rule), so a mint that
    // landed before the navigation would be wiped by the navigation itself.
    //
    // A peek, never a claim — one reader decides where to land, exactly one
    // claimant performs. Fires at most once per succession: `successionKitOwed`
    // is false on every ordinary sign-in, so this costs one sessionStorage read
    // at boot and navigates nobody who is not a fresh successor.
    onSignedInActorChange(async (id) => {
      try {
        if (await successionKitOwed(id.actorId)) {
          console.info('[succession] the successor owes itself a kit — landing on Account');
          await goto('/app/settings/account', { replaceState: true });
          console.info('[succession] landed on', window.location.pathname);
        }
      } catch (e) {
        // Log-only, like the aftermath above: a failed read must not break
        // launch, and the obligation is still recorded — the section discharges
        // it whenever the user next opens Account.
        console.warn('[succession] could not check for an owed kit:', e);
      }
    });
  }

  let isOnboarding = $derived(page.url.pathname.startsWith('/app/onboarding'));
  // The admin shell is a vertical sidebar-swap (admin.md § Navigation model):
  // while in `/app/admin` the admin layout renders its OWN shell whose rail
  // takes over the sidebar slot, so the root layout yields the full viewport
  // (same bare-canvas bypass as onboarding) — the normal nav is replaced in
  // place, not shown beside a horizontal admin nav-bar.
  let isAdmin = $derived(page.url.pathname.startsWith('/app/admin'));
  // The Settings shell is the same vertical sidebar-swap (settings.md
  // § Navigation model, ratified 2026-06-03 — parallel to admin): while in
  // `/app/settings` the settings layout (routes/settings/+layout.svelte)
  // renders its OWN rail (settings-nav-back atop + the flat sub-page list)
  // that replaces the app sidebar in place, so the root layout yields the
  // full viewport here too. `settings-nav-back` swaps it back to the app.
  let isSettings = $derived(page.url.pathname.startsWith('/app/settings'));

  // Whether the current identity is a nest admin — gates the `admin-tab` nav
  // entry (admin.md § Navigation model: a single gated admin entry, shown only
  // when `am-i-admin` passes, opens the admin shell). This is the canonical
  // nav-row entry the linux/windows reference clients render and that ui.yaml's
  // `navigation.gated_tabs` now declares + lint-enforces; web previously only
  // inlined an untagged link into Settings (the drift this closes). The check
  // is fail-closed: the gate starts closed and opens on a successful admin reply.
  //
  // Re-read on every connection-state change (`transport.md` `admin_gate`: a login
  // read that finds no nest fails closed, and only a re-read shows the entry). A
  // FAILED read moves nothing (`applyAdminGateRead`); the once-per-session effects
  // below fire on the false→true transition only. An actor change resets the gate.
  let userIsAdmin = $state(false);
  /** The `admin-tab`'s shared answer (`admin_entry_possibility`): absent for a
   *  non-admin, and not offered while it cannot be read yet (`admin.md`
   *  § Errors & edge cases, *Role and state gates answer one `Possibility`
   *  too*). */
  const adminEntryShown = $derived.by(() => {
    const answer = askPossibility(() => adminEntryPossibility(userIsAdmin));
    return answer !== null && answer.state !== 'absent';
  });
  let adminGateActor: string | null = null;
  $effect(() => {
    const id = $signedInIdentity;
    const secret = id?.secretHex;
    void $connectionStatus;
    if (!secret) {
      userIsAdmin = false;
      adminGateActor = null;
      return;
    }
    const actor = id.actorId ?? null;
    if (actor !== adminGateActor) {
      adminGateActor = actor;
      userIsAdmin = false;
    }
    readAdminGate(secret)
      .then((read) => {
        // A reply fired under a previous actor is dropped.
        if (actor !== adminGateActor) return;
        const { gate, becameAdmin } = applyAdminGateRead(userIsAdmin, read);
        userIsAdmin = gate;
        const ok = becameAdmin; // the false→true transition: the once-per-session effects
        // The Stage-2 admin auto-default (long-term-store.md § Multi-account
        // evolution → Per-account re-auth): every am-i-admin=true observation
        // auto-enables the observed account's require-confirm flag — unless the
        // user ever touched its toggle (require_confirm_user_set pins their
        // choice; the shared registry enforces both halves, so this is
        // idempotent and never flips OFF). This nav-gate probe is web's
        // canonical observation point: it re-fires on every page load and every
        // identity change, including the post-switch reload. Keyed to the
        // OBSERVED identity's own actor id — never the registry's active
        // pointer — so a mid-append transient identity can't flag the wrong
        // account. Fire-and-forget: a UX default is never worth failing the
        // nav gate over (e.g. the observed identity isn't registry-held yet).
        if (ok && id.actorId) {
          accountsAutoEnableRequireConfirm(id.actorId).catch(() => {});
        }
      })
      .catch(() => { /* a failed read moves nothing */ });
  });

  // The caller's family relationships (family-safety.md § App surface) — ONE
  // `fauna.family.status` read gates BOTH the `family-tab` nav entry (shown when
  // the status returns any relationship, guardian or supervised — ui.yaml
  // `navigation.gated_tabs`, exactly like `admin-tab`'s `am-i-admin` gate) and the
  // permanent global `supervised-indicator` (rendered on every page when this
  // account is supervised). Re-read on each connection-state change so the gate
  // resolves as soon as the socket comes up (and re-resolves after a reconnect /
  // a graduation).
  //
  // A FAILED read keeps the last-known state (family-safety.md § Content
  // policy, the unfetched-policy ruling clause 1): "read failed" and "read
  // says unsupervised" are different facts, and this read re-fires exactly
  // when it is least likely to succeed (boot, WS reconnect) — the old
  // `catch → famStatus = null` cleared a supervised ward's screen-time lock
  // inputs on any reconnect blip, the same latent defect linux's status
  // producer had. State moves only on a successful read or on the actor
  // change below (the one other transition clause 1 permits).
  let famStatus = $state<FamilyStatus | null>(null);
  // Restore the last-known supervision snapshot when the identity becomes
  // known — at launch, ahead of the first read landing (clause 2), and again
  // on every actor change. The same guard is what drops the OUTGOING actor's
  // famStatus on a switch, so a failed read for the incoming actor can never
  // leave the previous actor's supervision rendering.
  let restoredForActor: string | null = null;
  $effect(() => {
    const actorId = $identity?.actorId ?? null;
    if (actorId === restoredForActor) return;
    restoredForActor = actorId;
    famStatus = null;
    if (actorId) void restoreSupervisionSnapshot(actorId);
  });
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    void $connectionStatus;
    void $familyStatusTick;
    if (!secret) {
      famStatus = null;
      return;
    }
    familyStatus(secret)
      .then((s) => {
        famStatus = s;
        // The content floor + Guardian Notify move with this read too — off the
        // reply's gated `supervision` fold, never raw `policy`. This effect is
        // the ONE status read that re-fires on a WS reconnect (clause 1's second
        // moment): the social surfaces hydrate only on mount and a reconnect
        // remounts nothing, so without this a guardian's edit bound only at the
        // ward's next login.
        setGuardianHalf(s.supervision.content_policy, s.supervision.content_notify);
        // …and the ward's own outstanding asks (the durable half of the
        // contacts / profile / bridges ask surfaces), gated on supervised_by.
        setWardAsksFromStatus(s);
        // The live reply supersedes any restored fallback (the wasm choke
        // point has already re-persisted the snapshot from it).
        clearRestoredSupervision();
      })
      .catch(() => {
        // Clause 1: no information — keep whatever the last successful read
        // (or the launch restore) established.
      });
    // The viewer's own spam thresholds ride the same moment (family-client-
    // enforcement.md § Content policy: re-read on every WS reconnect), so a
    // read that lost the socket cannot leave the own-threshold collapse off for
    // the session. A failed read keeps the loaded thresholds; a reply fired
    // under a previous actor is dropped — the actor-scoped reset clears the
    // state but cannot stop a late reply.
    const firedFor = $signedInIdentity?.actorId ?? null;
    spamGetPreferences(secret)
      .then((prefs) => {
        if (($signedInIdentity?.actorId ?? null) !== firedFor) return;
        setSpamPreferences(prefs.spam_threshold, prefs.phishing_threshold);
      })
      .catch(() => {});
  });
  // Widened for the transfer handshake (family-safety.md § Graduation &
  // transfer → Visibility): a PROPOSED guardian may have no other family
  // relationship, and without the incoming_transfers arm they could never
  // reach the prompt. (A pending outgoing proposal implies wards > 0, so that
  // arm is already covered; stated in ui.yaml's gated_tabs note.) The
  // restored-supervision fallback keeps the tab reachable for a supervised
  // ward before/without a successful read — the ward must always be able to
  // see who supervises them (the same gate tui's snapshot restore drives).
  // The live arm is the shared rule (`fauna_client_family::forms::
  // has_family_surface`), never an SPA-local re-derivation; a status read only
  // lands once the wasm core is up, so the face is callable whenever it runs.
  let hasFamilyRelationship = $derived(
    (!!famStatus &&
      familyHasSurface(
        !!famStatus.supervised_by,
        famStatus.wards?.length ?? 0,
        famStatus.incoming_transfers?.length ?? 0,
      )) ||
      restoredGuardian() !== null,
  );
  // Published for the Notifications tap-through, which routes into the Family
  // page only while this same gate is open.
  $effect(() => { familyTabGated.set(hasFamilyRelationship); });
  // The supervised indicator's guardian: the live read when one has landed,
  // else the restored last-known supervision (transparency invariant 4 —
  // supervision is never silent, a cold offline launch included).
  let supervisedHandle = $derived(famStatus?.supervised_by?.handle ?? restoredGuardian());

  // Screen time (family-safety.md § Screen time): the same status read that
  // gates the indicator also feeds the lock's inputs, so no second RPC exists
  // and the two supervised surfaces can never disagree about who the guardian
  // is. Both come off the reply's `supervision` fold, whose graduation gate keeps
  // a guardian-less reply's leftover policy from locking anyone. The family
  // page re-runs `setWardScreenTime` from its own read, which is what makes a
  // guardian's edit bind without a reconnect.
  $effect(() => {
    setWardScreenTime(
      famStatus?.supervision.screen_time,
      famStatus?.supervision.supervised_by?.handle ?? null,
      famStatus?.usage_today_minutes,
    );
  });
  // The lock verdict is time-dependent, so it is re-asked on every navigation
  // and on a one-minute tick — the resolution of the policy itself (both window
  // bounds and the budget are whole minutes), so a finer tick cannot change an
  // answer. `lockTick` exists purely to invalidate the derived below.
  // The same tick drives the screen-time usage heartbeat (§ Screen time — the
  // budget half). One minute is also what the shared engine's accrual step
  // requires of a caller: it credits at most one step per call, so a slower
  // tick would silently under-count real use. Whether a report actually goes
  // out is the engine's own cadence decision, not this timer's.
  let lockTick = $state(0);
  // The blessed-grant auto-renew loop (`#lib/nests-auto-renew`): a pass as the
  // signed-in app comes up, then every `AUTO_RENEW_CHECK_SECS`; restarted when
  // the identity changes.
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!secret) return;
    let stop: (() => void) | null = null;
    let cancelled = false;
    void import('#lib/nests-auto-renew').then((m) => {
      if (!cancelled) stop = m.startNestsAutoRenew(secret);
    });
    return () => {
      cancelled = true;
      stop?.();
    };
  });
  // The certificate auto-renew tick (`#lib/cert-auto-renew`, `tls-certificates.md`
  // § C.3 — any synced admin device renews, web included): the shared
  // `autoRenewScan` / `autoRenewIssue` on the shared six-hour cadence, for as long
  // as a signed-in ADMIN's tab is open. Gated on the admin gate (the scan's RPCs
  // are Admin-only), restarted when the identity changes, stopped when the gate
  // closes.
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!secret || !userIsAdmin) return;
    let stop: (() => void) | null = null;
    let cancelled = false;
    void import('#lib/cert-auto-renew').then((m) => {
      if (!cancelled) stop = m.startCertAutoRenew(secret);
    });
    return () => {
      cancelled = true;
      stop?.();
    };
  });
  $effect(() => {
    const timer = setInterval(() => {
      lockTick += 1;
      const secret = $signedInIdentity?.secretHex;
      if (secret) void tickUsageHeartbeat(secret);
      if (secret) void refreshRegion(secret, false);
    }, 60_000);
    return () => clearInterval(timer);
  });
  let screenLock = $derived.by(() => {
    void lockTick;
    void famStatus;
    return currentLockMessage();
  });
  // The Family page stays reachable read-only while locked — the ward must
  // always be able to see who supervises them and what the policy is.
  let onFamilyPage = $derived(page.url.pathname.startsWith('/app/family'));

  // The deployment-seed custody leg's post-auth edge (box-recovery.md § The
  // plane-era recovery floor, (c) The writes) — the ONLY capture of this box's
  // deployment seed onto the account plane: no claim-time capture, no fan-out.
  // Fired on EVERY connect (each transition into `connected`, and each identity
  // change): the leg runs at whichever of this edge and the account runtime's
  // store-ready edge lands second, and at every later post-auth edge, so a
  // transient failure is retried at the next one. The steady state (the plane
  // already holds this box) makes no round trip. A run that ends with custody
  // unconfirmed for an admin of this nest warns on the shell's message banner —
  // from either edge, through the sink handed over here. A later run that leaves
  // nothing owed hands the cleared mark (`null`) with the custody warnings, and
  // the banner takes its warning down only while it still shows one of them
  // (`fauna_client_config::is_custody_leg_warning`; `#lib/message-update`).
  function surfaceRecoveryCustodyWarning(
    warning: LocalizedText | null,
    custodyWarnings?: LocalizedText[],
  ): void {
    const detail =
      warning === null
        ? { withdrawWarning: (custodyWarnings ?? []).map((w) => resolveLocalized(w)) }
        : { warning: resolveLocalized(warning) };
    window.dispatchEvent(new CustomEvent('fauna-message-update', { detail }));
  }
  let seedCustodyEdgeFor: string | null = null;
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!secret || $connectionStatus !== 'connected') {
      // Leaving `connected` arms the next post-auth edge.
      seedCustodyEdgeFor = null;
      return;
    }
    if (seedCustodyEdgeFor === secret) return;
    seedCustodyEdgeFor = secret;
    void selfHealDeploymentSeedCustody(secret, surfaceRecoveryCustodyWarning).catch((e) => {
      // Rejects only on a malformed secret or a dead socket — the next
      // connect re-runs it.
      console.warn('deployment-seed custody leg failed (best-effort):', e);
    });
  });

  // Refresh the published mail content-sealing epoch schedule at EVERY
  // post-auth edge — each transition into `connected`, so a reconnect of the
  // SPA's socket re-runs it (`mail-credentials.md` § Hard revoke → *Published
  // before the nest moves*, rule (4); `encryption-at-rest.md` § Capability
  // tiering → Content-sealing epochs). A no-op when mail isn't enabled;
  // without it a schedule published at enable-mail time slides stale past the
  // publish horizon, and a sibling that listed before a rotation keeps
  // sealing under the old epoch until its next launch. The design's
  // degradation (seal under the newest published epoch) covers any gap
  // safely, so a failure here is never surfaced to the user.
  const mailEpochEdge = createConnectEdge();
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!mailEpochEdge(secret, $connectionStatus) || !secret) return;
    void refreshMailEpochSchedule(secret).catch((e) => {
      // Best-effort — re-converges on the next connect.
      console.warn('mail epoch schedule refresh failed (best-effort):', e);
    });
    runSubmissionTokenRefresh(secret);
  });

  // The background submission-token refresh (`mail-credentials.md` §
  // Architectural rules, rule 10): the epoch edge above runs it on every
  // connect, and this tick once a day in between — a tab that stays connected
  // for weeks must still re-mint inside the 7-day cadence. The web twin of the
  // native trigger `rpc_glue::refresh_epoch_schedule_on_every_connect`; the
  // cadence, the due test and the clock are all shared Rust.
  function runSubmissionTokenRefresh(secret: string): void {
    void refreshMailSubmissionTokens(secret)
      .then((n) => {
        // tier_3 `test_mail_submission_token_refresh.py` waits on this line's
        // "re-minted" — the native trigger's own log line, word for word.
        if (n > 0) console.info(`mail submission-token refresh: re-minted ${n} token(s)`);
      })
      .catch((e) => {
        console.warn('mail submission-token refresh failed (best-effort; retried next connect or tick):', e);
      });
  }
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!secret || $connectionStatus !== 'connected') return;
    const timer = setInterval(() => runSubmissionTokenRefresh(secret), tokenRefreshTickSecs() * 1000);
    return () => clearInterval(timer);
  });

  // Publish the subscriber encapsulation-key registry entry at the same
  // post-auth edge (`post-quantum.md` § surface B): idempotent, best-effort,
  // mirroring linux's `publish_subscriber_encaps_key`.
  let didPublishEncapsKey = false;
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (didPublishEncapsKey || !secret || $connectionStatus !== 'connected') return;
    didPublishEncapsKey = true;
    void publishSubscriberEncapsKey(secret).catch((e) => {
      console.warn('subscriber encaps key publish failed (best-effort):', e);
    });
  });

  // The region content plane (`region-blocking.md` § How an app obtains its
  // region's policy): the device's plane opens at boot, its persisted record
  // loaded AHEAD of the first fetch, and asks the session's nest (the relay) at
  // every connect; the minute tick below re-asks on the shared cadence. The
  // plane is the device's — an identity change only resets its refresh clock
  // (`#lib/region.svelte`'s actor-scoped reset).
  onMount(() => {
    void openRegion().catch((e) => console.warn('region plane failed to open:', e));
  });
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!secret || $connectionStatus !== 'connected') return;
    void refreshRegion(secret, true);
  });

  // The nest's published rules (`nest-rules.md` § The nest content policy →
  // *Carriage*): the book opens at boot with its persisted records loaded, and the
  // session nest's self-description is read at every connect (each transition
  // into `connected` — which is also the reconnect sweep) and again on every
  // `nest_info` push, the nest's `fauna.nest.info_changed` on an accepted rules
  // write. A change shows the one-line notice below.
  onMount(() => {
    void openNestRules().catch((e) => console.warn('nest rules failed to open:', e));
  });
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!secret || $connectionStatus !== 'connected') return;
    void refreshNestRules(secret);
  });
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!secret) return;
    return onPushEvent((kind) => {
      if (staleSurfacesForPushKind(kind).nest_info) void refreshNestRules(secret);
    });
  });

  // The knock toast (`notifications.md` § Localized body, *The knock toast*):
  // one app-wide arm for the signed-in session, over the session-held muted
  // list its rule-6 gate reads — loaded here at sign-in (tui's login load), so
  // a fresh tab withholds a muted knock without a Settings visit. Keyed on the
  // secret: an actor switch drops the old list and re-arms.
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (!secret) return;
    clearMutedWords();
    void loadMutedWords(secret).catch((e) => console.warn('muted words failed to load:', e));
    return subscribeKnockToasts();
  });

  // Report the nest's PUBLIC IP once per session at the same universal post-auth
  // point (the web twin of linux's post-auth `report_host_address` + the native
  // FFI): the admin client tells the nest its public host-address so ACME HTTP-01
  // gates on the strong resolve-check (`domains-and-tls-bootstrap.md`
  // § Host-address acquisition). Admin-gated (`set_host_address` is Admin-only, so
  // gating avoids a pointless failing RPC on every non-admin connect) and fired
  // once; idempotent last-writer-wins nest-side. Fire-and-forget — a
  // `skipped_no_public_ip` on a LAN box is normal, never publishes a private address.
  let didReportHost = false;
  $effect(() => {
    const secret = $signedInIdentity?.secretHex;
    if (didReportHost || !secret || !userIsAdmin || $connectionStatus !== 'connected') return;
    didReportHost = true;
    void reportHostAddress(secret).catch((e) => {
      // Non-fatal — the nest keeps its self-signed floor + weak gate; the next
      // connect retries.
      console.warn('host-address report failed (best-effort):', e);
    });
  });

  // Run the feeders that have no page of their own, at the same universal
  // post-auth point (`critical-alerts.md` § Mechanism → Who runs the
  // detector) — the web twin of tui's `session::establish` call. Fire-and-forget; sweeps
  // immediately and then every `RE_SWEEP_INTERVAL_SECS` for as long as the
  // identity lives — a standing alert (if any) is left alone on a failed
  // sweep and the next one retries.
  //
  // Guarded on the `identity` store's OBJECT, not a plain "ever ran" boolean:
  // a plain boolean latches true forever after the first authenticated
  // actor, so a later actor switch (or a same-actor re-establish, both
  // reachable without a page reload) would never sweep again — the SPA's
  // twin of linux's `apply_session_patch` gap, found the same way: `test_alert_sweep_directory_feeders_e2e.py`'s
  // sweep-driven path re-sets the SAME actor's identity to simulate a fresh
  // session establishment. `identity.set()` is a plain Svelte `writable` —
  // every call hands subscribers a fresh object, even with identical field
  // values — so comparing the object reference (not `secretHex`) is what
  // lets a same-actor re-establish re-trigger the sweep.
  let sweptForIdentity: unknown = undefined;
  $effect(() => {
    const id = $signedInIdentity;
    const secret = id?.secretHex;
    if (!secret || $connectionStatus !== 'connected' || sweptForIdentity === id) return;
    sweptForIdentity = id;
    void runCriticalAlertSweep(secret).catch((e) => {
      console.warn('session-start critical-alert sweep failed (best-effort):', e);
    });
    // The S8 seal-backfill sweep rides the SAME re-establish gate (one pass per
    // identity, not per navigation) — web's D1/D3 leg, the last client to get
    // one. Fire-and-forget beside the alert sweep: it stamps sealed siblings a
    // prior unwired session left plaintext-only, and every failure mode inside
    // it is already best-effort (`path-sealing.md` § Implementation status
    // today).
    void runSealBackfillSweep(secret).catch((e) => {
      console.warn('session-start seal-backfill sweep failed (best-effort):', e);
    });
  });

  // SINGLE OWNER of the `/app` root-index redirect (one owner per claim). This
  // guard alone decides where an app-root entry lands; the root
  // `+page.svelte` deliberately no longer redirects. It used to `goto`
  // `/app/conversations` from its own onMount, racing this guard — the winner
  // decided only by Svelte's child-before-parent onMount order (the page fires
  // first, this layout's `goto` fires second and supersedes it). That "two
  // owners" shape is correct today by ordering luck alone; a later timing change
  // (or a third redirect) could silently invert it and strand an unauthenticated
  // user on the feed. Folding both decisions here removes the race.
  //
  // Two decisions, in order:
  //  1. No credentials — OR a pending factory-reset slot present — ⇒ onboarding.
  //     The launch machine (which boot-reconciles the slot: pre-fill the claim
  //     page on a wiped box, or clear a stale slot on a still-claimed one) only
  //     runs on the onboarding route, so a client that crashed mid-factory-reset
  //     lands here with credentials still present and, without this, is stranded
  //     on the feed unable to re-claim its wiped box — a client-unrecoverable
  //     state the invariant forbids (nest/common.md § Client-state
  //     recoverability, CR-1/CR-2). The slot is this tab's account's per-actor
  //     row (a tab pinned to a non-active account reads its own, CR-3), read
  //     through the SAME registry accessor the launch machine routes on
  //     (`loadPendingFactoryReset`), so the gate and the machine can never
  //     disagree.
  //  2. Authenticated and sitting on the bare index ⇒ the default landing page
  //     (Conversations) — the role the removed `+page.svelte` redirect filled.
  //
  // Matches the root both with and without a trailing slash: the nest mounts the
  // SPA at `/app` (nest_service("/app", …)) and its info page links to bare
  // `/app`, so an entry can arrive as either `/app` or `/app/` (SvelteKit
  // normalises the former, but the guard does not depend on that).
  // `wasmSettled` is the second pass of the same guard, after `ensureWasm()` —
  // see the deferral below for why it exists rather than a bare re-read.
  function routeAppRoot(wasmSettled = false) {
    if (typeof window === 'undefined') return;
    // `: string` widens SvelteKit's generated `Pathname` union, which (per the
    // route tree) has no literal member equal to bare `/app` — every member
    // carries a `/`-prefixed suffix. That's a real type-vs-runtime gap here:
    // the raw initial-load `pathname` genuinely can be exactly `/app` before
    // any client-side routing has normalised it (see the comment above), so
    // the equality checks below are correct at runtime even though the
    // generated type disagrees.
    const path: string = page.url.pathname;
    const inApp = path === '/app' || path.startsWith('/app/');
    if (!inApp) return;
    // The identity is read through the registry: a PINNED tab by ITS OWN
    // account's rows, an unpinned one by the active account's
    // (`account-scoping.md` § Concurrent instances → *Session identity resolves
    // through the session's account*). Judging a pinned secondary by the
    // *active* account would divert it to onboarding whenever the two differ —
    // and a secondary must never enter the wizard anyway, since the onboarding
    // scratchpad belongs to the primary.
    const pinnedAccount = tabPin();
    const material = accountsTabSessionMaterial();
    // ⚠ Unreadable is NOT unauthenticated. This guard runs in `onMount` and the
    // registry read needs wasm, whose init is async — so a tab can reach here
    // before the module is up, and answering "no credentials" then would bounce
    // a perfectly signed-in tab into the wizard. So a first pass that reads
    // nothing waits for wasm and re-runs; only the second pass's answer is
    // evidence.
    //
    // ⚠ And a bare `return` would PARK the tab, a client-unrecoverable state
    // (nest/common.md § Client-state recoverability): the bare index
    // deliberately runs no `identity.init()` of its own (`routes/+page.svelte`
    // is empty precisely because this guard owns the redirect), so a guard that
    // defers must own the resumption.
    if (material === undefined && !wasmSettled) {
      void ensureWasm()
        .then(() => routeAppRoot(true))
        .catch(() => { /* wasm itself failed; the page's own error path owns it */ });
      return;
    }
    // A pin that still resolves to nothing once wasm is up: the account is
    // genuinely gone, which only `init()`'s boot can clear (it drops the dead
    // pin and reloads). Call it exactly where nothing else will, the bare index.
    if (pinnedAccount && material === undefined) {
      if (path === '/app' || path === '/app/') identity.init();
      return;
    }
    const toOnboarding = () => {
      // Idempotence is load-bearing: a goto() fired during initial mount
      // recreates the tree and re-runs this guard, so an UNCONDITIONAL
      // same-URL goto here self-sustains — observed as ~47 navigations/s to
      // /app/onboarding from /app/onboarding, remounting the page forever
      // (effect_update_depth_exceeded, boot never settling, every web e2e
      // wedged; 2026-08-02). Already on onboarding ⇒ nothing to do.
      if (!page.url.pathname.startsWith('/app/onboarding')) {
        goto('/app/onboarding', { replaceState: true });
      }
    };
    if (!material?.secret_hex || !material.nest_url) {
      toOnboarding();
      return;
    }
    // Credentials present: the pending-factory-reset slot decides between
    // onboarding and the default landing. An unreadable slot reads as absent —
    // the launch machine is the slot's authoritative reconciler either way.
    void loadPendingFactoryReset()
      .catch(() => null)
      .then((pendingFactoryReset) => {
        if (pendingFactoryReset) {
          toOnboarding();
          return;
        }
        const now: string = page.url.pathname;
        if (now === '/app' || now === '/app/') {
          goto('/app/conversations', { replaceState: true });
        }
      });
  }

  onMount(() => {
    routeAppRoot();
  });

  // The primary destinations and the compact bar/hub split live in
  // `#lib/nav-tabs` (the More hub page reads the same list).
  const tabs = NAV_TABS;
  let compact = $derived(layout.cls === 'compact');
  let path = $derived(page.url.pathname);
  // A destination opened from the More hub in a compact window: everything the
  // bar does not carry, the hub itself aside.
  let underMore = $derived(compact && !onBar(path) && !path.startsWith(MORE_PATH));
  // The gated tabs' answers, for the Settings rail's compact copy of them.
  $effect(() => {
    gatedTabs.admin = adminEntryShown;
    gatedTabs.family = hasFamilyRelationship;
  });
  // Wider than compact the hub has no place: it lands on Feed (the selection
  // of any destination survives a class change through its own URL).
  $effect(() => {
    if (layout.measured && !compact && path.startsWith(MORE_PATH)) {
      void goto('/app/feed', { replaceState: true });
    }
  });
</script>

<!-- The ward's `screen-time-lock` (family-safety.md § Screen time) — a
     conditionally-present global rendered in PLACE of the page while the ward is
     outside their usage window or over their daily budget. One snippet, rendered
     from both shell branches, because the contract is "every authenticated page"
     — the same reason the critical-alerts banner sits above the bypass.
     Whether to lock and what it says are ONE shared-Rust call, so no
     screen-time logic lives in JS. The hint is a real link to the Family page,
     which stays reachable read-only from EVERY locked surface (the goal-doc
     invariant) — including the admin/settings shells, which render no sidebar
     and no supervised-indicator. /app/family itself is exempt outright. -->
{#snippet screenTimeLock()}
  <div class="screen-time-lock" data-testid={IDS.SCREEN_TIME_LOCK}>
    <h2>{t.family.screen_lock_title}</h2>
    <p data-testid={IDS.SCREEN_TIME_LOCK_MESSAGE}>{resolveLocalized(screenLock)}</p>
    <p class="hint"><a href="/app/family">{t.family.screen_lock_family_hint}</a></p>
  </div>
{/snippet}

{#if isOnboarding}
  {@render children?.()}
{:else}
  <!-- Every authenticated page, including the admin/settings shells below that
       bypass the normal sidebar layout — the critical-alerts contract is
       "every authenticated page", not "every page with a sidebar"
       (critical-alerts.md § Mechanism → Rendering contract). -->
  <CriticalAlertsBanner />
  {#if isAdmin || isSettings}
    {#if screenLock && !onFamilyPage}
      {@render screenTimeLock()}
    {:else}
      {@render children?.()}
    {/if}
  {:else}
    {#snippet sidebarContent()}
      {#if compact}
        <!-- compact: the bottom bar — Conversations / Feed / Contacts / More;
             the hub carries every other destination, and the gated tabs sit
             on the Settings root (§ Navigation model). -->
        {#each BAR_TABS as tab}
          <a
            href={tab.path}
            class="tab"
            class:active={path.startsWith(tab.path)}
            aria-label={tab.label}
            data-testid={tab.testid}
          >
            <span class="icon">{tab.icon}</span>
            <span class="label">{tab.label}</span>
          </a>
        {/each}
        <a
          href={MORE_PATH}
          class="tab"
          class:active={!onBar(path)}
          aria-label={t.common.more}
          data-testid={IDS.MORE_TAB}
        >
          <span class="icon">☰</span>
          <span class="label">{t.common.more}</span>
        </a>
      {:else}
        <div class="logo">Fauna</div>
        <ConnectionStatusIndicator />
        {#each tabs as tab}
          <a
            href={tab.path}
            class="tab"
            class:active={path.startsWith(tab.path)}
            title={tab.label}
            aria-label={tab.label}
            data-testid={tab.testid}
          >
            <span class="icon">{tab.icon}</span>
            <span class="label">{tab.label}</span>
          </a>
        {/each}
        {#if hasFamilyRelationship}
          <a
            href="/app/family"
            class="tab"
            class:active={path.startsWith('/app/family')}
            title={t.family.title}
            aria-label={t.family.title}
            data-testid={IDS.FAMILY_TAB}
          >
            <span class="icon">👪</span>
            <span class="label">{t.family.title}</span>
          </a>
        {/if}
        {#if adminEntryShown}
          <a
            href="/app/admin"
            class="tab"
            class:active={path.startsWith('/app/admin')}
            title={t.common.admin}
            aria-label={t.common.admin}
            data-testid={IDS.ADMIN_TAB}
          >
            <span class="icon">🛡️</span>
            <span class="label">{t.common.admin}</span>
          </a>
        {/if}
      {/if}
    {/snippet}
    {#snippet mainContent()}
      {#if compact}
        <!-- compact: the connection indicator the bar has no room for heads
             the content (a ui.yaml global, present on every page). -->
        <ConnectionStatusIndicator />
      {/if}
      {#if underMore}
        <a href={MORE_PATH} class="more-back" data-testid={IDS.MORE_BACK_BUTTON}>‹ {t.common.back}</a>
      {/if}
      <!-- Shell-level app-message surface (the web twin of native's content-top
           MessageBanner): shows transient cross-page warnings dispatched via the
           shared `fauna-message-update` window event — e.g. the post-onboarding
           "off-box recovery custody not saved" warning the admin-claim launch glue
           raises after navigating here (box-recovery.md § Mechanism). Renders no DOM until a message is set. -->
      <MessageBanner />
      <!-- The one-line changed notice when the session nest's rules changed
           (nest-rules.md § Acceptance at joining, and a change of rules): names
           the nest, with the way to the rules surface; adds no element id. -->
      <NestRulesNotice />
      <!-- The permanent, non-dismissable supervised indicator (family-safety.md
           § App surface — "on every page"): it lives in the shell, not per
           page, and navigates to the Family surface. Rendered only when this
           account is supervised; the text names the guardian (transparency
           invariant 4 — supervision is never silent). -->
      {#if supervisedHandle}
        <a href="/app/family" class="supervised-indicator" data-testid={IDS.SUPERVISED_INDICATOR}
          >{t.family.supervised_indicator({ guardian: supervisedHandle })}</a>
      {/if}
      {#if screenLock && !onFamilyPage}
        {@render screenTimeLock()}
      {:else}
        {@render children?.()}
      {/if}
    {/snippet}
    <AppShellFrame sidebar={sidebarContent} main={mainContent} />
  {/if}
{/if}

<style>
  .logo {
    font-size: 1.25rem;
    font-weight: 700;
    padding: 0 1rem 1rem;
    color: var(--accent);
  }
  .tab {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    padding: 0.625rem 1rem;
    color: var(--text-muted);
    transition: background 0.15s;
  }
  .tab:hover {
    background: var(--bg-hover);
    color: var(--text);
  }
  .tab.active {
    color: var(--accent);
    background: var(--bg-hover);
  }
  .icon { font-size: 1.125rem; }
  /* The lock REPLACES the page content (see the {#if} in the shell), so it
     needs no overlay positioning — and deliberately must not cover the sidebar
     or the supervised-indicator, which are the ward's two routes to the Family
     page that § Screen time requires stay reachable while locked. */
  .screen-time-lock {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.75rem;
    padding: 2rem;
    text-align: center;
  }
  .screen-time-lock .hint {
    color: var(--text-muted);
  }
  .supervised-indicator {
    display: block;
    padding: 0.5rem 0.75rem;
    margin-bottom: 0.75rem;
    border: 1px solid var(--accent, #3b82f6);
    border-radius: 6px;
    background: color-mix(in srgb, var(--accent, #3b82f6) 12%, transparent);
    color: var(--accent, #3b82f6);
    font-size: 0.875rem;
  }

  .more-back {
    display: inline-block;
    margin-bottom: 0.75rem;
    color: var(--text-muted);
  }

  /* medium: the icon rail — the label shows on hover or focus (its `title`). */
  :global(html[data-layout-class='medium']) .logo { display: none; }
  :global(html[data-layout-class='medium']) .tab { justify-content: center; padding: 0.625rem 0; }
  :global(html[data-layout-class='medium']) .tab .label { display: none; }

  /* compact: the bottom bar's four entries. */
  :global(html[data-layout-class='compact']) .tab {
    flex: 1;
    flex-direction: column;
    gap: 0.25rem;
    padding: 0.5rem 0.25rem;
    font-size: 0.75rem;
    min-width: 0;
  }
</style>
