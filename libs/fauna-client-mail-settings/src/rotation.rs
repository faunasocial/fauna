//! Resumable rotate-mail-keys algorithm.
//!
//! Authority: `docs/goal/behavior/mail-credentials.md` § Rotation
//! and recovery. The sentinel — the incoming MSEK, on the mail custody's
//! state row (`fauna.state.mail`, `MailStateRow::pending_rotation`) — lets
//! the flow resume idempotently from any crash between sentinel-set and
//! final commit. Which credentials are still owed a re-wrap is never stored:
//! it is derived from the rows' generation markers
//! ([`MailRows::owed_rewrap`], *The generation marker*), so a credential
//! another device adds mid-rotation is re-wrapped instead of dropped.

use fauna_core::data::{
    MailConfig, MailCredential, MsekFingerprint, PriorMsekRetirement, Timestamp,
};
use fauna_core::mail_rows::{MailRotationSentinel, MailStateRow};
use fauna_core::secret::SecretArray32;
use fauna_mls::wrapped_blob::derive_recipient_hpke_keypair;

use crate::credential::{Credential, derive_credential_id};
use crate::error::DispatchError;
use crate::machine::{MailSettingsMachine, fresh_msek};
use crate::state::SettingsStatus;
use crate::wrap;

/// Bound on how many times finalize re-drives the `msek` swap when a concurrent
/// peer write keeps reverting it. Each re-drive
/// is stamped strictly above the row it read, so it wins the next join unless
/// a peer is *still* writing strictly-newer state rows — pathological. On
/// exhaustion finalize surfaces a loud error with the sentinel intact
/// (resumable), never a silent reverted "success".
const MAX_ROTATION_FINALIZE_REDRIVES: u32 = 8;

/// Entry point for `MailSettingsAction::StartRotation`. Generates
/// a fresh MSEK, persists the resume sentinel, then runs the
/// re-wrap loop. Excludes any credentials the caller flagged as
/// compromised: both of their resting blobs are revoked at the nest
/// (mirroring `succession.rs`'s burn leg) and their rows carry the
/// soft-revoke marker, so a flagged credential can neither read
/// post-rotation mail nor keep authenticating outbound mail for its
/// submission token's remaining ~30 d.
pub(crate) async fn start_rotation(
    machine: &MailSettingsMachine,
    excluded_credentials: &[String],
) -> Result<(), DispatchError> {
    let mail = machine.mail_store().load().await?;
    if mail.msek.is_none() {
        return Err(DispatchError::InvalidState(
            "mail not enabled — nothing to rotate".into(),
        ));
    }
    // A rotation that did not finish is resumed, never replaced
    // (`ui/mail-settings.md` § Architectural rules 5). Its staged MSEK′ may
    // already be published and wrapped on the nest, so overwriting the
    // sentinel with a fresh one would strand it: mail sealed to that pubkey
    // with no client-side key left to open it. Refusing here is what makes the
    // per-app disabled rotate button a convenience rather than the only guard.
    if mail.pending_rotation.is_some() {
        machine.set_snapshot_from(&machine.mail_store().load_rows().await?);
        return Err(DispatchError::InvalidState(
            "a previous rotation didn't finish — resume it instead of starting another".into(),
        ));
    }

    // No mailbox — no credential row of any state: nothing rests on any nest
    // under the key (its mint put nothing there), so the rotation is
    // custody-only and calls no nest (`mail-credentials.md` § MSEK lifecycle
    // → *Every account holds the key*, ruling 6).
    if !machine.mail_store().load_rows().await?.has_mailbox() {
        return rotate_custody_only(machine, &mail).await;
    }

    let new_msek: SecretArray32 = fresh_msek().into();

    // Step (c): persist the sentinel BEFORE any nest write. The staged
    // `new_msek` is irrecoverable once the rotation provisions it, so it
    // reaches the mail custody first; the write names only the sentinel and
    // leaves the MSEK absent, which the door reads as no change
    // (`MailStateRow::written_over`), so it cannot disturb the MSEK a
    // concurrent device holds.
    machine
        .mail_store()
        .write_state(MailStateRow {
            pending_rotation: Some(MailRotationSentinel {
                new_msek: new_msek.clone(),
            }),
            ..MailStateRow::recreatable_of(&mail)
        })
        .await?;
    // The page reads the sentinel from here on: a publish refused below —
    // the nest offline, or the awaited publish refused not-ready behind a
    // long pass (`account-client-lifecycle.md` § The client-side lifecycle,
    // the awaited publish's bound) — ends the dispatch with the banner and
    // its Resume showing at once, not at the next hydrate.
    machine.set_snapshot_from(&machine.mail_store().load_rows().await?);
    // ...and to the nest's state plane, acknowledged, before the first nest
    // write below: a replica that hydrates from the nest — a sibling, or this
    // device relaunched over a fresh store — must meet the sentinel, never the
    // bare pre-rotation `msek`, beside blobs the rotation moved
    // (`mail-credentials.md` § Hard revoke → *Published before the nest
    // moves*). Unacknowledged → stop here, resumable; nothing on the nest
    // moved.
    machine.mail_store().publish().await?;

    // Revoke each excluded credential — both resting blobs at the nest, then
    // the row's soft-revoke marker, exactly the revoke gesture's order. A
    // marked row is outside every owed set, so the loop below never re-wraps
    // MSEK′ under it. The submission token is the security-relevant half:
    // without its delete an excluded ("compromised") credential can keep
    // authenticating outbound mail (their domain's DKIM) until its token
    // naturally expires (≤30 d) — `mail-credentials.md` § Compromised-credential
    // handling.
    for credential_id in excluded_credentials {
        machine
            .nest()
            .revoke_wrapped_mls_blob(machine.actor_id(), credential_id.clone())
            .await?;
        machine
            .nest()
            .revoke_wrapped_submission_token(machine.actor_id(), credential_id.clone())
            .await?;
        machine.mail_store().revoke(credential_id.clone()).await?;
    }

    drive_rotation_loop(machine, new_msek, DeploymentFlip::Assert).await
}

/// Whether a first-enable's step 4 may flip the deployment-wide mail
/// subsystem on. The page's own gestures (Enable, Resume) and the claim that
/// chose email assert it; the lost-mailbox restore run from the connect-time
/// refresh or the hydrate never does — the deployment flag is the admin's
/// choice on the box and is never re-asserted from a user's custody
/// (`mail-credentials.md` § A nest that lost the mailbox, rule 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeploymentFlip {
    Assert,
    Leave,
}

/// Entry point for `MailSettingsAction::ResumeRotation`. Reads the
/// persisted sentinel and re-runs the snapshot provision + every
/// still-owed credential re-wrap. No-op if no sentinel is present
/// (defensive — the per-app UI is expected to only surface the
/// "Resume?" banner when the sentinel is set).
pub(crate) async fn resume_rotation(machine: &MailSettingsMachine) -> Result<(), DispatchError> {
    resume_rotation_with(machine, DeploymentFlip::Assert).await
}

/// [`resume_rotation`] with the deployment flip chosen by the caller — the
/// lost-mailbox restore's door onto a carried sentinel
/// ([`MailSettingsMachine::restore_lost_mailbox`]).
pub(crate) async fn resume_rotation_with(
    machine: &MailSettingsMachine,
    flip: DeploymentFlip,
) -> Result<(), DispatchError> {
    let rows = machine.mail_store().load_rows().await?;
    let Some(sentinel) = rows.state.as_ref().and_then(|s| s.pending_rotation.clone()) else {
        return Ok(());
    };
    // The sentinel may never have reached the nest (a crash, or an offline
    // nest, between its write and `start_rotation`'s publish): publish it
    // before the loop's first nest write, as the start does.
    machine.mail_store().publish().await?;
    drive_rotation_loop(machine, sentinel.new_msek, flip).await
}

/// First-enable — the fresh arm of `EnableMail` — run as the **degenerate
/// rotation** onto the MSEK the account already holds (`msek`, minted or
/// dormant): one credential, nothing to retire (`mail-credentials.md`
/// § Partial-state-during-minting). Running it under the resume sentinel is
/// what makes a stop anywhere in its blob set — a crash, or a refused nest
/// call — read pending on every app and resume to a working mailbox, rather
/// than leave a mailbox that reads off beside blobs the nest already holds.
///
/// The degenerate shape is told apart by state alone: the sentinel names a
/// key the account already minted ([`drive_rotation_loop`]'s
/// `onto_minted_msek`), and the email flag says whether the submission tokens
/// (first-enable's step 4) are owed — so it is written here, with the
/// sentinel, before any nest call.
pub(crate) async fn first_enable(
    machine: &MailSettingsMachine,
    msek: SecretArray32,
    mail: &MailConfig,
    display_name: String,
    credential: &Credential,
) -> Result<(), DispatchError> {
    machine
        .mail_store()
        .write_state(MailStateRow {
            mail_enabled: Some(true),
            pending_rotation: Some(MailRotationSentinel {
                new_msek: msek.clone(),
            }),
            ..MailStateRow::recreatable_of(mail)
        })
        .await?;
    // The row, with its secret, BEFORE the publish and any blob wrapped
    // under it: the secret is what every later step seals under, so a stop
    // anywhere after this — the publish refused included — leaves it in
    // custody for the resume, which never mints a second credential. Its
    // generation marker is unset — the row is owed its wrap, and the loop
    // below records it once wrapped.
    let rows = machine.mail_store().load_rows().await?;
    let credential_id = derive_credential_id(&display_name, &rows.spent_credential_ids());
    machine
        .mail_store()
        .put_credential(MailCredential {
            credential_id,
            display_name,
            kind: credential.kind().into(),
            secret: credential.as_bytes().to_vec().into(),
            created_at: Timestamp::now_secs() as u64,
            updated_at: Timestamp::default(),
            wrapped_under: None,
            token_minted_at: None,
            revoked_at_unix: None,
            burned: None,
        })
        .await?;
    // The page reads the pending enable from here on (as `start_rotation`'s
    // snapshot does): a publish refused below ends the dispatch with the
    // banner and its Resume showing at once — the retry of a stopped first
    // enable is Resume, never a second Enable (`mail-credentials.md`
    // § Partial-state-during-minting).
    machine.set_snapshot_from(&machine.mail_store().load_rows().await?);
    // Published before the nest moves, as a rotation's sentinel is: a replica
    // hydrating from the nest must meet the pending enable — its credential
    // row included — never an email-off mailbox beside blobs this enable
    // provisioned. Refused — the nest offline, or the awaited publish not
    // served within its bound behind a long pass
    // (`account-client-lifecycle.md` § The client-side lifecycle, the awaited
    // publish's bound) — nothing on the nest has moved; the pending enable
    // stands, resumable.
    machine.mail_store().publish().await?;

    drive_rotation_loop(machine, msek, DeploymentFlip::Assert).await
}

/// Steps (d)–(f) of the rotation flow under the sentinel's `new_msek`;
/// idempotent re-provisioning of the snapshot is intentional — both
/// initial-start and resume paths pass through here.
async fn drive_rotation_loop(
    machine: &MailSettingsMachine,
    new_msek: SecretArray32,
    flip: DeploymentFlip,
) -> Result<(), DispatchError> {
    let rows = machine.mail_store().load_rows().await?;
    machine.set_snapshot_from(&rows);
    let mail = rows.config();
    // The sentinel names a key the account already minted: first-enable's
    // degenerate rotation ([`first_enable`]), or a rotation resumed after its
    // finalize committed the swap but before it cleared the sentinel. A
    // minted key is born in the ring — its own generation row lands before
    // the state row (`mail-credentials.md` § MSEK lifecycle → *Every account
    // holds the key*, ruling 4) — while a rotation's incoming key gets one
    // only when a later rotation retires it. So the ring answers even when
    // the key is no longer the standing one: this device's own connect-time
    // mint, which read no key either, can land after the enable read its key
    // back, and the state row's join keeps the later key; the run is still
    // the first enable it is, and still owes step 4 below.
    let onto_minted_msek = mail.msek.as_ref() == Some(&new_msek)
        || rows
            .generations
            .contains_key(&MsekFingerprint::of(&new_msek));

    // Step (d): always re-provision the snapshot under the new MSEK,
    // and re-register the new recipient-mail pubkey. Idempotent atomic
    // replace on nest; if a crash occurred before (d) we still need to
    // do it, if after the replay is free.
    //
    // The snapshot's key list is [new, old, …prior] — every generation, the
    // builder caps nothing (`owner-key-material.md` § Path B-sibling-2 →
    // *Pre-rotation mail at rest*): the new MSEK-derived recipient keypair
    // plus every outgoing one, so mail sealed to any pre-rotation pubkey
    // still opens. `mail.msek` is usually still the OLD MSEK
    // here (finalize at step (f) is what swaps it). One narrow exception:
    // a *resume* that runs after finalize already committed the swap but
    // before it cleared the sentinel sees `mail.msek == new_msek` — the
    // shared recipe's dedup (`provision_snapshot_for`) collapses that
    // genuine duplicate. (Distinct rotations have distinct random MSEKs.)
    // The outgoing generation is retired NOW as far as the snapshot is
    // concerned (its pubkey stops being published at step d); finalize records
    // its own instant, and the post-finalize re-provision below re-carries it.
    let mut mseks = vec![new_msek.to_array()];
    let mut retired_at_unix = Vec::new();
    if let Some(old) = mail.msek.as_ref().filter(|old| **old != new_msek) {
        mseks.push(old.to_array());
        retired_at_unix.push(machine.retirement_now_unix());
    }
    mseks.extend(mail.prior_mseks.iter().map(SecretArray32::to_array));
    retired_at_unix.extend(mail.prior_retired_at_unix());
    machine
        .provision_snapshot_for(&mseks, &retired_at_unix)
        .await?;

    // Publish the post-quantum ML-KEM ek alongside the new X25519 pubkey, and
    // the content-sealing-epoch schedule rederived from the new MSEK (design
    // 2026-07-18 § 5: MSEK hard-revoke resets the epoch lineage, so the
    // schedule must republish from the new root at rotation time). Same
    // publication as first-enable (`provision_mailbox_blobs`), via the shared
    // machine helpers.
    let (_, recipient_pubkey) = derive_recipient_hpke_keypair(&new_msek);
    let mlkem_ek = MailSettingsMachine::recipient_mlkem_ek_to_publish(&new_msek);
    let epoch_keys = MailSettingsMachine::epoch_seal_keys_to_publish(&new_msek);
    machine
        .nest()
        .provision_recipient_mls_pubkey(
            machine.actor_id(),
            recipient_pubkey,
            mlkem_ek,
            crate::machine::DavSealPubkeys::derive(&new_msek),
            Some(epoch_keys),
        )
        .await?;

    // Step (e): re-wrap MSEK′ under each credential still owed one — the live
    // rows not yet naming MSEK′'s generation, **re-derived from a fresh read
    // before every provision** (marked rows are outside the set, so a burn or
    // a revoke landing mid-loop is skipped, and a credential another device
    // adds mid-loop is picked up). After each provision the row's generation
    // marker records the wrap (step (e)(iii)), which is also the checkpoint a
    // resume continues from.
    let fingerprint = MsekFingerprint::of(&new_msek);
    loop {
        let rows = machine.mail_store().load_rows().await?;
        let Some(credential) = rows.owed_rewrap(&new_msek).first().map(|c| (*c).clone()) else {
            break;
        };
        if !onto_minted_msek {
            // An enable reads "Syncing", never "rotation in progress".
            machine.set_status(SettingsStatus::RotationInProgress {
                credentials_remaining: rows.owed_rewrap(&new_msek).len() as u64,
            });
        }
        let blob = wrap::seal_msek_under_credential(
            &new_msek,
            &machine.actor_id(),
            &credential.credential_id,
            &wrap_credential(&credential)?,
        )?;
        machine.nest().provision_wrapped_mls_blob(blob).await?;
        if !machine
            .mail_store()
            .mark_wrapped(credential.credential_id.clone(), fingerprint)
            .await?
        {
            // Nothing moved: the row was marked (burned/revoked) since the
            // read, or already names MSEK′. Either way the next read no longer
            // owes it — unless the store is refusing to move it at all, which
            // would loop forever; re-read and stop if it is still owed.
            let still_owed = machine
                .mail_store()
                .load_rows()
                .await?
                .owed_rewrap(&new_msek)
                .iter()
                .any(|c| c.credential_id == credential.credential_id);
            if still_owed {
                return Err(DispatchError::InvalidState(format!(
                    "rotation could not record credential {} as re-wrapped; the \
                     sentinel is left set so the rotation can resume",
                    credential.credential_id
                )));
            }
        }
    }

    // First-enable's step 4: a submission token for every live credential and
    // the mail subsystem on, while the sentinel still stands — a stop here
    // resumes here. A rotation never needs it (its tokens are sealed under the
    // credentials, which it does not change); so it runs only onto a minted
    // MSEK, and only with email on — a calendar-only mailbox has no outbound
    // half to provision. A post-swap resume of an email rotation passes this
    // gate too, harmlessly: each token is an idempotent atomic replace.
    if onto_minted_msek {
        let mail = machine.mail_store().load().await?;
        if mail.is_mail_enabled() {
            for row in mail.live_credentials() {
                machine
                    .provision_submission_token(&row.credential_id, &wrap_credential(row)?)
                    .await?;
            }
            match flip {
                DeploymentFlip::Assert => machine.turn_mail_subsystem_on().await?,
                DeploymentFlip::Leave => machine.nest().set_actor_mail_enabled(true).await?,
            }
        }
    }

    // Step (f): finalize — swap `msek` to `new_msek` and clear the sentinel,
    // **verifying the swap actually committed by reading the row back**
    // rather than trusting the write.
    //
    // Why the verify is load-bearing: the new
    // recipient pubkey is already published to nest (step d) and `new_msek` is
    // already wrapped under every credential (step e), so senders are already
    // sealing incoming mail to `new_msek`'s HPKE key. But the state row's MSEK
    // join (a deliberate-rotation latest-wins on the row's stamp —
    // `mail-credentials.md` § Cross-device finalize race) lets a concurrent
    // peer device whose state row carries the pre-rotation `msek` under a
    // newer stamp **revert our swap** when the walk merges it in — and the
    // displaced MSEK is NOT unioned into the priors (the join never unions a
    // displaced key — a generation row is written only by a mint, for the key
    // it mints, and by a finalize, for the key it retires — never for a
    // rotation's incoming key), so `new_msek` would be absent from
    // `msek`, `prior_mseks` and (once cleared) the sentinel, with NO
    // client-side flow to recover it from the nest wrapped blobs (only the
    // mail bridge unwraps them, session-local). The next rotation's grace list
    // would then omit it, eventually making mail sealed to the published new
    // pubkey undecryptable: silent mail loss from a benign cross-device race.
    //
    // So finalize loops: it keeps a sentinel carrying `new_msek` set across
    // every swap attempt (so `new_msek` stays recoverable from the custody
    // until the swap is durable), re-drives with a fresh stamp when the read
    // back shows a peer reverted the swap, and only clears the sentinel once
    // `msek == new_msek` is confirmed stored — and re-verifies after the
    // clear. On a persistent racer it errors out with the sentinel intact
    // (the rotation stays resumable), never a silent reverted success.
    // Idempotent on resume: a read already showing `msek == new_msek` just
    // clears the sentinel.
    let mut redrives = 0u32;
    loop {
        let mail = machine.mail_store().load().await?;

        if mail.msek.as_ref() == Some(&new_msek) {
            if mail.pending_rotation.is_some() {
                // The clear names the MSEK′ it clears and touches nothing
                // else, so it cannot itself revert the swap; a peer's own
                // concurrent swap still can, which is why the read back decides.
                machine
                    .mail_store()
                    .clear_rotation(new_msek.clone())
                    .await?;
                let stored = machine.mail_store().load().await?;
                if stored.msek.as_ref() == Some(&new_msek) {
                    break;
                }
                // A concurrent peer reverted the swap (and the clear with it).
                // Re-drive (bounded): the next iteration re-establishes
                // `new_msek` + the sentinel before attempting the clear again.
                redrives += 1;
                if redrives >= MAX_ROTATION_FINALIZE_REDRIVES {
                    return Err(DispatchError::InvalidState(format!(
                        "rotation finalize could not durably clear the sentinel \
                         after {redrives} attempts — a concurrent device keeps \
                         reverting the swap"
                    )));
                }
                continue;
            }
            break;
        }

        // Not yet swapped. FIRST retain the outgoing MSEK as its own
        // `generation/<fingerprint>` row — every generation is kept, uncapped
        // (`owner-key-material.md` § Path B-sibling-2 → *Pre-rotation mail at
        // rest*) — with its retirement instant (the bounded-mail mint's
        // generation seal intervals and the openers' seal-time selection;
        // the later of any recorded instant and now — the store's join keeps
        // the later one too). Written BEFORE the swap, so
        // no crash between the two can leave the outgoing generation in
        // neither `msek` nor a generation row. THEN set MSEK := new and KEEP
        // the sentinel carrying `new_msek` so it stays recoverable until
        // confirmed.
        if let Some(old) = mail.msek.clone() {
            let recorded = machine
                .mail_store()
                .load_rows()
                .await?
                .generations
                .get(&MsekFingerprint::of(&old))
                .map(|g| g.retired_at_unix);
            // The later of the recorded instant and now: the key was current
            // until this swap, and a row its MINT wrote (born in the ring,
            // `mail-credentials.md` § MSEK lifecycle → *Every account holds
            // the key*, ruling 4) carries the mint's instant, never a
            // retirement's. A row an earlier attempt of this finalize wrote
            // is kept when it is the later (a clock that stepped back).
            let now = machine.retirement_now_unix();
            let retired_at_unix = recorded.map_or(now, |r| r.max(now));
            machine
                .mail_store()
                .retire_generation(PriorMsekRetirement {
                    msek: old,
                    retired_at_unix,
                })
                .await?;
        }
        machine
            .mail_store()
            .write_state(MailStateRow {
                msek: Some(new_msek.clone()),
                pending_rotation: Some(MailRotationSentinel {
                    new_msek: new_msek.clone(),
                }),
                ..MailStateRow::recreatable_of(&mail)
            })
            .await?;
        let stored = machine.mail_store().load().await?;
        if stored.msek.as_ref() == Some(&new_msek) {
            // Swap committed; the next loop iteration clears the sentinel.
            continue;
        }

        // A concurrent peer write reverted the swap. Re-drive (bounded).
        redrives += 1;
        if redrives >= MAX_ROTATION_FINALIZE_REDRIVES {
            return Err(DispatchError::InvalidState(format!(
                "rotation finalize could not commit the msek swap after {redrives} \
                 attempts — a concurrent device keeps reverting it; the sentinel is \
                 left set so the rotation can resume"
            )));
        }
    }
    // The snapshot must carry the retirement instants finalize RECORDED, not
    // step (d)'s clock read for the outgoing generation, which precedes them
    // by the whole re-wrap loop (seconds to minutes) — or the openers'
    // seal-time trial order reads a different instant than the custody. When
    // they differ (always across a clock-second boundary, and on a resume that
    // kept an earlier recorded instant), re-provision from the committed
    // custody; when they match, step (d)'s write already stands, so the
    // snapshot is still written exactly once per rotation. The key list is
    // unchanged since step (d), so no publication order is at stake here.
    let mail = machine.mail_store().load().await?;
    let recorded = mail.prior_retired_at_unix();
    if recorded != retired_at_unix {
        machine
            .provision_snapshot_for(&MailSettingsMachine::snapshot_mseks(&mail), &recorded)
            .await?;
    }
    machine.refresh_snapshot().await?;

    // The MSEK swap is durably committed and the sentinel cleared. Best-effort
    // heal of every outstanding grant the rotation leaves short: a bounded mail
    // grant's window re-wrapped under the post-rotation generation set (design
    // § 5 amendment 2026-07-19), and a master-key mail, calendar or card grant's
    // one standing wrap rebuilt with the new generation first and replaced in
    // place (`capability-grants.md` § Capability tiering → *What a master-key
    // mail wrap conveys*) — each an equal-end renew. Log-only — a failed heal
    // never fails the rotation (§ 3 degradation posture; the grant heals at its
    // next renew or re-mint). The early exit inside covers the common
    // no-grants path with no discovery RPC.
    machine.heal_outstanding_grants_after_rotation().await;

    // The rotation is done only once the nest's state plane holds it: the
    // swap, the outgoing generation's row and the cleared sentinel reach the
    // nest, acknowledged, before the page reads "up to date". Without it a
    // replica hydrating from the nest right after — this device relaunched
    // over a fresh store — reads the sentinel and offers a resume of a
    // rotation that already finished. Unacknowledged → the error says so; the
    // rows stay owed and the runtime's next publish carries them.
    machine.mail_store().publish().await?;
    Ok(())
}

/// The wrap-side `Credential` for a persisted credential row. The secret
/// bytes round-trip from the row's `secret` per the § Decision (c)
/// ratification (credentials are persisted to allow unattended rotation).
///
/// A row of a kind this build does not name refuses the rotation: its blobs
/// cannot be re-wrapped here, and the sentinel stays set so a build that knows
/// the kind can resume.
/// **A rotation with no mailbox** (`mail-credentials.md` § MSEK lifecycle →
/// *Every account holds the key*, ruling 6): sample the new key, write the
/// outgoing generation's row (retired now), then swap — no snapshot, no
/// registration, no re-wrap, and no nest call, since the key's mint put
/// nothing on any nest. The incoming key is written to the ring too, before
/// the swap, as a mint is (ruling 4): a concurrent device's state row that
/// reverts the swap then leaves it a prior generation, so a calendar entry
/// sealed under it in the window still opens. No sentinel: nothing between
/// the two writes can strand a key the ring does not hold.
async fn rotate_custody_only(
    machine: &MailSettingsMachine,
    mail: &MailConfig,
) -> Result<(), DispatchError> {
    let Some(old) = mail.msek.clone() else {
        return Err(DispatchError::InvalidState(
            "the account's mail key is not minted yet — nothing to rotate".into(),
        ));
    };
    let new_msek: SecretArray32 = fresh_msek().into();
    let now = machine.retirement_now_unix();
    let store = machine.mail_store();
    store
        .retire_generation(PriorMsekRetirement {
            msek: new_msek.clone(),
            retired_at_unix: now,
        })
        .await?;
    // The outgoing key's row: the store's join keeps the later instant, so a
    // ring row its mint wrote moves to the retirement's.
    store
        .retire_generation(PriorMsekRetirement {
            msek: old,
            retired_at_unix: now,
        })
        .await?;
    store
        .write_state(MailStateRow {
            msek: Some(new_msek.clone()),
            ..MailStateRow::recreatable_of(mail)
        })
        .await?;
    let rows = store.load_rows().await?;
    machine.set_snapshot_from(&rows);
    if rows.config().msek.as_ref() != Some(&new_msek) {
        return Err(DispatchError::InvalidState(
            "another device changed the mail key at the same moment — the key it chose \
             stands, and both stay in the ring"
                .into(),
        ));
    }
    Ok(())
}

fn wrap_credential(row: &MailCredential) -> Result<Credential, DispatchError> {
    Credential::of_row(row)
}
