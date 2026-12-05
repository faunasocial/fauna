//! Tier_3: **the account pump's pass against a nest that stopped answering ends
//! orderly on SIGTERM** (`docs/goal/architecture/apps/sync-agent.md`
//! § Packaging + lifecycle, the bounded-stop paragraph).
//!
//! The case measured live: an agent hosting a MOUNTED account store whose nest
//! had gone away logged `SIGTERM — shutting down` at once and was still running
//! 40 s later, its pump pass (`account pump (ticker): step timings
//! total_ms=50602`) paying every nest-backed step's own deadline. The stop
//! deadline (`src/stop_deadline.rs`) bounds that at 3 s with exit code 2; this
//! test asks for more — that the orderly path itself reaches the pass and ends
//! it, so the agent exits **0** inside the bound. `agent_sigterm.rs`'s
//! unreachable-nest case cannot reach this: it provisions a capability with no
//! enrolled store, so nothing mounts and no pass ever runs.
//!
//! ## The nest that stops answering
//!
//! The agent reaches a real in-process nest through a forwarder this test owns,
//! which has three modes:
//!
//! - **open** — bytes pass straight through (the enrollment);
//! - **slow** — every chunk waits [`SLOW_CHUNK_DELAY`] before it is passed on,
//!   so the agent's first pass (its prologue, a few dozen nest round trips)
//!   takes many seconds instead of milliseconds and is certainly in flight
//!   when the nest goes quiet;
//! - **frozen** — nothing more is passed in either direction on any connection,
//!   open or new: every socket stays up and nobody ever answers — the
//!   `connect timed out` shape of a vanished box, every request in flight for
//!   as long as its own timeout.
//!
//! The observable is the exit status (`agent_sigterm.rs`'s module doc says why
//! "it went away" alone is vacuous): `code() == Some(0)` is the orderly path,
//! `Some(2)` the stop deadline ending an orderly path that overran.
//!
//! ## Run
//!
//! ```text
//! cargo test -p fauna-sync-agent --features tier3-nest --test agent_pump_sigterm_tier3
//! ```

#![cfg(unix)]

mod common;

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use common::{AgentWorld, await_agent, expect_ok};
use fauna_account_store::locks::{EngineLock, EngineLockOutcome};
use fauna_core::identity::ActorKeypair;
use fauna_ipc::sync::{BearerToken, RequestMethod, SyncCapability};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const OWNER_SECRET: [u8; 32] = [0x42; 32];
const DEVICE_ID: [u8; 32] = [0x07; 32];

/// How long the agent gets to mount the store after being provisioned, through
/// the slow forwarder (convention 14: a named, generous ceiling on a deadline
/// poll; a green run pays only the real latency).
const MOUNT_BUDGET: Duration = Duration::from_secs(90);

/// The forwarder's per-chunk delay in slow mode: a nest round trip then costs
/// twice this, so the prologue's few dozen serial round trips take seconds.
const SLOW_CHUNK_DELAY: Duration = Duration::from_millis(250);

/// How long after the freeze the signal is sent: long enough that the pass in
/// flight is waiting on a request nobody will answer.
const FROZEN_BEFORE_SIGNAL: Duration = Duration::from_millis(750);

/// How long the test waits for the exit after SIGTERM. The agent's own bound is
/// 3 s (`stop_deadline::STOP_EXIT_BUDGET`); the rest is slack for a loaded
/// machine, so a wedge past the bound still fails here with a diagnosis rather
/// than hanging the suite.
const EXIT_WAIT: Duration = Duration::from_secs(10);

const OPEN: u8 = 0;
const SLOW: u8 = 1;
const FROZEN: u8 = 2;

/// A TCP forwarder in front of the nest, its mode switchable at any time.
struct Forwarder {
    mode: Arc<AtomicU8>,
    url: String,
}

impl Forwarder {
    async fn start(upstream: std::net::SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let mode = Arc::new(AtomicU8::new(OPEN));
        let accept_mode = Arc::clone(&mode);
        tokio::spawn(async move {
            loop {
                let Ok((client, _)) = listener.accept().await else {
                    return;
                };
                let mode = Arc::clone(&accept_mode);
                tokio::spawn(async move {
                    if mode.load(Ordering::SeqCst) == FROZEN {
                        // Accepted and never answered: hold the socket open.
                        let _held = client;
                        return std::future::pending::<()>().await;
                    }
                    let Ok(nest) = TcpStream::connect(upstream).await else {
                        return;
                    };
                    let (client_rx, client_tx) = client.into_split();
                    let (nest_rx, nest_tx) = nest.into_split();
                    tokio::spawn(pass_on(client_rx, nest_tx, Arc::clone(&mode)));
                    pass_on(nest_rx, client_tx, mode).await;
                });
            }
        });
        Self { mode, url }
    }

    fn set(&self, mode: u8) {
        self.mode.store(mode, Ordering::SeqCst);
    }
}

/// One direction of one forwarded connection, obeying the mode chunk by chunk.
/// Once frozen it holds both halves for ever and passes nothing more on.
async fn pass_on(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    mode: Arc<AtomicU8>,
) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match from.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        if mode.load(Ordering::SeqCst) == SLOW {
            tokio::time::sleep(SLOW_CHUNK_DELAY).await;
        }
        if mode.load(Ordering::SeqCst) == FROZEN {
            let _held = (from, to);
            return std::future::pending::<()>().await;
        }
        if to.write_all(&buf[..n]).await.is_err() {
            return;
        }
    }
}

/// Every line of the agent's rolling log file(s) under `<root>/data/logs`.
fn agent_log(root: &Path) -> String {
    let mut out = String::new();
    if let Ok(dir) = std::fs::read_dir(root.join("data").join("logs")) {
        let mut files: Vec<_> = dir.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            if let Ok(text) = std::fs::read_to_string(&f) {
                out.push_str(&text);
            }
        }
    }
    out
}

/// The log lines that tell the story of a stop, for a failure's message.
fn stop_story(root: &Path) -> String {
    agent_log(root)
        .lines()
        .filter(|l| {
            l.contains("account pump")
                || l.contains("account runtime")
                || l.contains("account host")
                || l.contains("SIGTERM")
                || l.contains("overran")
                || l.contains("shutting down")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pump_pass_against_a_nest_that_stopped_answering_ends_orderly_on_sigterm() {
    let nest = fauna_nest::test_support::start_test_nest(OWNER_SECRET, None, |b| {
        fauna_nest::sync_handlers::register_sync_handlers(b);
        fauna_nest::folder_handlers::register_folders_handlers(b);
        fauna_nest::auth_handlers::register_auth_handlers(b);
    })
    .await;
    nest.state
        .db
        .create_user(&OWNER_SECRET, "free", "test")
        .await
        .unwrap();
    let upstream: std::net::SocketAddr = nest
        .base_url
        .trim_start_matches("http://")
        .parse()
        .expect("the test nest's base url is http://<addr>");
    let forwarder = Forwarder::start(upstream).await;
    let nest_url = forwarder.url.clone();

    let world = AgentWorld::new("fauna-agent-t3p-");
    let socket = world.socket_path();
    let keypair = ActorKeypair::from_secret(OWNER_SECRET);
    let actor_hex = hex::encode(keypair.actor_id().0);
    let named_row = hex::encode(DEVICE_ID);
    let store_dir = world
        .shared_store_root()
        .store_dir(&actor_hex)
        .expect("per-actor store dir");

    // ── The app enrolls this machine (through the forwarder, open), then is gone.
    common::enroll_as_w5_app(
        OWNER_SECRET,
        &world,
        &nest_url,
        &actor_hex,
        Some((&named_row, "test machine")),
        named_row.clone(),
    )
    .await;

    // ── The agent, app-dead, provisioned while the nest is slow.
    forwarder.set(SLOW);
    let mut agent = world.spawn_agent();
    await_agent(&socket);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    expect_ok(
        &socket,
        RequestMethod::ProvisionCapability(SyncCapability::new(
            vec![0x11; 32],
            keypair.actor_id().0.to_vec(),
            nest_url.clone(),
            named_row.clone(),
            BearerToken::new(nest.http_token.clone(), now + 3600),
        )),
    );

    // The mount: the agent's runtime holds the engine-singleton role.
    let deadline = Instant::now() + MOUNT_BUDGET;
    loop {
        match EngineLock::try_acquire(&store_dir) {
            EngineLockOutcome::Refused => break,
            outcome => {
                drop(outcome);
                assert!(
                    Instant::now() < deadline,
                    "the agent never mounted the account store within {MOUNT_BUDGET:?}:\n{}",
                    stop_story(world.root())
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }

    // ── The nest stops answering, with the first pass in flight.
    forwarder.set(FROZEN);
    tokio::time::sleep(FROZEN_BEFORE_SIGNAL).await;
    assert!(
        agent.try_wait().expect("try_wait").is_none(),
        "the agent exited before the signal"
    );
    // Non-vacuity: a pass that finished before the freeze would leave nothing
    // in flight for the stop to cut. A pass taking a second or more logs its
    // step timings at its end, and through the slow forwarder every pass does.
    let before = agent_log(world.root());
    assert!(
        !before.contains("step timings"),
        "a pump pass had already finished before the nest went quiet, so none is \
         in flight for the stop to cut — the forwarder is not slow enough:\n{}",
        stop_story(world.root())
    );

    // SAFETY: `kill(2)` on our own live, unreaped child.
    let sent = Instant::now();
    assert_eq!(
        unsafe { libc::kill(agent.pid() as libc::pid_t, libc::SIGTERM) },
        0,
        "kill(SIGTERM) failed: {}",
        std::io::Error::last_os_error()
    );
    let status = loop {
        if let Some(status) = agent.try_wait().expect("try_wait") {
            break status;
        }
        assert!(
            sent.elapsed() < EXIT_WAIT,
            "the agent was still running {EXIT_WAIT:?} after SIGTERM — past even \
             its own stop deadline:\n{}",
            stop_story(world.root())
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let took = sent.elapsed();
    eprintln!("stop with a pump pass against a frozen nest: {status:?} after {took:?}");
    assert_eq!(
        status.signal(),
        None,
        "the agent was killed by the signal instead of handling it"
    );
    assert_eq!(
        status.code(),
        Some(0),
        "the agent did not stop orderly with a pump pass in flight against a nest \
         that stopped answering ({status:?} after {took:?}; code 2 is the stop \
         deadline ending an orderly path that overran):\n{}",
        stop_story(world.root())
    );

    drop(forwarder);
    let _ = std::fs::remove_dir_all(world.root());
}
