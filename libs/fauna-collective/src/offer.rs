//! The offer entry's chain of renewals and its liveness
//! (`docs/goal/architecture/collective.md` § The build design → *The offer
//! and the door*). The door — the worker's own check before and while a unit
//! runs — is built with the worker.
//!
//! A renewal names the offer it repeats in `same` and carries only a new life;
//! an offer with different contents starts a new chain. A plan cites the
//! chain's first offer. A node's STANDING offer is its offer with the latest
//! `from` not after now; it is LIVE while now is before its `until`.

use std::collections::BTreeMap;

use fauna_cbor::Cid;

use crate::entry::{Body, OfferBody, OfferContent, kind};
use crate::id::NodeId;
use crate::record::Record;
use crate::roster::View;

/// What a host states in `Input::Budget`: the content of its next offer.
pub type OfferSpec = OfferContent;

/// A node's standing offer, resolved to its chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The node.
    pub node: NodeId,
    /// This entry: the newest offer or renewal.
    pub cid: Cid,
    /// The chain's first offer: what a plan cites.
    pub chain: Cid,
    pub from: u64,
    pub until: u64,
    pub content: OfferContent,
}

impl Offer {
    pub fn live(&self, now: u64) -> bool {
        self.from <= now && now < self.until
    }

    /// In the succession order: live, `coord` above 0, not asleep.
    pub fn coordinates(&self, now: u64) -> bool {
        self.live(now) && self.content.coord > 0 && !self.content.asleep
    }
}

/// The chain's first offer and its content, following `same` through
/// renewals by the same author. `None` when a link of the chain is not held,
/// crosses authors or loops.
pub fn resolve(record: &Record, cid: &Cid) -> Option<(Cid, OfferContent)> {
    let mut at = *cid;
    let author = record.get(cid)?.author;
    for _ in 0..4096 {
        let e = record.get(&at)?;
        if e.author != author {
            return None;
        }
        let Body::Offer(b) = &e.body else {
            return None;
        };
        match b.same {
            None => return Some((at, b.content()?)),
            Some(s) => at = s,
        }
    }
    None
}

fn offer_body(record: &Record, cid: &Cid) -> Option<OfferBody> {
    match &record.get(cid)?.body {
        Body::Offer(b) => Some(b.clone()),
        _ => None,
    }
}

/// `node`'s standing offer at `now`: its resolvable offer with the latest
/// `from` not after `now` (on a tie the lower address). Live or not.
pub fn standing_of(record: &Record, node: &NodeId, now: u64) -> Option<Offer> {
    let mut best: Option<(u64, Cid)> = None;
    for e in record.of_kind(kind::OFFER).filter(|e| e.author == *node) {
        let Body::Offer(b) = &e.body else { continue };
        if b.from > now {
            continue;
        }
        let better = match best {
            None => true,
            Some((f, c)) => b.from > f || (b.from == f && e.cid < c),
        };
        if better && resolve(record, &e.cid).is_some() {
            best = Some((b.from, e.cid));
        }
    }
    let (_, cid) = best?;
    let (chain, content) = resolve(record, &cid)?;
    let b = offer_body(record, &cid)?;
    Some(Offer {
        node: *node,
        cid,
        chain,
        from: b.from,
        until: b.until,
        content,
    })
}

/// Every member's standing offer at `now`, the author's entry standing.
pub fn standing(record: &Record, view: &View, now: u64) -> BTreeMap<NodeId, Offer> {
    view.members
        .iter()
        .filter_map(|n| standing_of(record, n, now).map(|o| (*n, o)))
        .filter(|(n, o)| record.get(&o.cid).is_some_and(|e| view.stands(n, e.at)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::{CollectiveBody, Entry, When};
    use crate::id::{KeypairSigner, Signer};
    use crate::roster::Admissions;

    fn content(coord: u64) -> OfferContent {
        OfferContent {
            amounts: [("cpu_m".to_string(), 2_000)].into_iter().collect(),
            when: When::default(),
            kinds: vec![],
            access: vec![],
            holds: vec![],
            coord,
            asleep: false,
        }
    }

    #[test]
    fn a_renewal_resolves_to_its_chains_first_offer_and_a_change_starts_a_chain() {
        let a = KeypairSigner::from_secret([1; 32]);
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
        let c = f.cid;
        let mut r = Record::new(f).unwrap();
        let o1 = Entry::sign(
            &a,
            kind::OFFER,
            Some(c),
            10,
            &OfferBody::full(10, 20, &content(5)),
        )
        .unwrap();
        let o2 = Entry::sign(
            &a,
            kind::OFFER,
            Some(c),
            15,
            &OfferBody::renewal(15, 25, o1.cid),
        )
        .unwrap();
        let o3 = Entry::sign(
            &a,
            kind::OFFER,
            Some(c),
            20,
            &OfferBody::renewal(20, 30, o2.cid),
        )
        .unwrap();
        for e in [o1.clone(), o2.clone(), o3.clone()] {
            r.insert(e, 100, 0);
        }
        let view = View::derive(&r, &Admissions::default());
        let s = &standing(&r, &view, 22)[&a.node()];
        assert_eq!((s.cid, s.chain, s.until), (o3.cid, o1.cid, 30));
        assert!(s.coordinates(22) && !s.live(30));

        let o4 = Entry::sign(
            &a,
            kind::OFFER,
            Some(c),
            24,
            &OfferBody::full(24, 40, &content(0)),
        )
        .unwrap();
        r.insert(o4.clone(), 100, 0);
        let s = standing_of(&r, &a.node(), 25).unwrap();
        assert_eq!(s.chain, o4.cid);
        assert!(!s.coordinates(25));
    }
}
