//! In-memory fakes for the four injected seams. Gated behind the
//! `test-helpers` feature; lit up automatically by the crate's own
//! integration tests via the self dev-dependency in `Cargo.toml`.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ed25519_dalek::SigningKey;
use fauna_client_bridges::HolderInfo;
use fauna_mls::wrapped_blob::{
    MlsSnapshotBlob, SubmissionToken, WrappedMsekBlob, WrappedSubmissionTokenBlob,
};

use fauna_core::grant_event::GrantEvent;

use crate::error::{NestError, SetMailEnabledError, SignerError};
use crate::machine::{
    DavSealPubkeys, FetchedSpamModel, IdentitySigner, NestClient, OwnRecipientRegistration,
    RegisteredRecipientPubkeys,
};
use fauna_protocol::bridge_routing::EpochSealKey;
use fauna_protocol::wrapped_blob::{
    HolderSealTarget, PutSpamModelOutcome, SpamModelHolderCopy, SpamModelPrecondition,
};

/// Records every nest call so tests can assert the right blobs
/// flowed in the right order. Cheap-clone via `Arc<Mutex<...>>`.
#[derive(Default, Clone)]
pub struct FakeNestClient {
    inner: Arc<Mutex<FakeNestState>>,
}

/// One `provision_recipient_mls_pubkey` call recorded by the fake:
/// `(actor_id, recipient_x25519_pubkey, mlkem_ek, epoch_keys)`. The machine
/// always publishes the third (the 1184-B ML-KEM-768 ek, S3d leg A — required
/// on the wire) and the fourth (the content-sealing-epoch horizon, B3b), so
/// the fourth is `Some` on every record it produces; it stays `Option` because
/// the wire field is.
pub type RecipientPubkeyRecord = ([u8; 32], [u8; 32], Vec<u8>, Option<Vec<EpochSealKey>>);

/// One recorded `renew_grant` call: `(grant_id, new_epoch_start,
/// new_epoch_end, appended_keys)`.
pub type RenewedGrant = ([u8; 16], u64, u64, Vec<Vec<u8>>);

#[derive(Default)]
pub struct FakeNestState {
    pub provision_wrapped_mls: Vec<WrappedMsekBlob>,
    pub provision_mls_snapshot: Vec<MlsSnapshotBlob>,
    pub provision_submission_token: Vec<WrappedSubmissionTokenBlob>,
    pub revoke_wrapped_mls: Vec<([u8; 32], String)>,
    pub revoke_submission_token: Vec<([u8; 32], String)>,
    /// `(actor_id, recipient_x25519_pubkey, mlkem_ek, epoch_keys)` tuples
    /// registered via `provision_recipient_mls_pubkey` — see
    /// [`RecipientPubkeyRecord`].
    pub provision_recipient_pubkey: Vec<RecipientPubkeyRecord>,
    /// The calendar and card pairs each `provision_recipient_mls_pubkey`
    /// carried, aligned with [`Self::provision_recipient_pubkey`].
    pub provision_recipient_dav_pubkeys: Vec<DavSealPubkeys>,
    /// If set, `fetch_own_recipient_pubkey` returns this error — the read
    /// the connect-time refresh takes before it re-seals.
    pub fail_fetch_recipient_pubkey_with: Option<NestError>,
    /// The nest's `actor_successions` names this actor a successor
    /// (`is_succession_new_actor`): with no registration on file,
    /// `fetch_own_recipient_pubkey` answers
    /// [`OwnRecipientRegistration::AbsentSuccessionPending`], as the nest's
    /// reply carries `succession_pending`. Default `false`.
    pub succession_new_actor: bool,
    /// The capability tokens this fake nest "advertises" in `fauna.nest.info`
    /// (consumed by `nest_supports`). Empty by default ⇒ `nest_supports` is
    /// `false` for everything (e.g. `spam-model-sealed-at-rest` off ⇒ the
    /// spam-model write takes the server path).
    pub advertised_capabilities: Vec<String>,
    /// Every `set_mail_enabled` call's argument, in order. Lets tests assert
    /// that enabling mail also flips the deployment subsystem (design A).
    pub set_mail_enabled: Vec<bool>,
    /// Every `set_mail_serving_enabled` call's argument, in order. Lets tests
    /// assert the per-actor IMAP/CalDAV-serving toggle fired.
    pub set_mail_serving_enabled: Vec<bool>,
    /// The per-actor serving flag the fake reads back. `None` ⇒ never set ⇒
    /// `get_mail_serving_enabled` returns `true` — mirroring the nest's
    /// `actor_mail_serving` default-on (`.unwrap_or(true)`). A `set` records
    /// the call *and* updates this so a subsequent `get`/`hydrate` round-trips.
    pub mail_serving_enabled: Option<bool>,
    /// Every `set_actor_mail_enabled` call's argument, in order.
    pub set_actor_mail_enabled: Vec<bool>,
    /// The per-actor mail-off flag the fake reads back. `None` ⇒ never set ⇒
    /// `get_actor_mail_enabled` returns `true` (the nest's default-on); a `set`
    /// records the call *and* updates this.
    pub actor_mail_enabled: Option<bool>,
    /// If set, the matching provision call fails. Decremented on
    /// each call; the next call after it reaches zero succeeds.
    /// Use to simulate a mid-rotation transient nest failure.
    pub fail_provision_wrapped_mls_for_n_calls: u32,
    /// The submission-token twin of `fail_provision_wrapped_mls_for_n_calls`:
    /// simulates a first-enable stopped between its wrapped MSEK (step 3) and
    /// its submission token (step 4).
    pub fail_provision_submission_token_for_n_calls: u32,
    /// If set, `set_mail_enabled` returns this error instead of recording the
    /// call. `Rejected` simulates a non-admin actor (design A's server-enforced
    /// scoping); `Transient` simulates a connectivity failure.
    pub fail_set_mail_enabled_with: Option<NestError>,
    /// The box's `fauna.setup.status` report says it cannot enable mail: the
    /// fake's `deployment_status` reads it, and `set_mail_enabled(true)`
    /// answers the typed refusal, as the nest does. Default `false`.
    pub mail_unavailable_here: bool,
    /// `fauna.setup.status`'s `email_enabled`, as `deployment_status` reports
    /// it. Default `false`.
    pub deployment_mail_enabled: bool,
    /// `fauna.setup.status`'s `caldav_enabled`. Default `false`.
    pub deployment_caldav_enabled: bool,
    /// `fauna.setup.status`'s `carddav_enabled`. Default `false`.
    pub deployment_carddav_enabled: bool,
    /// The flip alone answers the typed refusal while the read still says
    /// available — the box changed between the machine's read and its enable.
    pub refuse_set_mail_enabled_unavailable: bool,
    /// The effective CalDAV port the fake reads back via `get_caldav_port`.
    /// `None` ⇒ unset ⇒ returns `DEFAULT_CALDAV_PORT`, mirroring the nest's
    /// `.unwrap_or(DEFAULT_CALDAV_PORT)` for the admin-set port singleton.
    pub caldav_port: Option<u16>,
    /// If set, `get_caldav_port` returns this error — simulates a failed
    /// read of `get_caldav_port` (the machine must
    /// degrade to the for-node-URL default, not fail hydrate).
    pub fail_get_caldav_port_with: Option<NestError>,
    /// What `get_caldav_port` reports as the nest's DAV listener shape
    /// (`GetCaldavPortReply.direct_listener`). Default `None` (undeclared).
    pub dav_direct_listener: Option<bool>,
    /// What `serves_any_webdav_set` reports — the per-actor "serves ≥1 folder
    /// over WebDAV" fold of `fauna.folders.list`. Default `false` (no served
    /// set), the state of a fresh actor.
    pub serves_any_webdav_set: bool,
    /// If set, `serves_any_webdav_set` returns this error — simulates a failed
    /// read. The machine must degrade to
    /// "not serving", not fail hydrate.
    pub fail_serves_any_webdav_set_with: Option<NestError>,
    /// The stored per-user spam model — `put_spam_model` overwrites it,
    /// `fetch_spam_model` returns it verbatim (the sealed-at-rest nest's opaque
    /// store). `None` ⇒ untrained (cold start). A test seeds an initial sealed
    /// blob to exercise the read-mutate-write round-trip.
    pub spam_model: Option<Vec<u8>>,
    /// `true` ⇒ the seeded [`Self::spam_model`] plays the nest's read-time
    /// **cold-start seed** (`fetch_spam_model` answers `stored_sealed: false`),
    /// not a stored model. Default `false`: a seeded blob is the actor's stored
    /// model. Cleared by every `put_spam_model` (the write stores a real model).
    pub spam_model_is_cold_start_seed: bool,
    /// The post bodies `fetch_post_body_text` serves, keyed by `content_id`. A
    /// missing key answers `Err(Rejected)` (the read gate's `not_found`).
    pub post_bodies: std::collections::BTreeMap<String, String>,
    /// Every `fetch_post_body_text` call's `content_id`, in order.
    pub post_body_fetches: Vec<String>,
    /// Every `moderation_train` call's `(content_id, verdict)`, in order.
    pub moderation_trains: Vec<(String, String)>,
    /// If set, `moderation_train` records the call and returns this error.
    pub fail_moderation_train_with: Option<NestError>,
    /// The advisory `sample_count` from the most recent `put_spam_model`, so a
    /// test can assert the write carried the post-mutation document count.
    pub put_spam_model_sample_count: Option<u32>,
    /// The `history_op` from the most recent `put_spam_model` (the atomic
    /// train-INSERT / undo-DELETE audit-row mutation), so a test can assert a
    /// client-side undo rode a `Delete` and a social train rode `None`.
    pub put_spam_model_history_op: Option<Option<fauna_protocol::bridge_routing::SpamHistoryOp>>,
    /// The deployment-baseline write signal `fetch_spam_model` volunteers (piece
    /// (b)): whether the actor is opted in. A test seeds `true` (with a
    /// [`Self::holder_seal_target`]) to exercise the copy-attach path.
    pub contribute_baseline: bool,
    /// The aggregation-holder seal target `fetch_spam_model` volunteers. `None` ⇒
    /// no holder enrolled ⇒ the write attaches no copy.
    pub holder_seal_target: Option<HolderSealTarget>,
    /// The `holder_copy` from the most recent `put_spam_model`, so a test can
    /// assert an opted-in write attached a copy sealed to the volunteered holder
    /// and an opted-out write attached `None`.
    pub put_spam_model_holder_copy: Option<Option<SpamModelHolderCopy>>,
    /// The outcome the next `put_spam_model` answers. Default `Written`; a test
    /// seeds `DuplicateSignal` to play the nest's one-lesson rule
    /// (`mail-spam.md` § 3) — the fake then keeps `spam_model` UNCHANGED, as
    /// the nest keeps its row.
    pub put_spam_model_outcome: PutSpamModelOutcome,
    /// Writes ANOTHER writer lands just before the next `put_spam_model`s are
    /// answered, oldest first — one per put: a test plays a concurrent train on
    /// a second device that fetched the same model and put first. The fake
    /// then evaluates the compare-and-swap precondition against the model it
    /// left, as the nest does (`mail-spam.md` § Transactional update).
    pub concurrent_spam_model_writes: std::collections::VecDeque<Vec<u8>>,
    /// Every `put_spam_model` call's `expected_model` precondition, in order.
    pub put_spam_model_expected: Vec<Option<SpamModelPrecondition>>,
    /// Every `mint_grant` call's canonical `GrantBlob` bytes, in order — a test
    /// asserts the contribute toggle-ON minted the keyless `content.read{spam-model}`
    /// grant to the volunteered holder.
    pub minted_grants: Vec<Vec<u8>>,
    /// Every `revoke_grant` call's 16-byte grant id, in order — a test asserts the
    /// toggle-OFF path revoked the standing baseline grant.
    pub revoked_grants: Vec<[u8; 16]>,
    /// Every `renew_grant` call ([`RenewedGrant`]), in
    /// order — the rotation-heal driver's output. A test asserts exactly one renew
    /// per outstanding bounded grant, with the equal window end and the
    /// post-rotation cross-generation key wraps. Mirrors [`Self::minted_grants`].
    pub renewed_grants: Vec<RenewedGrant>,
    /// The content-processor holder roster this fake nest serves via
    /// `content_processor_holders` — the rotation-heal driver's discovery seam.
    /// Empty by default (no holders enrolled) ⇒ the driver heals nothing. A test
    /// seeds the holder its seeded bounded grant was minted to.
    pub content_processor_holders: Vec<HolderInfo>,
    /// If set, `renew_grant` returns this error instead of recording the call —
    /// lets a test assert a failed heal-renew never fails the rotation
    /// (best-effort/log-only posture).
    pub fail_renew_grant_with: Option<NestError>,
    /// If set, `mint_grant` returns this error instead of accepting the deposit
    /// — lets a test assert the record-then-deposit order
    /// (`grant_log::UndepositedGrant`): a refused deposit must find the `Mint`
    /// event already durable, never the reverse.
    pub fail_mint_grant_with: Option<NestError>,
    /// If set, `content_processor_holders` returns this error instead of the
    /// roster — lets a test assert an undiscoverable roster skips the heal without
    /// failing the rotation.
    pub fail_content_processor_holders_with: Option<NestError>,
    /// A hold on `provision_wrapped_submission_token`: while a test holds this
    /// lock's guard, the call parks before it records anything — an enable
    /// stopped mid-flight with its credential wrapped and its sentinel standing.
    pub hold_provision_submission_token: Option<NestHold>,
    /// A hold on `get_mail_serving_enabled` — a hydrate parked between its
    /// custody read and its snapshot fold.
    pub hold_get_mail_serving_enabled: Option<NestHold>,
}

/// A test-held gate on one fake nest call: the call awaits the lock, so it
/// parks for as long as the test keeps a guard of it.
pub type NestHold = Arc<futures_util::lock::Mutex<()>>;

/// Park until the test releases `hold` (no hold → no wait).
async fn pass_hold(hold: Option<NestHold>) {
    if let Some(hold) = hold {
        drop(hold.lock().await);
    }
}

impl FakeNestClient {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, FakeNestState> {
        self.inner.lock().unwrap()
    }
}

#[async_trait]
impl NestClient for FakeNestClient {
    async fn provision_wrapped_mls_blob(&self, blob: WrappedMsekBlob) -> Result<(), NestError> {
        let mut s = self.inner.lock().unwrap();
        if s.fail_provision_wrapped_mls_for_n_calls > 0 {
            s.fail_provision_wrapped_mls_for_n_calls -= 1;
            return Err(NestError::Transient("simulated provision failure".into()));
        }
        s.provision_wrapped_mls.push(blob);
        Ok(())
    }
    async fn provision_mls_snapshot_blob(&self, blob: MlsSnapshotBlob) -> Result<(), NestError> {
        self.inner.lock().unwrap().provision_mls_snapshot.push(blob);
        Ok(())
    }
    async fn provision_wrapped_submission_token(
        &self,
        blob: WrappedSubmissionTokenBlob,
    ) -> Result<(), NestError> {
        let hold = self
            .inner
            .lock()
            .unwrap()
            .hold_provision_submission_token
            .clone();
        pass_hold(hold).await;
        let mut s = self.inner.lock().unwrap();
        if s.fail_provision_submission_token_for_n_calls > 0 {
            s.fail_provision_submission_token_for_n_calls -= 1;
            return Err(NestError::Transient("simulated provision failure".into()));
        }
        s.provision_submission_token.push(blob);
        Ok(())
    }
    async fn revoke_wrapped_mls_blob(
        &self,
        actor_id: [u8; 32],
        credential_id: String,
    ) -> Result<(), NestError> {
        self.inner
            .lock()
            .unwrap()
            .revoke_wrapped_mls
            .push((actor_id, credential_id));
        Ok(())
    }
    async fn revoke_wrapped_submission_token(
        &self,
        actor_id: [u8; 32],
        credential_id: String,
    ) -> Result<(), NestError> {
        self.inner
            .lock()
            .unwrap()
            .revoke_submission_token
            .push((actor_id, credential_id));
        Ok(())
    }
    async fn provision_recipient_mls_pubkey(
        &self,
        actor_id: [u8; 32],
        pubkey: [u8; 32],
        mlkem_ek: Vec<u8>,
        dav: DavSealPubkeys,
        epoch_keys: Option<Vec<EpochSealKey>>,
    ) -> Result<(), NestError> {
        let mut s = self.inner.lock().unwrap();
        s.provision_recipient_pubkey
            .push((actor_id, pubkey, mlkem_ek, epoch_keys));
        s.provision_recipient_dav_pubkeys.push(dav);
        Ok(())
    }
    async fn fetch_own_recipient_pubkey(
        &self,
        actor_id: [u8; 32],
    ) -> Result<OwnRecipientRegistration, NestError> {
        let s = self.inner.lock().unwrap();
        if let Some(e) = &s.fail_fetch_recipient_pubkey_with {
            return Err(e.clone());
        }
        // The nest's row is the last provision's (an atomic replace), the
        // three pairs read whole: a test seeding the row by hand pushes both
        // vectors, as the provision does.
        let registered = s
            .provision_recipient_pubkey
            .iter()
            .enumerate()
            .rev()
            .find(|(_, r)| r.0 == actor_id)
            .map(|(i, r)| {
                let dav = s
                    .provision_recipient_dav_pubkeys
                    .get(i)
                    .expect("a recipient-pubkey record without its DAV pairs");
                RegisteredRecipientPubkeys {
                    mail: r.1,
                    calendar: dav.calendar_pubkey,
                    card: dav.card_pubkey,
                }
            });
        Ok(match (registered, s.succession_new_actor) {
            (Some(r), _) => OwnRecipientRegistration::Registered(r),
            (None, true) => OwnRecipientRegistration::AbsentSuccessionPending,
            (None, false) => OwnRecipientRegistration::Absent,
        })
    }
    async fn nest_supports(&self, token: &str) -> Result<bool, NestError> {
        Ok(fauna_protocol::discovery::capability::supports(
            &self.inner.lock().unwrap().advertised_capabilities,
            token,
        ))
    }
    async fn set_mail_enabled(&self, enabled: bool) -> Result<(), SetMailEnabledError> {
        let mut s = self.inner.lock().unwrap();
        if let Some(err) = s.fail_set_mail_enabled_with.clone() {
            return Err(err.into());
        }
        if enabled && (s.mail_unavailable_here || s.refuse_set_mail_enabled_unavailable) {
            return Err(SetMailEnabledError::UnavailableHere);
        }
        s.set_mail_enabled.push(enabled);
        Ok(())
    }
    async fn deployment_status(&self) -> Result<crate::machine::DeploymentStatus, NestError> {
        let s = self.inner.lock().unwrap();
        Ok(crate::machine::DeploymentStatus {
            mail_unavailable_here: s.mail_unavailable_here,
            mail_enabled: s.deployment_mail_enabled,
            caldav_enabled: s.deployment_caldav_enabled,
            carddav_enabled: s.deployment_carddav_enabled,
        })
    }
    async fn set_mail_serving_enabled(&self, enabled: bool) -> Result<(), NestError> {
        let mut s = self.inner.lock().unwrap();
        s.set_mail_serving_enabled.push(enabled);
        s.mail_serving_enabled = Some(enabled);
        Ok(())
    }
    async fn get_mail_serving_enabled(&self) -> Result<bool, NestError> {
        let hold = self
            .inner
            .lock()
            .unwrap()
            .hold_get_mail_serving_enabled
            .clone();
        pass_hold(hold).await;
        // None ⇒ default-on, mirroring the nest's `.unwrap_or(true)`.
        Ok(self
            .inner
            .lock()
            .unwrap()
            .mail_serving_enabled
            .unwrap_or(true))
    }
    async fn set_actor_mail_enabled(&self, enabled: bool) -> Result<(), NestError> {
        let mut s = self.inner.lock().unwrap();
        s.set_actor_mail_enabled.push(enabled);
        s.actor_mail_enabled = Some(enabled);
        Ok(())
    }
    async fn get_actor_mail_enabled(&self) -> Result<bool, NestError> {
        Ok(self
            .inner
            .lock()
            .unwrap()
            .actor_mail_enabled
            .unwrap_or(true))
    }
    async fn get_caldav_port(&self) -> Result<crate::state::DavListener, NestError> {
        let s = self.inner.lock().unwrap();
        if let Some(err) = s.fail_get_caldav_port_with.clone() {
            return Err(err);
        }
        // None ⇒ the shared default, mirroring the nest's `.unwrap_or(DEFAULT)`.
        Ok(crate::state::DavListener {
            port: s
                .caldav_port
                .unwrap_or(fauna_protocol::bridge_routing::DEFAULT_CALDAV_PORT),
            direct: s.dav_direct_listener,
        })
    }
    async fn serves_any_webdav_set(&self) -> Result<bool, NestError> {
        let s = self.inner.lock().unwrap();
        if let Some(err) = s.fail_serves_any_webdav_set_with.clone() {
            return Err(err);
        }
        Ok(s.serves_any_webdav_set)
    }
    async fn fetch_spam_model(&self, _actor_id: [u8; 32]) -> Result<FetchedSpamModel, NestError> {
        let s = self.inner.lock().unwrap();
        Ok(FetchedSpamModel {
            blob: s.spam_model.clone(),
            stored_sealed: s.spam_model.is_some() && !s.spam_model_is_cold_start_seed,
            contribute_baseline: s.contribute_baseline,
            holder_seal_target: s.holder_seal_target.clone(),
        })
    }
    async fn put_spam_model(
        &self,
        sealed_model: Vec<u8>,
        sample_count: u32,
        history_op: Option<fauna_protocol::bridge_routing::SpamHistoryOp>,
        holder_copy: Option<SpamModelHolderCopy>,
        expected_model: Option<SpamModelPrecondition>,
    ) -> Result<PutSpamModelOutcome, NestError> {
        let mut s = self.inner.lock().unwrap();
        s.put_spam_model_expected.push(expected_model);
        if let Some(concurrent) = s.concurrent_spam_model_writes.pop_front() {
            s.spam_model = Some(concurrent);
            s.spam_model_is_cold_start_seed = false;
        }
        let outcome = s.put_spam_model_outcome;
        if outcome == PutSpamModelOutcome::DuplicateSignal {
            // The nest wrote nothing — not the model, not the row, not the copy.
            return Ok(outcome);
        }
        let stored = s
            .spam_model
            .as_deref()
            .filter(|_| !s.spam_model_is_cold_start_seed);
        if expected_model.is_some_and(|expected| !expected.holds_for(stored)) {
            // Another write landed since the writer's fetch: nothing is written.
            return Ok(PutSpamModelOutcome::StaleModel);
        }
        s.spam_model = Some(sealed_model);
        s.spam_model_is_cold_start_seed = false;
        s.put_spam_model_sample_count = Some(sample_count);
        s.put_spam_model_history_op = Some(history_op);
        s.put_spam_model_holder_copy = Some(holder_copy);
        Ok(outcome)
    }
    async fn mint_grant(&self, grant_blob: Vec<u8>) -> Result<(), NestError> {
        let mut s = self.inner.lock().unwrap();
        if let Some(e) = s.fail_mint_grant_with.clone() {
            return Err(e);
        }
        s.minted_grants.push(grant_blob);
        Ok(())
    }
    async fn revoke_grant(&self, grant_id: [u8; 16]) -> Result<(), NestError> {
        self.inner.lock().unwrap().revoked_grants.push(grant_id);
        Ok(())
    }
    async fn renew_grant(
        &self,
        grant_id: [u8; 16],
        new_epoch_start: u64,
        new_epoch_end: u64,
        appended_keys: Vec<Vec<u8>>,
    ) -> Result<(), NestError> {
        let mut s = self.inner.lock().unwrap();
        if let Some(err) = s.fail_renew_grant_with.clone() {
            return Err(err);
        }
        s.renewed_grants
            .push((grant_id, new_epoch_start, new_epoch_end, appended_keys));
        Ok(())
    }
    async fn content_processor_holders(&self) -> Result<Vec<HolderInfo>, NestError> {
        let s = self.inner.lock().unwrap();
        if let Some(err) = s.fail_content_processor_holders_with.clone() {
            return Err(err);
        }
        Ok(s.content_processor_holders.clone())
    }
    async fn fetch_post_body_text(&self, content_id: &str) -> Result<Option<String>, NestError> {
        let mut s = self.inner.lock().unwrap();
        s.post_body_fetches.push(content_id.to_string());
        match s.post_bodies.get(content_id) {
            Some(body) => Ok(Some(body.clone())),
            None => Err(NestError::Rejected(format!(
                "fauna.posts.not_found: {content_id}"
            ))),
        }
    }
    async fn moderation_train(&self, content_id: &str, verdict: &str) -> Result<(), NestError> {
        let mut s = self.inner.lock().unwrap();
        s.moderation_trains
            .push((content_id.to_string(), verdict.to_string()));
        match s.fail_moderation_train_with.clone() {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

/// The grant-event log double — the shared
/// [`FakeSuccessionLedgerStore`], what the machine's ledger half (the grant
/// log, the owner chain) reads and writes. The mail custody is not in it: that
/// is [`FakeMailStore`], the account-store door's semantics over the
/// `fauna.state.mail` rows, whose peer-write hooks
/// (`FakeMailStore::join_peer_state`, `FakeMailStore::after_next_write`) are
/// what the rotation finalize's cross-device revert tests inject through.
pub use fauna_client_config::test_helpers::FakeSuccessionLedgerStore;

pub use fauna_client_config::test_helpers::FakeMailStore;

/// Wraps a deterministic Ed25519 signing key. Tests can assert
/// post-sign that the embedded signature verifies against the
/// matching public key.
#[derive(Clone)]
pub struct FakeSigner {
    key: SigningKey,
}

impl FakeSigner {
    pub fn new(seed: [u8; 32]) -> Self {
        Self {
            key: SigningKey::from_bytes(&seed),
        }
    }

    pub fn verifying_key(&self) -> ed25519_dalek::VerifyingKey {
        self.key.verifying_key()
    }
}

impl IdentitySigner for FakeSigner {
    fn sign_submission_token(
        &self,
        token: SubmissionToken,
    ) -> Result<SubmissionToken, SignerError> {
        token
            .sign(&self.key)
            .map_err(|e| SignerError::Sign(e.to_string()))
    }
    fn sign_grant_event(&self, event: GrantEvent) -> Result<GrantEvent, SignerError> {
        event
            .sign(&self.key)
            .map_err(|e| SignerError::GrantEventSign(e.to_string()))
    }
}

/// A fresh, nothing-filled-in-yet `MailImportSnapshot` — both native apps'
/// mail-import wizard tests built this exact shape by hand (`fauna-linux`'s
/// always wanted `ImportStep::Confirm`; `fauna-tui`'s parameterized the step).
/// Deliberately distinct from `MailImportSnapshot`'s own internal `empty()`
/// constructor: that one seeds `host`/`port` from the Gmail provider preset
/// for production's benefit, where a fresh wizard should already show a
/// working default; a blank `host` here keeps these tests' widget-text
/// assertions simple, matching what both hand-rolled doubles already
/// asserted against.
pub fn a_mail_import_snapshot(step: crate::ImportStep) -> crate::MailImportSnapshot {
    crate::MailImportSnapshot {
        step,
        source_kind: crate::ImportSourceKind::Gmail,
        host: String::new(),
        port: 993,
        tls_mode: crate::ImportTlsMode::Implicit,
        username: String::new(),
        password: fauna_core::secret::SecretString::default(),
        mailboxes: Vec::new(),
        date_from: String::new(),
        max_size_bytes: 50 * 1024 * 1024,
        import_duplicates: false,
        session_state: None,
        imported_count: 0,
        skipped_count: 0,
        errored_count: 0,
        total_count: 0,
        error_log: Vec::new(),
        mailbox_progress: Vec::new(),
        started_at: 0,
        last_progress_at: 0,
        status: crate::ImportStatus::Idle,
        error: None,
        pause_reason: None,
        rebuilt_mailboxes: Vec::new(),
        resume_needs_credentials: false,
        microsoft_signin_available: false,
        // The native apps that use this fixture all give the machine a
        // sign-in transport (`with_oauth_http`); web is the one without.
        microsoft_signin_transport: true,
        microsoft_signin: None,
        source_remembered: false,
    }
}

/// A fresh `MailExportSnapshot` on `step` — the export twin of
/// [`a_mail_import_snapshot`]. tui's and linux's mail-export page tests each
/// hand-built this exact shape; one copy here means a field added to the
/// snapshot is one edit, not one per app.
pub fn a_mail_export_snapshot(step: crate::ExportStep) -> crate::MailExportSnapshot {
    crate::MailExportSnapshot {
        step,
        format: crate::ExportFormat::Mbox,
        mailboxes: Vec::new(),
        date_from: String::new(),
        date_to: String::new(),
        strip_headers: false,
        session_state: None,
        exported_count: 0,
        skipped_count: 0,
        errored_count: 0,
        total_count: 0,
        mailbox_progress: Vec::new(),
        error_log: Vec::new(),
        blob_bytes: None,
        download_url: String::new(),
        saved_archive_path: String::new(),
        started_at: 0,
        last_progress_at: 0,
        status: crate::ExportStatus::Idle,
        error: None,
    }
}

/// One DMARC aggregate-report row — the shared fixture the linux and tui
/// DMARC-reports page tests render (`a.test` as our domain, 9 of 10 passing).
pub fn a_dmarc_report_row() -> crate::dmarc_reports::DmarcReportRowView {
    crate::dmarc_reports::DmarcReportRowView {
        our_domain: "a.test".into(),
        submitter: "Peer <r@peer.test>".into(),
        report_id: "r-1".into(),
        begin_at: 1_760_000_000,
        end_at: 1_760_086_400,
        received_at: 1_760_090_000,
        message_count: 10,
        dmarc_pass: 9,
    }
}

/// A loaded, idle DMARC-reports snapshot over `reports` — the shared fixture
/// the linux and tui DMARC-reports page tests render.
pub fn a_dmarc_reports_snapshot(
    reports: Vec<crate::dmarc_reports::DmarcReportRowView>,
) -> crate::dmarc_reports::DmarcReportsSnapshot {
    use crate::dmarc_reports::{
        DmarcCountRow, DmarcReportsSnapshot, DmarcReportsStatus, DmarcWindowTotals,
    };
    DmarcReportsSnapshot {
        window_days: 30,
        our_domain: None,
        local_domains: vec!["a.test".into()],
        loaded: true,
        totals: DmarcWindowTotals {
            message_count: 10,
            report_count: reports.len() as u64,
            submitter_count: 1,
            dmarc_pass: 9,
            dmarc_pass_percent: 90,
            ..Default::default()
        },
        sources: vec![DmarcCountRow {
            value: "192.0.2.1".into(),
            count: 10,
        }],
        senders: vec![DmarcCountRow {
            value: "a.test".into(),
            count: 10,
        }],
        reports,
        truncated: false,
        opened: None,
        status: DmarcReportsStatus::Idle,
        error: None,
    }
}
