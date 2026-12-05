//! Terms, the computed succession order, the wait rule and the partition rule
//! (`docs/goal/architecture/collective.md` § The coordinator; § The build
//! design → *The term in numbers*).
//!
//! Every node derives the same succession order from the record; the waiting
//! is judged by each node's own clock, so nothing here needs clocks to agree.
//! The partition rule is the acceptance rule: the valid term with the highest
//! `n` stands, on a tie the lower coordinator key — so when two sides of a
//! partition meet, both take the same term, and every other entry stands.

use std::collections::BTreeMap;

use fauna_cbor::Cid;

use crate::entry::{Body, cause, kind};
use crate::id::NodeId;
use crate::offer::{Offer, resolve};
use crate::record::Record;
use crate::roster::View;

/// A valid term.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    pub cid: Cid,
    pub n: u64,
    pub coordinator: NodeId,
    pub author: NodeId,
    pub at: u64,
    pub cause: String,
    pub prev: Option<Cid>,
    pub offer: Cid,
}

/// Every valid term held: signed by the coordinator it names, or by the
/// previous term's coordinator handing over; by a member whose entry stands;
/// naming a coordinator whose cited offer is its own with `coord` above 0
/// and whose `from` and `until` enclose the term's `at` within `skew_ms`;
/// following a held term only with a higher `n`.
pub fn valid_terms(record: &Record, view: &View) -> Vec<Term> {
    let raw: BTreeMap<Cid, Term> = record
        .of_kind(kind::TERM)
        .filter_map(|e| match &e.body {
            Body::Term(b) => Some((
                e.cid,
                Term {
                    cid: e.cid,
                    n: b.n,
                    coordinator: b.coordinator,
                    author: e.author,
                    at: e.at,
                    cause: b.cause.clone(),
                    prev: b.prev,
                    offer: b.offer,
                },
            )),
            _ => None,
        })
        .collect();
    raw.values()
        .filter(|t| {
            if !view.stands(&t.author, t.at) || !view.is_member(&t.coordinator) {
                return false;
            }
            let skew = view.params.skew_ms;
            let encloses = |e: &crate::entry::Entry| match &e.body {
                Body::Offer(b) => {
                    b.from.saturating_sub(skew) <= t.at && t.at <= b.until.saturating_add(skew)
                }
                _ => false,
            };
            let offer_ok = record
                .get(&t.offer)
                .is_some_and(|o| o.author == t.coordinator && encloses(o))
                && resolve(record, &t.offer).is_some_and(|(_, c)| c.coord > 0);
            if !offer_ok {
                return false;
            }
            let prev = t.prev.and_then(|p| raw.get(&p));
            if prev.is_some_and(|p| p.n >= t.n) {
                return false;
            }
            if t.author == t.coordinator {
                return t.cause != cause::HANDOVER || prev.is_some();
            }
            t.cause == cause::HANDOVER && prev.is_some_and(|p| p.coordinator == t.author)
        })
        .cloned()
        .collect()
}

/// The current term: the valid term with the highest `n`, on a tie the lower
/// coordinator key (then the lower address).
pub fn current(record: &Record, view: &View) -> Option<Term> {
    valid_terms(record, view).into_iter().max_by(|a, b| {
        a.n.cmp(&b.n)
            .then(b.coordinator.cmp(&a.coordinator))
            .then(b.cid.cmp(&a.cid))
    })
}

/// The succession order: nodes by the `coord` of their standing offer,
/// highest first, ties by lower key; only live, awake offers with `coord`
/// above 0.
pub fn succession(offers: &BTreeMap<NodeId, Offer>, now: u64) -> Vec<NodeId> {
    let mut v: Vec<(&NodeId, u64)> = offers
        .iter()
        .filter(|(_, o)| o.coordinates(now))
        .map(|(n, o)| (n, o.content.coord))
        .collect();
    v.sort_by(|(na, ca), (nb, cb)| cb.cmp(ca).then(na.cmp(nb)));
    v.into_iter().map(|(n, _)| *n).collect()
}

/// What a node has heard, by its own clock.
#[derive(Clone, Debug, Default)]
pub struct Hearing {
    /// When this node started listening: a node never heard counts as heard
    /// then.
    pub started: u64,
    /// The last frame from each node.
    pub last: BTreeMap<NodeId, u64>,
    /// The start of each node's present unbroken run of hearing.
    pub since: BTreeMap<NodeId, u64>,
}

impl Hearing {
    pub fn new(started: u64) -> Self {
        Hearing {
            started,
            ..Default::default()
        }
    }

    /// A frame from `node` at `now`; a gap over `silence_ms` breaks the run.
    pub fn heard(&mut self, node: NodeId, now: u64, silence_ms: u64) {
        let broken = self
            .last
            .get(&node)
            .is_none_or(|l| now.saturating_sub(*l) > silence_ms);
        if broken {
            self.since.insert(node, now);
        }
        self.last.insert(node, now);
    }

    /// How long `node` has been unheard at `now`.
    pub fn unheard_for(&self, node: &NodeId, now: u64) -> u64 {
        now.saturating_sub(
            self.last
                .get(node)
                .copied()
                .unwrap_or(self.started)
                .max(self.started),
        )
    }

    /// Whether `node` is HEARD: a frame within `silence_ms`.
    pub fn is_heard(&self, node: &NodeId, now: u64, silence_ms: u64) -> bool {
        self.last
            .get(node)
            .is_some_and(|l| now.saturating_sub(*l) <= silence_ms)
    }

    /// How long `node` has been heard without a break, 0 when not heard.
    pub fn heard_run(&self, node: &NodeId, now: u64, silence_ms: u64) -> u64 {
        if !self.is_heard(node, now, silence_ms) {
            return 0;
        }
        now.saturating_sub(self.since.get(node).copied().unwrap_or(now))
    }
}

/// An objection or challenge in force against the current coordinator, by
/// this node's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Against {
    /// An objection this node reproduced at `since`: the coordinator is
    /// silent from then and skipped for the next term; position k waits
    /// (k − 1) × `silence_ms`.
    Objection { since: u64 },
    /// A challenge (the objection of check 5) held since `since`: position k
    /// waits k × `silence_ms`, so the coordinator has the time to adopt it.
    Challenge { since: u64 },
}

/// A term this node should write now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raise {
    pub n: u64,
    pub prev: Option<Cid>,
    pub coordinator: NodeId,
    pub cause: &'static str,
}

/// The inputs of [`decide`].
pub struct Situation<'a> {
    pub me: NodeId,
    pub now: u64,
    pub silence_ms: u64,
    pub current: Option<&'a Term>,
    pub offers: &'a BTreeMap<NodeId, Offer>,
    pub hearing: &'a Hearing,
    pub against: Option<Against>,
}

/// Whether this node should write a term now, and which. Pure: the same
/// situation always answers the same.
pub fn decide(s: &Situation) -> Option<Raise> {
    let order = succession(s.offers, s.now);
    let unheard_all = |nodes: &[NodeId], t: u64| {
        nodes
            .iter()
            .all(|n| *n == s.me || s.hearing.unheard_for(n, s.now) >= t)
    };
    let Some(cur) = s.current else {
        // No term yet: the order's first writes term 1 at once; position i
        // waits i × silence on every node above it.
        let i = order.iter().position(|n| *n == s.me)?;
        let t = (i as u64).saturating_mul(s.silence_ms);
        return unheard_all(&order[..i], t).then_some(Raise {
            n: 1,
            prev: None,
            coordinator: s.me,
            cause: cause::FIRST,
        });
    };
    let c = cur.coordinator;
    let next = |coordinator: NodeId, cause: &'static str| Raise {
        n: cur.n.saturating_add(1),
        prev: Some(cur.cid),
        coordinator,
        cause,
    };

    if c == s.me {
        // Handover: before sleeping or withdrawing, at once; else to the first
        // node that outranks me once heard with a standing offer for
        // 2 × silence without a break.
        let my = order.iter().position(|n| *n == s.me);
        let above = &order[..my.unwrap_or(order.len())];
        if my.is_none() {
            return above.first().map(|n| next(*n, cause::HANDOVER));
        }
        return above
            .iter()
            .find(|n| s.hearing.heard_run(n, s.now, s.silence_ms) >= s.silence_ms.saturating_mul(2))
            .map(|n| next(*n, cause::HANDOVER));
    }

    let declared_absent = s
        .offers
        .get(&c)
        .is_some_and(|o| o.live(s.now) && !o.coordinates(s.now));
    let rest: Vec<NodeId> = order.iter().copied().filter(|n| *n != c).collect();
    let i = rest.iter().position(|n| *n == s.me)?;
    let k = i as u64 + 1;
    let above = &rest[..i];
    match s.against {
        Some(Against::Objection { since }) => {
            let t = (k - 1).saturating_mul(s.silence_ms);
            (s.now.saturating_sub(since) >= t && unheard_all(above, t))
                .then(|| next(s.me, cause::OBJECTION))
        }
        Some(Against::Challenge { since }) => {
            let t = k.saturating_mul(s.silence_ms);
            (s.now.saturating_sub(since) >= t && unheard_all(above, t))
                .then(|| next(s.me, cause::OBJECTION))
        }
        None if declared_absent => {
            // Skipped at once: position i waits only on the nodes above it.
            let t = (i as u64).saturating_mul(s.silence_ms);
            unheard_all(above, t).then(|| next(s.me, cause::SILENCE))
        }
        None => {
            let t = k.saturating_mul(s.silence_ms);
            (s.hearing.unheard_for(&c, s.now) >= t && unheard_all(above, t))
                .then(|| next(s.me, cause::SILENCE))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::{OfferContent, When};

    fn offer(node: u8, coord: u64, asleep: bool) -> (NodeId, Offer) {
        let n = NodeId([node; 32]);
        (
            n,
            Offer {
                node: n,
                cid: Cid::of_raw(&[node]),
                chain: Cid::of_raw(&[node]),
                from: 0,
                until: 1_000_000,
                content: OfferContent {
                    amounts: Default::default(),
                    when: When::default(),
                    kinds: vec![],
                    access: vec![],
                    holds: vec![],
                    coord,
                    asleep,
                },
            },
        )
    }

    fn term(n: u64, c: u8) -> Term {
        Term {
            cid: Cid::of_raw(&[n as u8, c]),
            n,
            coordinator: NodeId([c; 32]),
            author: NodeId([c; 32]),
            at: 0,
            cause: "first".into(),
            prev: None,
            offer: Cid::of_raw(&[c]),
        }
    }

    #[test]
    fn the_order_is_by_coord_then_key_and_skips_asleep_and_zero() {
        let offers: BTreeMap<_, _> = [
            offer(3, 10, false),
            offer(1, 10, false),
            offer(2, 50, false),
            offer(4, 0, false),
            offer(5, 99, true),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            succession(&offers, 5),
            vec![NodeId([2; 32]), NodeId([1; 32]), NodeId([3; 32])]
        );
    }

    #[test]
    fn silence_waits_grow_with_rank() {
        let offers: BTreeMap<_, _> = [
            offer(1, 30, false),
            offer(2, 20, false),
            offer(3, 10, false),
        ]
        .into_iter()
        .collect();
        let cur = term(4, 1);
        let mut h = Hearing::new(0);
        for n in 1..=3 {
            h.heard(NodeId([n; 32]), 0, 100);
        }
        let at = |me: u8, now: u64, h: &Hearing| {
            decide(&Situation {
                me: NodeId([me; 32]),
                now,
                silence_ms: 100,
                current: Some(&cur),
                offers: &offers,
                hearing: h,
                against: None,
            })
        };
        assert_eq!(at(2, 99, &h), None);
        let r = at(2, 100, &h).unwrap();
        assert_eq!(
            (r.n, r.coordinator, r.cause),
            (5, NodeId([2; 32]), "silence")
        );
        // Position 2 waits twice as long, and on node 2 too.
        assert_eq!(at(3, 150, &h), None);
        assert!(at(3, 200, &h).is_some());
        h.heard(NodeId([2; 32]), 150, 100);
        assert_eq!(at(3, 200, &h), None);
    }

    #[test]
    fn a_declared_absence_is_skipped_at_once() {
        let offers: BTreeMap<_, _> = [offer(1, 30, true), offer(2, 20, false)]
            .into_iter()
            .collect();
        let cur = term(1, 1);
        let mut h = Hearing::new(0);
        h.heard(NodeId([1; 32]), 10, 100);
        let r = decide(&Situation {
            me: NodeId([2; 32]),
            now: 10,
            silence_ms: 100,
            current: Some(&cur),
            offers: &offers,
            hearing: &h,
            against: None,
        });
        assert_eq!(r.map(|r| r.n), Some(2));
    }

    #[test]
    fn an_objection_waits_one_rank_less_and_a_challenge_a_full_rank() {
        let offers: BTreeMap<_, _> = [offer(1, 30, false), offer(2, 20, false)]
            .into_iter()
            .collect();
        let cur = term(1, 1);
        let mut h = Hearing::new(0);
        h.heard(NodeId([1; 32]), 50, 100);
        let ask = |against, now| {
            decide(&Situation {
                me: NodeId([2; 32]),
                now,
                silence_ms: 100,
                current: Some(&cur),
                offers: &offers,
                hearing: &h,
                against: Some(against),
            })
        };
        assert_eq!(
            ask(Against::Objection { since: 50 }, 50).map(|r| r.cause),
            Some("objection")
        );
        assert_eq!(ask(Against::Challenge { since: 50 }, 149), None);
        assert!(ask(Against::Challenge { since: 50 }, 150).is_some());
    }

    #[test]
    fn the_coordinator_hands_over_to_a_node_heard_for_two_silences() {
        let offers: BTreeMap<_, _> = [offer(1, 30, false), offer(2, 50, false)]
            .into_iter()
            .collect();
        let cur = term(1, 1);
        let mut h = Hearing::new(0);
        let me = NodeId([1; 32]);
        let ask = |now, h: &Hearing| {
            decide(&Situation {
                me,
                now,
                silence_ms: 100,
                current: Some(&cur),
                offers: &offers,
                hearing: h,
                against: None,
            })
        };
        for t in (0..=150).step_by(50) {
            h.heard(NodeId([2; 32]), t, 100);
        }
        assert_eq!(ask(150, &h), None);
        h.heard(NodeId([2; 32]), 200, 100);
        let r = ask(200, &h).unwrap();
        assert_eq!((r.coordinator, r.cause), (NodeId([2; 32]), "handover"));
    }

    #[test]
    fn the_first_term_goes_to_the_top_of_the_order() {
        let offers: BTreeMap<_, _> = [offer(1, 30, false), offer(2, 20, false)]
            .into_iter()
            .collect();
        let h = Hearing::new(0);
        let ask = |me: u8, now| {
            decide(&Situation {
                me: NodeId([me; 32]),
                now,
                silence_ms: 100,
                current: None,
                offers: &offers,
                hearing: &h,
                against: None,
            })
        };
        assert_eq!(ask(1, 0).map(|r| r.n), Some(1));
        assert_eq!(ask(2, 50), None);
        assert_eq!(ask(2, 100).map(|r| r.cause), Some("first"));
    }
}
