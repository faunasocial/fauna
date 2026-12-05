//! The roster, the admission rule, the collective's parameters and the
//! standing, as a VIEW derived from the record
//! (`docs/goal/architecture/collective.md` § The build design → *The record's
//! entries*, "Admission is data"; § *Chains and the standing*).
//!
//! The view is a pure function of the record and the host's registered
//! admission rules, so every node holding the same record derives the same.

use std::collections::{BTreeMap, BTreeSet};

use fauna_cbor::Cid;

use crate::entry::{ADMIN_SIGNED, Body, Params, RosterBody, StandingBody, kind};
use crate::id::NodeId;
use crate::record::Record;

/// A roster as the admission rule reads it.
pub type Roster = RosterBody;

/// An admission rule a host registers, named by `rule` in the roster.
pub trait Admission {
    fn rule(&self) -> &str;
    fn admits(&self, node: &NodeId, arg: &[u8], roster: &Roster) -> bool;
}

/// The host's admission rules, by name. `admin-signed` is built in.
#[derive(Default)]
pub struct Admissions {
    rules: BTreeMap<String, Box<dyn Admission>>,
}

impl Admissions {
    pub fn register(&mut self, a: Box<dyn Admission>) {
        self.rules.insert(a.rule().to_string(), a);
    }

    /// Whether `node` is a member under `roster`. A roster's admins are
    /// members under every rule; `admin-signed` makes a member of whoever
    /// the roster lists; another rule asks the host's registration, and a
    /// rule no host registered admits nobody else.
    pub fn listed(&self, node: &NodeId, roster: &Roster) -> bool {
        if roster.admins.contains(node) {
            return true;
        }
        if roster.admission.rule == ADMIN_SIGNED {
            return roster
                .members
                .binary_search_by(|m| m.node.cmp(node))
                .is_ok();
        }
        self.rules
            .get(&roster.admission.rule)
            .is_some_and(|a| a.admits(node, &roster.admission.arg, roster))
    }
}

/// One roster of the current chain: its address, its `at`, its body.
#[derive(Clone, Debug)]
pub struct ChainLink {
    pub cid: Cid,
    pub at: u64,
    pub author: NodeId,
    pub body: RosterBody,
}

/// The current standing entry.
#[derive(Clone, Debug)]
pub struct Standing {
    pub cid: Cid,
    pub body: StandingBody,
}

/// What the record says about the collective's membership, parameters and
/// standing.
#[derive(Clone, Debug)]
pub struct View {
    /// The first entry's admins: the authority before any roster.
    pub founders: BTreeSet<NodeId>,
    /// The current roster's chain, oldest first; empty before any roster.
    pub chain: Vec<ChainLink>,
    /// Every node the current roster makes a member.
    pub members: BTreeSet<NodeId>,
    /// The current roster's admins, or the founders before any roster.
    pub admins: BTreeSet<NodeId>,
    pub params: Params,
    pub standing: Option<Standing>,
    /// Standing entries refused (a promotion naming no settlement) or held
    /// out of force (naming a settlement not held), for the host to show.
    pub standing_not_in_force: Vec<Cid>,
    /// Members of earlier rosters of the chain and when each was dropped.
    dropped: BTreeMap<NodeId, u64>,
    /// Admins of earlier rosters of the chain and when each stopped being one.
    dropped_admins: BTreeMap<NodeId, u64>,
}

impl View {
    pub fn derive(record: &Record, admissions: &Admissions) -> View {
        let founders: BTreeSet<NodeId> = record.first().admins.iter().copied().collect();
        let valid = record.valid_rosters();
        // The current roster: highest rev, on a tie the lower address.
        let current = valid
            .iter()
            .max_by(|(ca, (_, _, a)), (cb, (_, _, b))| a.rev.cmp(&b.rev).then(cb.cmp(ca)))
            .map(|(c, _)| *c);
        let mut chain = Vec::new();
        let mut at = current;
        while let Some(c) = at {
            let (t, author, b) = &valid[&c];
            chain.push(ChainLink {
                cid: c,
                at: *t,
                author: *author,
                body: b.clone(),
            });
            at = b.prev;
        }
        chain.reverse();

        let (members, admins, params) = match chain.last() {
            None => (founders.clone(), founders.clone(), Params::default()),
            Some(top) => {
                let mut m: BTreeSet<NodeId> = top.body.admins.iter().copied().collect();
                m.extend(
                    top.body
                        .members
                        .iter()
                        .map(|x| x.node)
                        .filter(|n| admissions.listed(n, &top.body)),
                );
                (
                    m,
                    top.body.admins.iter().copied().collect(),
                    top.body.params.clone(),
                )
            }
        };

        // Removal wins: a node listed by a roster of the chain and not by the
        // one after it was dropped at that later roster's `at`; the last drop
        // counts.
        let mut dropped = BTreeMap::new();
        for w in chain.windows(2) {
            let candidates: BTreeSet<NodeId> = w[0]
                .body
                .admins
                .iter()
                .copied()
                .chain(w[0].body.members.iter().map(|m| m.node))
                .collect();
            for n in candidates {
                if admissions.listed(&n, &w[0].body) && !admissions.listed(&n, &w[1].body) {
                    dropped.insert(n, w[1].at);
                }
            }
        }
        if let Some(first) = chain.first() {
            for n in &founders {
                if !admissions.listed(n, &first.body) {
                    dropped.entry(*n).or_insert(first.at);
                }
            }
        }

        // The same rule for admins: an admin of one roster of the chain and
        // not of the next stopped at that next roster's `at`.
        let mut dropped_admins = BTreeMap::new();
        for w in chain.windows(2) {
            for n in &w[0].body.admins {
                if !w[1].body.admins.contains(n) {
                    dropped_admins.insert(*n, w[1].at);
                }
            }
        }
        if let Some(first) = chain.first() {
            for n in &founders {
                if !first.body.admins.contains(n) {
                    dropped_admins.entry(*n).or_insert(first.at);
                }
            }
        }

        let mut view = View {
            founders,
            chain,
            members,
            admins,
            params,
            standing: None,
            standing_not_in_force: Vec::new(),
            dropped,
            dropped_admins,
        };
        view.derive_standing(record);
        view
    }

    /// Whether `node` is a member now.
    pub fn is_member(&self, node: &NodeId) -> bool {
        self.members.contains(node)
    }

    pub fn is_admin(&self, node: &NodeId) -> bool {
        self.admins.contains(node)
    }

    /// Whether an entry by `node` dated `at` is an admin's: `node` is an
    /// admin of the current roster, or was one of an earlier roster of the
    /// chain and `at` is not later than the roster that dropped it.
    pub fn admin_stands(&self, node: &NodeId, at: u64) -> bool {
        self.is_admin(node) || self.dropped_admins.get(node).is_some_and(|d| at <= *d)
    }

    /// Whether an entry by `node` dated `at` stands: its author is a member,
    /// or was one and the entry is not later than the roster that dropped it.
    pub fn stands(&self, node: &NodeId, at: u64) -> bool {
        if self.is_member(node) {
            return true;
        }
        self.dropped.get(node).is_some_and(|d| at <= *d)
    }

    /// The current roster's address.
    pub fn roster_cid(&self) -> Option<Cid> {
        self.chain.last().map(|l| l.cid)
    }

    /// The current roster's author is who writes its epoch; its address and
    /// author.
    pub fn roster(&self) -> Option<&ChainLink> {
        self.chain.last()
    }

    fn derive_standing(&mut self, record: &Record) {
        let all: BTreeMap<Cid, (NodeId, StandingBody)> = record
            .of_kind(kind::STANDING)
            .filter_map(|e| match &e.body {
                Body::Standing(b) => Some((e.cid, (e.author, b.clone()))),
                _ => None,
            })
            .collect();
        let mut in_force: Vec<(Cid, &StandingBody)> = Vec::new();
        for (cid, (author, b)) in &all {
            if !self.admins.contains(author) {
                continue;
            }
            let prev = b.prev.and_then(|p| all.get(&p)).map(|(_, pb)| pb);
            let promotes = b.binding()
                && match prev {
                    None => true,
                    Some(p) => {
                        !p.binding()
                            || !b.kinds.iter().all(|k| p.kinds.contains(k))
                            || b.cost_fn != p.cost_fn
                            || b.planner != p.planner
                            || b.interaction != p.interaction
                    }
                };
            if promotes && b.settled.is_empty() {
                self.standing_not_in_force.push(*cid);
                continue;
            }
            let held = b.settled.iter().all(|s| {
                record
                    .get(s)
                    .is_some_and(|e| e.kind == kind::PLAN_SETTLEMENT)
            });
            if !held {
                self.standing_not_in_force.push(*cid);
                continue;
            }
            in_force.push((*cid, b));
        }
        self.standing = in_force
            .into_iter()
            .max_by(|(ca, a), (cb, b)| a.rev.cmp(&b.rev).then(cb.cmp(ca)))
            .map(|(cid, b)| Standing {
                cid,
                body: b.clone(),
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::Buf;
    use crate::entry::{AdmissionSpec, CollectiveBody, Entry, Member};
    use crate::id::{KeypairSigner, Signer};

    struct Fx {
        a: KeypairSigner,
        b: KeypairSigner,
        c: KeypairSigner,
        record: Record,
    }

    fn fx() -> Fx {
        let a = KeypairSigner::from_secret([1; 32]);
        let b = KeypairSigner::from_secret([2; 32]);
        let c = KeypairSigner::from_secret([3; 32]);
        let f = Entry::sign(
            &a,
            kind::COLLECTIVE,
            None,
            0,
            &CollectiveBody {
                name: "t".into(),
                nonce: [0; 16],
                admins: vec![a.node()],
            },
        )
        .unwrap();
        Fx {
            a,
            b,
            c,
            record: Record::new(f).unwrap(),
        }
    }

    fn roster(fx: &mut Fx, at: u64, rev: u64, prev: Option<Cid>, m: &[NodeId]) -> Cid {
        let mut members: Vec<Member> = m
            .iter()
            .map(|n| Member {
                node: *n,
                label: None,
            })
            .collect();
        members.sort_by_key(|x| x.node);
        let e = Entry::sign(
            &fx.a,
            kind::ROSTER,
            Some(fx.record.collective()),
            at,
            &RosterBody {
                rev,
                prev,
                members,
                admins: vec![fx.a.node()],
                admission: AdmissionSpec {
                    rule: ADMIN_SIGNED.into(),
                    arg: Buf::new(),
                },
                params: Params {
                    silence_ms: 1_000,
                    ..Params::default()
                },
                resources: Default::default(),
            },
        )
        .unwrap();
        let cid = e.cid;
        fx.record.insert(e, u64::MAX / 2, 0);
        cid
    }

    #[test]
    fn before_any_roster_the_founders_are_the_members() {
        let fx = fx();
        let v = View::derive(&fx.record, &Admissions::default());
        assert!(v.is_member(&fx.a.node()) && !v.is_member(&fx.b.node()));
        assert_eq!(v.params, Params::default());
    }

    #[test]
    fn the_highest_rev_stands_and_a_removal_wins_over_later_entries() {
        let mut fx = fx();
        let (a, b, c) = (fx.a.node(), fx.b.node(), fx.c.node());
        let r1 = roster(&mut fx, 100, 1, None, &[a, b, c]);
        let _r2 = roster(&mut fx, 200, 2, Some(r1), &[a, c]);
        let v = View::derive(&fx.record, &Admissions::default());
        assert_eq!(v.params.silence_ms, 1_000);
        assert!(v.is_member(&c) && !v.is_member(&b));
        assert!(v.stands(&b, 150) && v.stands(&b, 200) && !v.stands(&b, 201));
        assert!(v.stands(&c, 10_000));
    }

    #[test]
    fn a_rule_no_host_registered_admits_only_the_admins() {
        struct Everyone;
        impl Admission for Everyone {
            fn rule(&self) -> &str {
                "everyone"
            }
            fn admits(&self, _: &NodeId, _: &[u8], _: &Roster) -> bool {
                true
            }
        }
        let mut r = RosterBody {
            rev: 1,
            prev: None,
            members: vec![],
            admins: vec![NodeId([9; 32])],
            admission: AdmissionSpec {
                rule: "everyone".into(),
                arg: Buf::new(),
            },
            params: Params::default(),
            resources: Default::default(),
        };
        let none = Admissions::default();
        let mut some = Admissions::default();
        some.register(Box::new(Everyone));
        assert!(!none.listed(&NodeId([1; 32]), &r));
        assert!(some.listed(&NodeId([1; 32]), &r));
        r.admission.rule = ADMIN_SIGNED.into();
        assert!(!some.listed(&NodeId([1; 32]), &r));
        assert!(some.listed(&NodeId([9; 32]), &r));
    }

    #[test]
    fn a_binding_standing_naming_no_settlement_is_refused() {
        let mut fx = fx();
        let a = fx.a.node();
        roster(&mut fx, 100, 1, None, &[a]);
        let cf = Cid::of_raw(b"cost");
        let mk = |main: &str, rev: u64, settled: Vec<Cid>| StandingBody {
            rev,
            prev: None,
            main: main.into(),
            kinds: vec![],
            cost_fn: cf,
            interaction: None,
            planner: None,
            settled,
        };
        let adv = Entry::sign(
            &fx.a,
            kind::STANDING,
            Some(fx.record.collective()),
            110,
            &mk("advisory", 1, vec![]),
        )
        .unwrap();
        let bind = Entry::sign(
            &fx.a,
            kind::STANDING,
            Some(fx.record.collective()),
            120,
            &mk("binding", 2, vec![]),
        )
        .unwrap();
        let bind_unheld = Entry::sign(
            &fx.a,
            kind::STANDING,
            Some(fx.record.collective()),
            130,
            &mk("binding", 3, vec![Cid::of_raw(b"settlement")]),
        )
        .unwrap();
        for e in [adv.clone(), bind.clone(), bind_unheld.clone()] {
            fx.record.insert(e, 1_000, 0);
        }
        let v = View::derive(&fx.record, &Admissions::default());
        assert_eq!(v.standing.as_ref().map(|s| s.cid), Some(adv.cid));
        assert!(v.standing_not_in_force.contains(&bind.cid));
        assert!(v.standing_not_in_force.contains(&bind_unheld.cid));
    }
}
