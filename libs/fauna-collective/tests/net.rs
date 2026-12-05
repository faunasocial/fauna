//! The first part's network properties, over the in-process lossy link
//! (`docs/goal/architecture/collective.md` § The build design; the first
//! part's definition of success):
//!
//! - any delivery order converges to one record;
//! - two partitions heal to the higher term, every non-plan entry kept;
//! - a non-member relay learns nothing but sizes (and the collective, the
//!   addressee and the timing the design accepts).

use std::collections::BTreeSet;

use fauna_collective::bytes::Buf;
use fauna_collective::entry::{
    ADMIN_SIGNED, AdmissionSpec, Entry, Member, OfferContent, Params, RosterBody, TermBody, When,
    kind,
};
use fauna_collective::id::{KeypairSigner, SeededEntropy, Signer};
use fauna_collective::link::sim::Net;
use fauna_collective::link::{Wire, msg};
use fauna_collective::node::{Input, Node, NodeBuilder, found};
use fauna_collective::record::{MemoryStore, Record};
use fauna_collective::roster::{Admissions, View};
use fauna_collective::seal::{self, Frame, KeyMsg, Keys};
use fauna_collective::{Cid, term};
use proptest::prelude::*;

/// Above the 30-second offer renewal: until the report traffic of a later
/// part runs, a node is heard by its record frames alone.
const SILENCE: u64 = 45_000;

fn signer(i: u8) -> KeypairSigner {
    KeypairSigner::from_secret([i + 1; 32])
}

fn params() -> Params {
    Params {
        silence_ms: SILENCE,
        offer_life_ms: 60_000,
        ..Params::default()
    }
}

fn roster_body(
    nodes: &[fauna_collective::id::NodeId],
    admin: fauna_collective::id::NodeId,
) -> RosterBody {
    let mut members: Vec<Member> = nodes
        .iter()
        .map(|n| Member {
            node: *n,
            label: None,
        })
        .collect();
    members.sort_by_key(|m| m.node);
    RosterBody {
        rev: 1,
        prev: None,
        members,
        admins: vec![admin],
        admission: AdmissionSpec {
            rule: ADMIN_SIGNED.into(),
            arg: Buf::new(),
        },
        params: params(),
        resources: Default::default(),
    }
}

fn budget(coord: u64) -> OfferContent {
    OfferContent {
        amounts: [("cpu_m".to_string(), 1_000)].into_iter().collect(),
        when: When::default(),
        kinds: vec![],
        access: vec![],
        holds: vec![],
        coord,
        asleep: false,
    }
}

/// `n` nodes, node 0 the founder and admin; the roster lists all; each states
/// a budget, node i with `coord` 100 − 10 i.
fn collective(n: u8, seed: &[u8]) -> Net {
    let signers: Vec<KeypairSigner> = (0..n).map(signer).collect();
    let ids: Vec<_> = signers.iter().map(|s| s.node()).collect();
    let first = found(&signers[0], "test", [7; 16], vec![ids[0]], 0).unwrap();
    let nodes: Vec<Node> = (0..n)
        .map(|i| {
            NodeBuilder::new(
                first.clone(),
                Box::new(signer(i)),
                Box::new(SeededEntropy::new(&[seed, &[i]].concat())),
                Box::new(MemoryStore::default()),
            )
            .build(0)
            .unwrap()
        })
        .collect();
    let mut net = Net::new(nodes, 0, seed);
    net.input(0, Input::WriteRoster(roster_body(&ids, ids[0])));
    for i in 0..n {
        net.input(i as usize, Input::Budget(budget(100 - 10 * u64::from(i))));
    }
    net
}

/// As [`collective`], but every node reaches the others only through a
/// carrier that is no member.
fn relayed_collective(n: u8, seed: &[u8]) -> Net {
    let signers: Vec<KeypairSigner> = (0..n).map(signer).collect();
    let ids: Vec<_> = signers.iter().map(|s| s.node()).collect();
    let first = found(&signers[0], "test", [7; 16], vec![ids[0]], 0).unwrap();
    let nodes: Vec<Node> = (0..n)
        .map(|i| {
            NodeBuilder::new(
                first.clone(),
                Box::new(signer(i)),
                Box::new(SeededEntropy::new(&[seed, &[i]].concat())),
                Box::new(MemoryStore::default()),
            )
            .build(0)
            .unwrap()
        })
        .collect();
    let mut net = Net::relayed(nodes, 0, seed);
    net.input(0, Input::WriteRoster(roster_body(&ids, ids[0])));
    for i in 0..n {
        net.input(i as usize, Input::Budget(budget(100 - 10 * u64::from(i))));
    }
    net
}

fn all_converged(net: &Net) -> bool {
    let first = net.nodes[0].record().cids();
    net.nodes.iter().all(|n| n.record().cids() == first)
}

fn current_terms(net: &Net) -> Vec<Option<(u64, fauna_collective::id::NodeId)>> {
    net.nodes
        .iter()
        .map(|n| n.current_term().map(|t| (t.n, t.coordinator)))
        .collect()
}

#[test]
fn a_collective_forms_over_a_clean_link() {
    let mut net = collective(4, b"clean");
    net.run_until(120_000);
    net.settle();
    assert!(all_converged(&net));
    assert!(net.nodes.iter().all(|n| !n.keys().is_empty()));
    let terms = current_terms(&net);
    assert!(terms.iter().all(|t| *t == terms[0]));
    assert_eq!(terms[0].map(|t| t.1), Some(net.nodes[0].id()));
    // Every member's offer is held by every node.
    assert_eq!(net.nodes[3].offers(120_000).len(), 4);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 12, ..ProptestConfig::default() })]

    /// Under loss, delay and reorder the record converges to one set and
    /// every node takes the same term.
    #[test]
    fn the_record_converges_under_a_lossy_reordering_link(
        seed in any::<u64>(),
        loss_ppm in 0u64..300_000,
        delay_hi in 1u64..3_000,
    ) {
        let mut net = collective(4, &seed.to_le_bytes());
        net.loss_ppm = loss_ppm;
        net.delay_ms = (1, delay_hi);
        net.run_until(600_000);
        // Settle with a clean link, so the property is convergence, not luck.
        net.loss_ppm = 0;
        net.run_until(900_000);
        net.settle();
        prop_assert!(all_converged(&net));
        let terms = current_terms(&net);
        prop_assert!(terms[0].is_some());
        prop_assert!(terms.iter().all(|t| *t == terms[0]));
    }

    /// Any order of insertion, with repeats, gives one record and one view.
    #[test]
    fn any_delivery_order_gives_one_record(order in Just(()).prop_perturb(|_, mut rng| {
        let mut v: Vec<usize> = (0..24).map(|i| i % 12).collect();
        for i in (1..v.len()).rev() {
            let j = (rng.next_u32() as usize) % (i + 1);
            v.swap(i, j);
        }
        v
    })) {
        let (first, entries) = fixture_entries();
        let mut a = Record::new(first.clone()).unwrap();
        for e in &entries {
            a.insert(e.clone(), u64::MAX / 2, 0);
        }
        let mut b = Record::new(first).unwrap();
        for i in order {
            b.insert(entries[i].clone(), u64::MAX / 2, 0);
        }
        prop_assert_eq!(a.cids(), b.cids());
        let (va, vb) = (View::derive(&a, &Admissions::default()), View::derive(&b, &Admissions::default()));
        prop_assert_eq!(&va.members, &vb.members);
        prop_assert_eq!(term::current(&a, &va), term::current(&b, &vb));
    }
}

/// Twelve entries whose acceptance depends on each other: two rosters, offers
/// and terms by members the second roster admits, and a domain entry.
fn fixture_entries() -> (Entry, Vec<Entry>) {
    let s: Vec<KeypairSigner> = (0..4).map(signer).collect();
    let ids: Vec<_> = s.iter().map(|x| x.node()).collect();
    let first = found(&s[0], "t", [1; 16], vec![ids[0]], 0).unwrap();
    let c = Some(first.cid);
    let r1 = Entry::sign(&s[0], kind::ROSTER, c, 10, &roster_body(&ids[..2], ids[0])).unwrap();
    let mut b2 = roster_body(&ids, ids[0]);
    b2.rev = 2;
    b2.prev = Some(r1.cid);
    let r2 = Entry::sign(&s[0], kind::ROSTER, c, 20, &b2).unwrap();
    let mut out = vec![r1, r2];
    let mut offers = Vec::new();
    for (i, x) in s.iter().enumerate() {
        let o = Entry::sign(
            x,
            kind::OFFER,
            c,
            30,
            &fauna_collective::entry::OfferBody::full(30, 1_000_000, &budget(50 + i as u64)),
        )
        .unwrap();
        offers.push(o.cid);
        out.push(o);
    }
    for (i, x) in s.iter().enumerate().take(3) {
        let t = Entry::sign(
            x,
            kind::TERM,
            c,
            40,
            &TermBody {
                n: 1 + (i as u64 % 2),
                prev: None,
                coordinator: x.node(),
                cause: "first".into(),
                offer: offers[i],
            },
        )
        .unwrap();
        out.push(t);
    }
    #[derive(serde::Serialize)]
    struct D {
        y: u64,
    }
    out.push(Entry::sign(&s[3], "x.test.d", c, 50, &D { y: 1 }).unwrap());
    out.push(Entry::sign(&s[2], "x.test.d", c, 51, &D { y: 2 }).unwrap());
    out.push(Entry::sign(&s[1], "x.test.d", c, 52, &D { y: 3 }).unwrap());
    assert_eq!(out.len(), 12);
    (first, out)
}

#[test]
fn equal_terms_go_to_the_lower_coordinator_key() {
    let (first, entries) = fixture_entries();
    let mut r = Record::new(first).unwrap();
    for e in entries {
        r.insert(e, u64::MAX / 2, 0);
    }
    let v = View::derive(&r, &Admissions::default());
    let t = term::current(&r, &v).unwrap();
    // Terms 1 (nodes 0 and 2) and 2 (node 1): the highest n stands.
    assert_eq!((t.n, t.coordinator), (2, signer(1).node()));
    let ones: BTreeSet<_> = term::valid_terms(&r, &v)
        .into_iter()
        .filter(|t| t.n == 1)
        .map(|t| t.coordinator)
        .collect();
    assert_eq!(ones.len(), 2);
}

#[test]
fn a_term_dated_outside_its_cited_offer_is_not_valid() {
    // Node 3's own offer lives 10 000 to 20 000; the skew is 2 000.
    let (first, entries) = fixture_entries();
    let c = Some(first.cid);
    let mut r = Record::new(first).unwrap();
    for e in entries {
        r.insert(e, u64::MAX / 2, 0);
    }
    let offer = Entry::sign(
        &signer(3),
        kind::OFFER,
        c,
        10_000,
        &fauna_collective::entry::OfferBody::full(10_000, 20_000, &budget(60)),
    )
    .unwrap();
    r.insert(offer.clone(), u64::MAX / 2, 0);
    let term_at = |at: u64, n: u64| {
        Entry::sign(
            &signer(3),
            kind::TERM,
            c,
            at,
            &TermBody {
                n,
                prev: None,
                coordinator: signer(3).node(),
                cause: "silence".into(),
                offer: offer.cid,
            },
        )
        .unwrap()
    };
    let early = term_at(7_999, 7);
    let first_in = term_at(8_000, 8);
    let last_in = term_at(22_000, 9);
    let late = term_at(22_001, 10);
    for e in [&early, &first_in, &last_in, &late] {
        r.insert(e.clone(), u64::MAX / 2, 0);
    }
    let v = View::derive(&r, &Admissions::default());
    let valid: BTreeSet<Cid> = term::valid_terms(&r, &v)
        .into_iter()
        .map(|t| t.cid)
        .collect();
    assert!(valid.contains(&first_in.cid) && valid.contains(&last_in.cid));
    assert!(
        !valid.contains(&early.cid),
        "set back past the offer's `from`"
    );
    assert!(!valid.contains(&late.cid), "past the offer's `until`");
    assert_eq!(term::current(&r, &v).unwrap().n, 9);
}

#[test]
fn two_partitions_heal_to_the_higher_term_keeping_every_non_plan_entry() {
    let mut net = collective(4, b"partition");
    net.run_until(120_000);
    net.settle();
    assert!(all_converged(&net));
    let before = net.nodes[0].current_term().unwrap();
    assert_eq!(before.coordinator, net.nodes[0].id());

    // Split {0, 2} from {1, 3}: the side without the coordinator raises its
    // own term by silence.
    net.partition(vec![0, 1, 0, 1]);
    #[derive(serde::Serialize)]
    struct D {
        side: u64,
    }
    let d = |side: u64| fauna_cbor::encode_canonical(&D { side }).unwrap();
    net.input(
        2,
        Input::Publish {
            kind: "x.test.side".into(),
            body: d(0),
        },
    );
    net.input(
        3,
        Input::Publish {
            kind: "x.test.side".into(),
            body: d(1),
        },
    );
    net.run_until(400_000);
    let a = net.nodes[0].current_term().unwrap();
    let b = net.nodes[1].current_term().unwrap();
    assert_eq!(a.n, before.n);
    assert!(b.n > before.n, "the far side raised its own term");
    assert_eq!(b.coordinator, net.nodes[1].id());
    let side_a = net.nodes[0].record().cids();
    let side_b = net.nodes[1].record().cids();
    assert_ne!(side_a, side_b);

    net.heal();
    net.run_until(1_000_000);
    net.settle();
    assert!(all_converged(&net));
    let union: BTreeSet<Cid> = side_a.union(&side_b).copied().collect();
    assert!(
        union.is_subset(&net.nodes[0].record().cids()),
        "every entry of both sides is kept"
    );
    let terms = current_terms(&net);
    assert!(terms.iter().all(|t| *t == terms[0]));
    assert!(terms[0].unwrap().0 >= b.n, "the higher term stands");
}

#[test]
fn a_non_member_relay_learns_nothing_but_sizes() {
    // Every node reaches the others only through a carrier that is no
    // member; over the run the roster changes, so the epoch does.
    let mut net = relayed_collective(3, b"relay");
    let marker = b"MARKER-relay-must-not-read-this";
    #[derive(serde::Serialize)]
    struct D {
        secret: Buf,
    }
    net.run_until(60_000);
    net.settle();
    assert!(all_converged(&net), "a relayed collective forms");
    let epoch_before = net.nodes[1].keys().newest().unwrap().n;
    net.input(
        1,
        Input::Publish {
            kind: "x.test.secret".into(),
            body: fauna_cbor::encode_canonical(&D {
                secret: Buf::from(&marker[..]),
            })
            .unwrap(),
        },
    );
    let ids: Vec<_> = net.nodes.iter().map(|n| n.id()).collect();
    let mut b2 = roster_body(&ids, ids[0]);
    b2.rev = 2;
    b2.prev = Some(net.nodes[0].view().roster().unwrap().cid);
    b2.members[0].label = Some("renamed".into());
    net.input(0, Input::WriteRoster(b2));
    net.run_until(200_000);
    net.settle();
    assert!(all_converged(&net));
    for n in &net.nodes {
        assert!(
            n.keys().newest().unwrap().n > epoch_before,
            "the epoch changed"
        );
    }
    for i in 0..3 {
        assert!(!net.listened(i).is_empty(), "each node listed its tags");
    }

    let outsider = signer(9);
    let contains = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).any(|w| w == needle);
    let mut tagged = 0;
    for bytes in &net.observed {
        assert!(!contains(bytes, marker), "content is sealed");
        for id in &ids {
            assert!(!contains(bytes, &id.0), "no member's key is ever carried");
        }
        let w = Wire::decode(bytes).unwrap();
        assert!(
            msg::UNSEALED.contains(&w.kind.as_str()),
            "only the three outer shapes are seen"
        );
        match w.kind.as_str() {
            msg::FRAME => {
                let f: Frame = w.body().unwrap();
                assert_eq!(
                    (f.ct.len() - 16) % seal::PAD,
                    0,
                    "lengths are rounded to 64"
                );
                assert!(
                    seal::open(&f, &Keys::default()).is_err(),
                    "no key, no content"
                );
                tagged += usize::from(f.to.is_some());
            }
            msg::KEY => {
                let k: KeyMsg = w.body().unwrap();
                assert!(
                    seal::open_key_msg(&outsider, &k).is_err(),
                    "a key opens for members only"
                );
            }
            _ => {}
        }
    }
    assert!(tagged > 0, "frames for one node travelled tagged");
}

#[test]
fn each_node_listens_for_its_own_tags_only() {
    let mut net = relayed_collective(3, b"drop");
    net.run_until(60_000);
    net.settle();
    let before = net.nodes[2].record().cids();
    let k = net.nodes[0].keys().newest().unwrap().clone();
    assert_ne!(k.tag(&net.nodes[1].id()), k.tag(&net.nodes[2].id()));
    assert!(!net.listened(2).contains(&k.tag(&net.nodes[1].id())));
    assert!(net.listened(2).contains(&k.tag(&net.nodes[2].id())));
    assert_eq!(net.nodes[2].record().cids(), before);
}
