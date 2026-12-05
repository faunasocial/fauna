//! The same-account peer leg against the per-device participation control
//! (`docs/goal/behavior/p2p.md` § Per-device participation): the listener
//! comes up on a device whose switch is on, goes away — accept side and all —
//! the pass after the switch goes off, stays away across a restart because the
//! row rests on the store, and comes back the pass after the switch goes on.
//! Driven entirely through the runtime's pump (`reconcile_now`) over the
//! in-memory transport, the harness `peer_dial_convergence.rs` uses; "no
//! listener" is asserted on the transport's accept side, never on a flag.
//!
//! The listener's other way down lives here too: an app runtime handing the
//! engine role to the sync agent (`account-runtime.md` § Multi-instance
//! concurrency → *The agent holds the role when present*, part 3) takes its
//! listener down before it releases the role.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fauna_account_store::locks::{EngineLock, EngineLockOutcome};
use fauna_core::identity::ActorKeypair;
use fauna_credential_store::CredentialStore;
use fauna_protocol::discovery::NestInfoReply;
use fauna_protocol::{RpcErrorClass, RpcRequester, decode_strict, encode_canonical};
use fauna_sync_engine::account_runtime::{
    AccountRuntimeParams, AccountStoreHandle, AccountStoreRuntime, AgentPresenceLock,
    AgentPresenceLockOutcome, CRED_NAMESPACE, PeerLegBinding, PeerLegFactoryInputs, PeerLegPass,
    PeerTransportFactory, RuntimePrincipal, StoreRoot, resolve_writer_key_serialized,
};
use fauna_transport::testing::{Listeners, MemTransport, await_listening, listeners};
use fauna_transport::{
    EndpointKey, IncomingConns, PathCandidates, PeerConn, PeerTransport, TransportError,
};
use futures_util::StreamExt;

mod common;
use common::mem_factory;

fn root() -> ActorKeypair {
    ActorKeypair::from_secret([0x1fu8; 32])
}

/// A transport fault the pump absorbs — nothing reached a nest, because
/// there is none.
#[derive(Debug)]
struct NoNest(&'static str);

impl std::fmt::Display for NoNest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no nest in this test: {}", self.0)
    }
}

impl RpcErrorClass for NoNest {
    fn is_rejection(&self) -> bool {
        false
    }
}

/// Answers `fauna.nest.info` (with the always-on `peer-sync` advertisement)
/// and fails everything else — the brake gate's evidence is metadata, and
/// every leg that moves data is dead. The roster read the participation fold
/// makes fails too: an unreachable nest changes nothing about the local
/// verdict, which is exactly the property under test.
#[derive(Clone)]
struct NestInfoOnly;

impl RpcRequester for NestInfoOnly {
    type Error = NoNest;

    async fn request<Req, Reply>(&self, kind: &'static str, _payload: Req) -> Result<Reply, NoNest>
    where
        Req: serde::Serialize,
        Reply: serde::de::DeserializeOwned,
    {
        if kind == "fauna.nest.info" {
            let reply = NestInfoReply {
                capabilities: vec!["peer-sync".to_string()],
                ..Default::default()
            };
            return Ok(decode_strict(&encode_canonical(&reply).expect("encode"))
                .expect("node-info reply decodes"));
        }
        Err(NoNest(kind))
    }
}

impl fauna_protocol::KeyedRpcRequester for NestInfoOnly {
    async fn request_keyed<Req, Reply>(
        &self,
        kind: &'static str,
        _idempotency_key: [u8; 16],
        payload: Req,
    ) -> Result<Reply, NoNest>
    where
        Req: serde::Serialize,
        Reply: serde::de::DeserializeOwned,
    {
        self.request(kind, payload).await
    }
}

fn creds_for(base: &Path, device: &str) -> CredentialStore {
    CredentialStore::with_file_backend(CRED_NAMESPACE, base.join(device).join("creds"))
}

fn store_root_for(base: &Path, device: &str) -> StoreRoot {
    StoreRoot::at(base.join(device).join("state"))
}

fn params(base: &Path, device: &str, net: &Listeners) -> AccountRuntimeParams<NestInfoOnly> {
    AccountRuntimeParams {
        store_backup_exclusion:
            fauna_sync_engine::account_runtime::CloudBackupExclusion::NotApplicable {
                platform: "test".into(),
            },
        store_root: store_root_for(base, device),
        actor_id_hex: root().actor_id_hex(),
        rpc: NestInfoOnly,
        process_rpc: None,
        principal: RuntimePrincipal::SeedHolding(root().into()),
        credentials: creds_for(base, device),
        reconnects: None,
        pushes: None,
        backstop_interval: Duration::from_secs(3600),
        memberships: None,
        trusted_escrow_holders: fauna_sync_engine::account_runtime::fixed_holders(Vec::new()),
        attested_predecessors: Default::default(),
        linked_nests: None,
        owed_nests: None,
        peer_transport: Some(mem_factory(net)),
        // The machine's named row — never read here (no nest answers enrollment).
        enrollment_target_device_id: "ab".repeat(32),
        enrollment_device_label: None,
        foreground: true,
    }
}

/// Pre-mint the device's writer key (its NodeId on the in-memory network).
fn premint(base: &Path, device: &str) -> [u8; 32] {
    let writer_key = resolve_writer_key_serialized(
        &store_root_for(base, device),
        &root().actor_id_hex(),
        &creds_for(base, device),
    )
    .expect("pre-mint writer key");
    writer_key.verifying_key().to_bytes()
}

/// Whether `node` has a LIVE accept side on the network: registered, and its
/// sender not closed. `PeerNode`'s drop ends the accept task, which drops the
/// stream the sender feeds — so a dropped listener reads closed here even
/// though the double never removes the map entry.
fn accepting(net: &Listeners, node: &[u8; 32]) -> bool {
    net.lock()
        .unwrap()
        .get(node)
        .is_some_and(|tx| !tx.is_closed())
}

/// Wait (bounded) for `node`'s accept side to close. The node's drop ends the
/// accept task, but that task is torn down asynchronously on the runtime, so
/// the sender closes a scheduling beat after the pass that dropped it returns.
async fn await_not_listening(net: &Listeners, node: &[u8; 32]) {
    for _ in 0..200 {
        if !accepting(net, node) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn peer_leg_of(handle: &AccountStoreHandle) -> Option<PeerLegPass> {
    handle.reconcile_now().await.expect("a pass runs").peer_leg
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn switching_participation_off_takes_the_listener_down_and_on_brings_it_back() {
    let tmp = tempfile::tempdir().unwrap();
    let base: PathBuf = tmp.path().to_path_buf();
    let net = listeners();
    let node = premint(&base, "a");

    let a = AccountStoreRuntime::start(params(&base, "a", &net))
        .await
        .expect("start");
    // On by default: the prologue binds.
    await_listening(&net, &node).await;
    assert!(
        accepting(&net, &node),
        "the default is on: the accept side is live"
    );
    assert!(
        a.p2p_participation().await.unwrap().effective(),
        "an absent row reads on"
    );

    // Off: the next pass answers ParticipationOff and the accept side is gone.
    a.set_p2p_participation(false)
        .await
        .expect("the switch rests");
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::ParticipationOff));
    await_not_listening(&net, &node).await;
    assert!(
        !accepting(&net, &node),
        "off ⇒ no listener: the accept side ended with the dropped node"
    );
    // And stays off across passes.
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::ParticipationOff));
    assert!(!accepting(&net, &node));

    // On again: the next pass binds afresh.
    a.set_p2p_participation(true)
        .await
        .expect("the switch rests");
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::Bound));
    await_listening(&net, &node).await;
    assert!(accepting(&net, &node), "on ⇒ the listener is back");

    a.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_switched_off_device_never_binds_after_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let base: PathBuf = tmp.path().to_path_buf();
    let net = listeners();
    let node = premint(&base, "a");

    let a = AccountStoreRuntime::start(params(&base, "a", &net))
        .await
        .expect("start");
    await_listening(&net, &node).await;
    a.set_p2p_participation(false).await.unwrap();
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::ParticipationOff));
    a.shutdown().await;

    // The row rests on the store: a fresh runtime's prologue reads it and
    // never brings the listener up — no registration ever appears.
    let net = listeners();
    let a = AccountStoreRuntime::start(params(&base, "a", &net))
        .await
        .expect("restart");
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::ParticipationOff));
    assert!(
        net.lock().unwrap().get(&node).is_none(),
        "a switched-off device registers no listener at all after a restart"
    );
    assert!(!a.p2p_participation().await.unwrap().effective());
    a.shutdown().await;
}

// ── The app host's foreground: a phone's leg stops in the background ───────

/// `account-sync-plane.md` § Wormability walk, rule 5, and
/// `p2p-shared-set-build.md` § Phone peers — design, decision 2: a phone's
/// leg STOPS when its app leaves the foreground. The host's
/// `set_foreground(false)` takes the accept side down when it returns — no
/// pass needed, so a shell that awaits it before suspension leaves nothing
/// bound — every later pass binds nothing, and `set_foreground(true)` binds
/// again at the next pass. Participation is untouched throughout.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_the_foreground_takes_the_listener_down_and_returning_binds_again() {
    let tmp = tempfile::tempdir().unwrap();
    let base: PathBuf = tmp.path().to_path_buf();
    let net = listeners();
    let node = premint(&base, "a");

    let a = AccountStoreRuntime::start(params(&base, "a", &net))
        .await
        .expect("start");
    await_listening(&net, &node).await;
    assert!(a.is_foreground(), "a runtime starts foreground");
    assert!(
        accepting(&net, &node),
        "foreground: the accept side is live"
    );

    // Background: down by the time the call returns, with no pass run.
    a.set_foreground(false).await.expect("the signal lands");
    await_not_listening(&net, &node).await;
    assert!(
        !accepting(&net, &node),
        "background ⇒ no listener, before any pass"
    );
    // Every pass while backgrounded binds nothing.
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::Backgrounded));
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::Backgrounded));
    assert!(!accepting(&net, &node));
    assert!(
        a.p2p_participation().await.unwrap().effective(),
        "the foreground signal is not the participation switch"
    );

    // Foreground again: the next pass binds afresh.
    a.set_foreground(true).await.expect("the signal lands");
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::Bound));
    await_listening(&net, &node).await;
    assert!(accepting(&net, &node), "foreground ⇒ the listener is back");

    a.shutdown().await;
}

/// A runtime a phone starts out of front (`AccountRuntimeParams::foreground`
/// false — the ffi seeds the shell's last signal) runs its prologue
/// backgrounded: no accept side is EVER registered, rather than one bound by
/// the prologue and stood down after the start returns. Returning to the
/// foreground binds at the next pass, as for any backgrounded runtime.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_runtime_started_backgrounded_never_binds_until_it_returns() {
    let tmp = tempfile::tempdir().unwrap();
    let base: PathBuf = tmp.path().to_path_buf();
    let net = listeners();
    let node = premint(&base, "a");

    let a = AccountStoreRuntime::start(AccountRuntimeParams {
        foreground: false,
        ..params(&base, "a", &net)
    })
    .await
    .expect("start");
    // The prologue behind us: it read background and registered nothing.
    a.settled().await;
    assert!(
        net.lock().unwrap().get(&node).is_none(),
        "a runtime started backgrounded registers no listener at all"
    );
    assert!(!a.is_foreground(), "the seat starts where the host said");
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::Backgrounded));
    assert!(net.lock().unwrap().get(&node).is_none());

    a.set_foreground(true).await.expect("the signal lands");
    assert_eq!(peer_leg_of(&a).await, Some(PeerLegPass::Bound));
    await_listening(&net, &node).await;
    assert!(accepting(&net, &node), "foreground ⇒ the listener binds");

    a.shutdown().await;
}

// ── The yield to the sync agent: the listener goes before the lock ─────────

/// What `engine.lock` looked like at each instant a listener's accept side was
/// dropped (`held`), and at each instant its transport was closed (`closed`):
/// `true` = still held by someone (the role had not been released).
struct LockAtListenerDrop {
    store_dir: PathBuf,
    held: Mutex<Vec<bool>>,
    closed: Mutex<Vec<bool>>,
}

impl LockAtListenerDrop {
    fn lock_held(&self) -> bool {
        matches!(
            EngineLock::try_acquire(&self.store_dir),
            EngineLockOutcome::Refused
        )
    }
}

/// Rides inside a listener's accept stream; its drop is the listener going.
struct ProbeOnDrop(Arc<LockAtListenerDrop>);

impl Drop for ProbeOnDrop {
    fn drop(&mut self) {
        let held = self.0.lock_held();
        self.0.held.lock().unwrap().push(held);
    }
}

/// `MemTransport`, with every accept stream it hands out carrying a
/// [`ProbeOnDrop`].
struct WitnessedListen {
    inner: MemTransport,
    witness: Arc<LockAtListenerDrop>,
}

#[async_trait::async_trait]
impl PeerTransport for WitnessedListen {
    async fn dial(
        &self,
        peer: EndpointKey,
        candidates: PathCandidates,
    ) -> Result<Box<dyn PeerConn>, TransportError> {
        self.inner.dial(peer, candidates).await
    }

    async fn listen(&self) -> Result<IncomingConns, TransportError> {
        let incoming = self.inner.listen().await?;
        let probe = ProbeOnDrop(Arc::clone(&self.witness));
        Ok(Box::pin(incoming.map(move |item| {
            let _held_for_the_streams_life = &probe;
            item
        })))
    }

    fn local_identity(&self) -> EndpointKey {
        self.inner.local_identity()
    }

    async fn close(&self) {
        let held = self.witness.lock_held();
        self.witness.closed.lock().unwrap().push(held);
    }
}

fn witnessed_factory(net: &Listeners, witness: &Arc<LockAtListenerDrop>) -> PeerTransportFactory {
    let net = Listeners::clone(net);
    let witness = Arc::clone(witness);
    Arc::new(move |inputs: PeerLegFactoryInputs| {
        let net = Listeners::clone(&net);
        let witness = Arc::clone(&witness);
        Box::pin(async move {
            Ok(PeerLegBinding {
                transport: Arc::new(WitnessedListen {
                    inner: MemTransport {
                        me: EndpointKey::from_bytes(inputs.writer_key.verifying_key().to_bytes()),
                        listeners: net,
                    },
                    witness,
                }),
                bound_addrs: vec!["203.0.113.9:4711".parse().unwrap()],
                file_sync: None,
            })
        })
    })
}

/// **The yield takes the listener down BEFORE it releases the role**
/// (`account-runtime.md` § Multi-instance concurrency → *The agent holds the
/// role when present*, part 3 — the one-NodeId-per-machine invariant the
/// peer-leg assembly seam states). The sync agent can bind the machine's NodeId
/// only once it holds `engine.lock`; so if the yielding app's accept side is
/// gone while that lock is still held, no instant has two endpoints on the
/// one identity.
///
/// The stand-down also CLOSES the transport before the lock goes, so every
/// sibling connected to the yielding listener is told the connection is over
/// instead of sending into its dead port (`peer_leg::stand_down`; the close
/// itself is pinned on real iroh by `fauna_iroh`'s
/// `closing_the_transport_tells_a_connected_peer_the_connection_is_over`).
///
/// Causal, never timed: the app's transport carries a probe inside its accept
/// stream that reads `engine.lock` at the instant the stream is dropped, and
/// another in its `close`; the role fact flips only after the stand-down was
/// awaited — so once the test reads the app a non-holder, the listener is
/// already gone and both probes have spoken. Red-verified by releasing the
/// lock ahead of the legs' stand-down in the driver's yield: the probe then
/// finds the lock free; and by a stand-down that only drops the transport: the
/// close probe then never speaks.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_yield_to_the_agent_takes_the_listener_down_before_it_releases_the_role() {
    let tmp = tempfile::tempdir().unwrap();
    let base: PathBuf = tmp.path().to_path_buf();
    let net = listeners();
    let node = premint(&base, "a");
    let store_dir = store_root_for(&base, "a")
        .store_dir(&root().actor_id_hex())
        .expect("store dir");
    let witness = Arc::new(LockAtListenerDrop {
        store_dir: store_dir.clone(),
        held: Mutex::new(Vec::new()),
        closed: Mutex::new(Vec::new()),
    });

    let app = AccountStoreRuntime::start(AccountRuntimeParams {
        peer_transport: Some(witnessed_factory(&net, &witness)),
        ..params(&base, "a", &net)
    })
    .await
    .expect("start");
    await_listening(&net, &node).await;
    assert!(app.is_engine_holder(), "alone, the app holds and listens");

    // The agent's mount, as `fauna-sync-agent`'s `account_host` takes it.
    let presence = match AgentPresenceLock::acquire(&store_dir) {
        AgentPresenceLockOutcome::Held(lock) => lock,
        other => panic!("the agent's presence lock: {other:?}"),
    };
    let report = app.reconcile_now().await.expect("the yielding command");
    assert!(report.skipped_non_holder, "{report:?}");
    assert!(!app.is_engine_holder(), "the app handed the role over");

    assert!(
        !accepting(&net, &node),
        "the role fact flips only after the listener is gone"
    );
    assert_eq!(
        *witness.held.lock().unwrap(),
        vec![true],
        "the yielding listener went while engine.lock was still held — never after \
         the role was free for the agent to bind the same NodeId"
    );
    assert_eq!(
        *witness.closed.lock().unwrap(),
        vec![true],
        "the yielding listener's transport was closed — every sibling connected to it \
         told the connection is over — once, and while engine.lock was still held; a \
         transport only dropped leaves those siblings sending into its dead port"
    );

    drop(presence);
    app.shutdown().await;
}

// ── The runtime ending: its peer leg's transport is closed, never dropped ──

/// A runtime started over [`witnessed_factory`], listening, with the witness
/// it reports to.
async fn witnessed_runtime(
    base: &Path,
    net: &Listeners,
) -> (AccountStoreHandle, Arc<LockAtListenerDrop>) {
    let node = premint(base, "a");
    let witness = Arc::new(LockAtListenerDrop {
        store_dir: store_root_for(base, "a")
            .store_dir(&root().actor_id_hex())
            .expect("store dir"),
        held: Mutex::new(Vec::new()),
        closed: Mutex::new(Vec::new()),
    });
    let handle = AccountStoreRuntime::start(AccountRuntimeParams {
        peer_transport: Some(witnessed_factory(net, &witness)),
        ..params(base, "a", net)
    })
    .await
    .expect("start");
    await_listening(net, &node).await;
    assert!(
        handle.is_engine_holder(),
        "alone, the runtime holds and listens"
    );
    (handle, witness)
}

/// **A shutdown closes the peer leg's transport before its receipt**
/// (`account-runtime-roles.md` § Multi-instance concurrency → *The agent holds
/// the role when present*, part 3; `p2p.md` § Implementation status today). An
/// agent or app stopping its runtime — a sign-out, an account switch, a
/// superseded mount — must tell every sibling connected to its endpoint that
/// the connection is over: an endpoint only dropped leaves them sending into
/// its dead port, and on windows the port-unreachable that answers leaves the
/// sibling's own socket receiving nothing more, every other connection of it
/// dying too (the `3seat` placeholder test's red on windows).
///
/// And closed while `engine.lock` is still held, in the yield's order: the
/// next holder binds the machine's one NodeId only once it holds that lock, so
/// the endpoint must be gone before the lock is (the one-NodeId-per-machine
/// invariant the yield witness above pins).
///
/// Causal: `shutdown()` returns on the runtime's receipt, which the store
/// thread sends only after the legs are stood down, so the close probe has
/// spoken by then. Red-verified two ways: by a store thread that only drops
/// its legs on the way out (the close probe then never speaks), and by a
/// stand-down run after the serve returned, as it was first built (the probe
/// then finds the lock already free).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shutdown_closes_the_peer_legs_transport_before_its_receipt() {
    let tmp = tempfile::tempdir().unwrap();
    let net = listeners();
    let (app, witness) = witnessed_runtime(tmp.path(), &net).await;

    app.shutdown().await;
    assert_eq!(
        *witness.closed.lock().unwrap(),
        vec![true],
        "the shutdown closed the peer leg's transport once, before its receipt and while \
         engine.lock was still held; a transport only dropped leaves every connected sibling \
         sending into its dead port"
    );
}

/// **A plain quit — every handle dropped, no shutdown — closes the transport
/// too.** A host that drops its runtime without calling
/// [`AccountStoreHandle::shutdown`] ends the store thread through the
/// driver's closed command channel (`ServeEnd::Closed`); its peer leg is
/// stood down on the way out exactly as a shutdown's is — closed, and while
/// `engine.lock` is still held — so its siblings are told, never left to send
/// into its dead port. No receipt exists to wait on, so the probe is read
/// under a bound a green run never pays. Red-verified as the shutdown witness
/// above: a store thread that only drops its legs never lets the close probe
/// speak.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropping_every_handle_closes_the_peer_legs_transport() {
    let tmp = tempfile::tempdir().unwrap();
    let net = listeners();
    let (app, witness) = witnessed_runtime(tmp.path(), &net).await;

    drop(app);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while witness.closed.lock().unwrap().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the runtime's last handle dropped and its peer leg's transport was never \
             closed; every connected sibling is left sending into its dead port"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        *witness.closed.lock().unwrap(),
        vec![true],
        "closed once, while engine.lock was still held"
    );
}
