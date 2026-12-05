//! The in-process test link: a simulated network of nodes, each joined to
//! every other by a direct link — or, in the relayed form, each joined only
//! to a carrier that is no member, which delivers a tagged frame to the nodes
//! that listed the tag and anything else to every node — with injectable
//! loss, delay (and so reorder) and partition (`docs/goal/architecture/collective.md` § The build
//! design → *The crate*, the `link` module). Deterministic: its randomness
//! is a seeded stream, its clock a number.

use crate::id::{Entropy, SeededEntropy};
use crate::link::{Dest, LinkId, Reach, Wire, msg};
use crate::node::{Input, Node, Output};
use crate::seal::{Frame, Tag};

/// The one link of each node in the relayed form.
pub const RELAY: LinkId = LinkId(u32::MAX);

struct Flight {
    at: u64,
    seq: u64,
    to: usize,
    link: LinkId,
    bytes: Vec<u8>,
}

/// A simulated network.
pub struct Net {
    pub nodes: Vec<Node>,
    pub now: u64,
    /// The chance a frame is lost, in parts per million.
    pub loss_ppm: u64,
    /// Each frame's delay is drawn from this range, inclusive — a wide range
    /// reorders.
    pub delay_ms: (u64, u64),
    /// Every frame put on the wire, as a carrier would see it.
    pub observed: Vec<Vec<u8>>,
    groups: Option<Vec<usize>>,
    /// Relayed form: the tags each node listed with the carrier.
    listens: Option<Vec<Vec<Tag>>>,
    queue: Vec<Flight>,
    seq: u64,
    wake: Vec<u64>,
    rng: SeededEntropy,
}

impl Net {
    /// A network of `nodes`, every pair joined, its links brought up at `now`.
    pub fn new(nodes: Vec<Node>, now: u64, seed: &[u8]) -> Net {
        let n = nodes.len();
        let mut net = Net {
            nodes,
            now,
            loss_ppm: 0,
            delay_ms: (1, 1),
            observed: Vec::new(),
            groups: None,
            listens: None,
            queue: Vec::new(),
            seq: 0,
            wake: vec![now; n],
            rng: SeededEntropy::new(seed),
        };
        for i in 0..n {
            for j in 0..n {
                if i != j {
                    let reach = Reach {
                        to: Dest::Node(net.nodes[j].id()),
                        direct: true,
                    };
                    net.input(
                        i,
                        Input::LinkUp {
                            link: LinkId(j as u32),
                            reach,
                        },
                    );
                }
            }
        }
        net
    }

    /// A network of `nodes`, each joined only to a carrier that is no member
    /// (one link, [`RELAY`], to the collective, not direct).
    pub fn relayed(nodes: Vec<Node>, now: u64, seed: &[u8]) -> Net {
        let n = nodes.len();
        let mut net = Net {
            nodes,
            now,
            loss_ppm: 0,
            delay_ms: (1, 1),
            observed: Vec::new(),
            groups: None,
            listens: Some(vec![Vec::new(); n]),
            queue: Vec::new(),
            seq: 0,
            wake: vec![now; n],
            rng: SeededEntropy::new(seed),
        };
        for i in 0..n {
            net.input(
                i,
                Input::LinkUp {
                    link: RELAY,
                    reach: Reach {
                        to: Dest::Collective,
                        direct: false,
                    },
                },
            );
        }
        net
    }

    /// The tags node `i` listed with the carrier.
    pub fn listened(&self, i: usize) -> &[Tag] {
        self.listens.as_ref().map_or(&[], |l| l[i].as_slice())
    }

    /// Split the nodes into groups: `groups[i]` is node i's; frames between
    /// groups are lost.
    pub fn partition(&mut self, groups: Vec<usize>) {
        self.groups = Some(groups);
    }

    pub fn heal(&mut self) {
        self.groups = None;
    }

    fn draw(&mut self, below: u64) -> u64 {
        if below == 0 {
            return 0;
        }
        let mut b = [0u8; 8];
        self.rng.fill(&mut b);
        u64::from_le_bytes(b) % below
    }

    /// Hand node `i` an input at the present time and carry out its outputs.
    pub fn input(&mut self, i: usize, input: Input) {
        let outs = self.nodes[i].handle(input, self.now);
        self.carry(i, outs);
    }

    fn carry(&mut self, from: usize, outs: Vec<Output>) {
        for o in outs {
            match o {
                Output::Send { link, frame, .. } => {
                    self.observed.push(frame.clone());
                    if self.listens.is_some() {
                        if link != RELAY {
                            continue;
                        }
                        let tag = Wire::decode(&frame)
                            .ok()
                            .filter(|w| w.kind == msg::FRAME)
                            .and_then(|w| w.body::<Frame>().ok())
                            .and_then(|f| f.to);
                        for to in 0..self.nodes.len() {
                            let listens = &self.listens.as_ref().expect("relayed")[to];
                            if to != from && tag.is_none_or(|t| listens.contains(&t.0)) {
                                self.fly(from, to, RELAY, frame.clone());
                            }
                        }
                        continue;
                    }
                    let to = link.0 as usize;
                    if to >= self.nodes.len() {
                        continue;
                    }
                    self.fly(from, to, LinkId(from as u32), frame);
                }
                Output::Listen { tags, .. } => {
                    if let Some(l) = self.listens.as_mut() {
                        l[from] = tags;
                    }
                }
                Output::WakeAt(t) => self.wake[from] = t,
                _ => {}
            }
        }
    }

    fn fly(&mut self, from: usize, to: usize, link: LinkId, bytes: Vec<u8>) {
        if self.groups.as_ref().is_some_and(|g| g[from] != g[to]) {
            return;
        }
        if self.draw(1_000_000) < self.loss_ppm {
            return;
        }
        let (lo, hi) = self.delay_ms;
        let at = self.now + lo + self.draw(hi.saturating_sub(lo) + 1);
        self.seq += 1;
        self.queue.push(Flight {
            at,
            seq: self.seq,
            to,
            link,
            bytes,
        });
    }

    /// Deliver every frame in flight, and every frame those deliveries send,
    /// without waking any node: what was said is heard, and nothing new is
    /// begun. The clock moves to the last delivery.
    pub fn settle(&mut self) {
        while let Some(pos) =
            (0..self.queue.len()).min_by_key(|i| (self.queue[*i].at, self.queue[*i].seq))
        {
            let f = self.queue.swap_remove(pos);
            self.now = self.now.max(f.at);
            let outs = self.nodes[f.to].handle(
                Input::Frame {
                    link: f.link,
                    bytes: f.bytes,
                },
                self.now,
            );
            self.carry(f.to, outs);
        }
    }

    /// Run until `until`, delivering frames and waking nodes in time order.
    pub fn run_until(&mut self, until: u64) {
        loop {
            let next_flight = self.queue.iter().map(|f| (f.at, f.seq)).min();
            let next_wake = self
                .wake
                .iter()
                .copied()
                .enumerate()
                .min_by_key(|(_, t)| *t);
            let t_flight = next_flight.map(|(t, _)| t).unwrap_or(u64::MAX);
            let t_wake = next_wake.map(|(_, t)| t).unwrap_or(u64::MAX);
            let t = t_flight.min(t_wake);
            if t > until {
                self.now = until;
                return;
            }
            self.now = self.now.max(t);
            if t_flight <= t_wake {
                let (at, seq) = next_flight.expect("some");
                let pos = self
                    .queue
                    .iter()
                    .position(|f| f.at == at && f.seq == seq)
                    .expect("held");
                let f = self.queue.swap_remove(pos);
                self.input(
                    f.to,
                    Input::Frame {
                        link: f.link,
                        bytes: f.bytes,
                    },
                );
            } else {
                let (i, _) = next_wake.expect("some");
                self.wake[i] = u64::MAX;
                self.input(i, Input::Tick);
            }
        }
    }
}
