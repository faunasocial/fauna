//! The record: the collective's grow-only set of signed entries, its
//! fingerprints and its catch-up (`docs/goal/architecture/collective.md`
//! § The build design → *The spread of the record*).
//!
//! Merge is set union by content address, so any order and any repetition of
//! delivery converge. An entry is ACCEPTED into the set once its envelope
//! verifies, it names this collective, and its author is KNOWN — listed by the
//! first entry or by any valid roster held. Knowing only grows as rosters
//! arrive, so acceptance is the same whatever the order; an entry whose author
//! is not known yet waits in a bounded pending set. Who may write which kind,
//! and whose entries still stand after a removal, are judged by the views
//! derived from the set ([`crate::roster::View`]), never by refusing entries
//! the set already holds — so every node's set converges on the same one.

use std::collections::{BTreeMap, BTreeSet};

use fauna_cbor::Cid;
use serde::{Deserialize, Serialize};

use crate::entry::{Body, Carried, CollectiveBody, Entry, RosterBody, kind};
use crate::id::NodeId;

/// The most entries held while their author is not yet known.
pub const MAX_PENDING: usize = 4096;
/// The most entries set aside for a future `at`.
pub const MAX_ASIDE: usize = 4096;

/// A fingerprint of a set of entries: the count and the exclusive-or of the
/// entries' 32-byte digests (`Cid::digest()`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Fingerprint {
    pub n: u64,
    #[serde(with = "crate::bytes::array")]
    pub x: [u8; 32],
}

impl Fingerprint {
    pub fn add(&mut self, cid: &Cid) {
        self.n = self.n.saturating_add(1);
        for (a, b) in self.x.iter_mut().zip(cid.digest()) {
            *a ^= b;
        }
    }
}

/// What became of an entry handed to [`Record::insert`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inserted {
    /// Accepted; with every pending entry it let in, in acceptance order.
    New(Vec<Cid>),
    /// Already held.
    Held,
    /// Its author is not known yet.
    Pending,
    /// Dated more than the skew ahead; held aside until its time.
    Aside,
    /// Of another collective.
    Foreign,
}

/// The host's durable store of the record. The node calls it; the crate
/// opens no file.
pub trait RecordStore {
    fn load(&mut self) -> Result<Vec<Carried>, StoreError>;
    fn put(&mut self, entry: &Carried) -> Result<(), StoreError>;
}

#[derive(Debug, thiserror::Error, PartialEq, Eq, Clone)]
#[error("record store failed: {0}")]
pub struct StoreError(pub String);

/// An in-memory [`RecordStore`].
#[derive(Default, Clone, Debug)]
pub struct MemoryStore {
    pub entries: Vec<Carried>,
}

impl RecordStore for MemoryStore {
    fn load(&mut self) -> Result<Vec<Carried>, StoreError> {
        Ok(self.entries.clone())
    }
    fn put(&mut self, entry: &Carried) -> Result<(), StoreError> {
        self.entries.push(entry.clone());
        Ok(())
    }
}

/// The grow-only set.
#[derive(Clone, Debug)]
pub struct Record {
    collective: Cid,
    first: CollectiveBody,
    entries: BTreeMap<Cid, Entry>,
    by_author_day: BTreeMap<(NodeId, u64), BTreeSet<Cid>>,
    known: BTreeSet<NodeId>,
    pending: BTreeMap<Cid, Entry>,
    aside: BTreeMap<Cid, Entry>,
}

impl Record {
    /// A record holding the collective's first entry. `None` when `first` is
    /// not a `collective` entry.
    pub fn new(first: Entry) -> Option<Record> {
        let Body::Collective(body) = &first.body else {
            return None;
        };
        let mut r = Record {
            collective: first.cid,
            first: body.clone(),
            entries: BTreeMap::new(),
            by_author_day: BTreeMap::new(),
            known: body.admins.iter().copied().collect(),
            pending: BTreeMap::new(),
            aside: BTreeMap::new(),
        };
        r.put(first);
        Some(r)
    }

    pub fn collective(&self) -> Cid {
        self.collective
    }

    pub fn first(&self) -> &CollectiveBody {
        &self.first
    }

    pub fn get(&self, cid: &Cid) -> Option<&Entry> {
        self.entries.get(cid)
    }

    pub fn contains(&self, cid: &Cid) -> bool {
        self.entries.contains_key(cid)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    /// Every held entry of `kind`, in address order.
    pub fn of_kind<'a>(&'a self, k: &'a str) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries.values().filter(move |e| e.kind == k)
    }

    /// Whether `node` is listed by the first entry or a valid roster held.
    pub fn is_known(&self, node: &NodeId) -> bool {
        self.known.contains(node)
    }

    /// The addresses of every held entry: the record's identity for tests.
    pub fn cids(&self) -> BTreeSet<Cid> {
        self.entries.keys().copied().collect()
    }

    /// Insert a verified entry. `now` and `skew_ms` set aside one dated
    /// more than the skew ahead of the receiver's clock.
    pub fn insert(&mut self, e: Entry, now: u64, skew_ms: u64) -> Inserted {
        if self.entries.contains_key(&e.cid) {
            return Inserted::Held;
        }
        if e.collective != Some(self.collective) {
            return Inserted::Foreign;
        }
        if e.at > now.saturating_add(skew_ms) {
            if self.aside.len() < MAX_ASIDE {
                self.aside.insert(e.cid, e);
            }
            return Inserted::Aside;
        }
        if !self.known.contains(&e.author) {
            if self.pending.len() < MAX_PENDING {
                self.pending.insert(e.cid, e);
            }
            return Inserted::Pending;
        }
        let mut new = vec![e.cid];
        let roster = e.kind == kind::ROSTER;
        self.put(e);
        if roster {
            new.extend(self.relearn());
        }
        Inserted::New(new)
    }

    /// Entries set aside whose time has come, accepted now.
    pub fn release_aside(&mut self, now: u64, skew_ms: u64) -> Vec<Cid> {
        let due: Vec<Cid> = self
            .aside
            .values()
            .filter(|e| e.at <= now.saturating_add(skew_ms))
            .map(|e| e.cid)
            .collect();
        let mut out = Vec::new();
        for cid in due {
            if let Some(e) = self.aside.remove(&cid)
                && let Inserted::New(v) = self.insert(e, now, skew_ms)
            {
                out.extend(v);
            }
        }
        out
    }

    fn put(&mut self, e: Entry) {
        self.by_author_day
            .entry((e.author, e.day()))
            .or_default()
            .insert(e.cid);
        self.pending.remove(&e.cid);
        self.entries.insert(e.cid, e);
    }

    /// Recompute the known set from the valid rosters and let in every
    /// pending entry whose author it now names, until nothing changes.
    fn relearn(&mut self) -> Vec<Cid> {
        let mut out = Vec::new();
        loop {
            let mut known: BTreeSet<NodeId> = self.first.admins.iter().copied().collect();
            for (_, _, body) in self.valid_rosters().values() {
                known.extend(body.admins.iter().copied());
                known.extend(body.members.iter().map(|m| m.node));
            }
            self.known = known;
            let ready: Vec<Cid> = self
                .pending
                .values()
                .filter(|e| self.known.contains(&e.author))
                .map(|e| e.cid)
                .collect();
            if ready.is_empty() {
                return out;
            }
            for cid in ready {
                if let Some(e) = self.pending.remove(&cid) {
                    out.push(e.cid);
                    self.put(e);
                }
            }
        }
    }

    /// The valid rosters, by address: a roster with no `prev` signed by an
    /// admin of the first entry, or one whose `prev` is valid, has a lower
    /// `rev`, and lists its author as an admin.
    pub fn valid_rosters(&self) -> BTreeMap<Cid, (u64, NodeId, RosterBody)> {
        let all: BTreeMap<Cid, (&Entry, &RosterBody)> = self
            .of_kind(kind::ROSTER)
            .filter_map(|e| match &e.body {
                Body::Roster(b) => Some((e.cid, (e, b))),
                _ => None,
            })
            .collect();
        let mut valid: BTreeMap<Cid, (u64, NodeId, RosterBody)> = BTreeMap::new();
        loop {
            let mut grew = false;
            for (cid, (e, b)) in &all {
                if valid.contains_key(cid) {
                    continue;
                }
                let ok = match &b.prev {
                    None => self.first.admins.contains(&e.author),
                    Some(p) => valid
                        .get(p)
                        .is_some_and(|(_, _, pb)| pb.rev < b.rev && pb.admins.contains(&e.author)),
                };
                if ok {
                    valid.insert(*cid, (e.at, e.author, (*b).clone()));
                    grew = true;
                }
            }
            if !grew {
                return valid;
            }
        }
    }

    // ---- the spread set and its fingerprints ----

    /// Whether `e` is in the spread set of present day `d`: a pinned kind,
    /// or a day from `d - spread_days + 1` to `d`.
    pub fn in_spread(e: &Entry, d: u64, spread_days: u64) -> bool {
        let day = e.day();
        e.is_pinned() || (day <= d && day.saturating_add(spread_days) > d)
    }

    /// The fingerprint of the spread set of day `d`, whole and per author.
    pub fn fingerprint(
        &self,
        d: u64,
        spread_days: u64,
    ) -> (Fingerprint, BTreeMap<NodeId, Fingerprint>) {
        let mut all = Fingerprint::default();
        let mut by = BTreeMap::<NodeId, Fingerprint>::new();
        for e in self
            .entries
            .values()
            .filter(|e| Self::in_spread(e, d, spread_days))
        {
            all.add(&e.cid);
            by.entry(e.author).or_default().add(&e.cid);
        }
        (all, by)
    }

    /// Per-day fingerprints of `author`, for every day that holds an entry
    /// of the spread set of `d`; each covers the WHOLE day, so the two sides
    /// of a `have` compare one set whatever their clocks.
    pub fn day_fingerprints(
        &self,
        author: &NodeId,
        d: u64,
        spread_days: u64,
    ) -> BTreeMap<u64, Fingerprint> {
        let mut out = BTreeMap::<u64, Fingerprint>::new();
        for ((_, day), cids) in self.by_author_day.range((*author, 0)..=(*author, u64::MAX)) {
            if cids
                .iter()
                .any(|c| Self::in_spread(&self.entries[c], d, spread_days))
            {
                out.insert(*day, self.day_fingerprint(author, *day));
            }
        }
        out
    }

    /// The fingerprint of every held entry of `author` on `day`.
    pub fn day_fingerprint(&self, author: &NodeId, day: u64) -> Fingerprint {
        let mut f = Fingerprint::default();
        for c in self
            .by_author_day
            .get(&(*author, day))
            .into_iter()
            .flatten()
        {
            f.add(c);
        }
        f
    }

    /// Every held address of `author` on `day`, older days included.
    pub fn cids_of(&self, author: &NodeId, day: u64) -> Vec<Cid> {
        self.by_author_day
            .get(&(*author, day))
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// The addresses of the spread set of `d`, in address order — what a
    /// node offers unasked.
    pub fn spread_cids(&self, d: u64, spread_days: u64) -> Vec<Cid> {
        self.entries
            .values()
            .filter(|e| Self::in_spread(e, d, spread_days))
            .map(|e| e.cid)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::Buf;
    use crate::entry::{AdmissionSpec, Member, Params, kind};
    use crate::id::{KeypairSigner, Signer};

    fn first(admin: &KeypairSigner) -> Entry {
        Entry::sign(
            admin,
            kind::COLLECTIVE,
            None,
            0,
            &CollectiveBody {
                name: "t".into(),
                nonce: [0; 16],
                admins: vec![admin.node()],
            },
        )
        .unwrap()
    }

    fn roster(admin: &KeypairSigner, c: Cid, rev: u64, prev: Option<Cid>, m: &[NodeId]) -> Entry {
        let mut members: Vec<Member> = m
            .iter()
            .map(|n| Member {
                node: *n,
                label: None,
            })
            .collect();
        members.sort_by_key(|x| x.node);
        Entry::sign(
            admin,
            kind::ROSTER,
            Some(c),
            rev,
            &RosterBody {
                rev,
                prev,
                members,
                admins: vec![admin.node()],
                admission: AdmissionSpec {
                    rule: "admin-signed".into(),
                    arg: Buf::new(),
                },
                params: Params::default(),
                resources: Default::default(),
            },
        )
        .unwrap()
    }

    #[test]
    fn an_unknown_authors_entry_waits_until_a_roster_names_it() {
        let a = KeypairSigner::from_secret([1; 32]);
        let b = KeypairSigner::from_secret([2; 32]);
        let f = first(&a);
        let mut r = Record::new(f.clone()).unwrap();
        #[derive(serde::Serialize)]
        struct X {
            y: u64,
        }
        let by_b = Entry::sign(&b, "x.t.n", Some(f.cid), 5, &X { y: 1 }).unwrap();
        assert_eq!(r.insert(by_b.clone(), 10, 0), Inserted::Pending);
        let ro = roster(&a, f.cid, 1, None, &[a.node(), b.node()]);
        assert_eq!(
            r.insert(ro.clone(), 10, 0),
            Inserted::New(vec![ro.cid, by_b.cid])
        );
        assert!(r.contains(&by_b.cid));
        assert_eq!(r.insert(by_b, 10, 0), Inserted::Held);
    }

    #[test]
    fn a_future_entry_is_set_aside_until_its_time() {
        let a = KeypairSigner::from_secret([1; 32]);
        let f = first(&a);
        let mut r = Record::new(f.clone()).unwrap();
        let ro = roster(&a, f.cid, 50, None, &[a.node()]);
        assert_eq!(r.insert(ro.clone(), 10, 2), Inserted::Aside);
        assert!(r.release_aside(20, 2).is_empty());
        assert_eq!(r.release_aside(48, 2), vec![ro.cid]);
    }

    #[test]
    fn a_roster_not_chained_to_an_admin_is_held_but_not_valid() {
        let a = KeypairSigner::from_secret([1; 32]);
        let b = KeypairSigner::from_secret([2; 32]);
        let f = first(&a);
        let mut r = Record::new(f.clone()).unwrap();
        let r1 = roster(&a, f.cid, 1, None, &[a.node(), b.node()]);
        r.insert(r1.clone(), 10, 0);
        // b is a member, not an admin: its roster is held and not valid.
        let rb = roster(&b, f.cid, 2, Some(r1.cid), &[b.node()]);
        assert!(matches!(r.insert(rb.clone(), 10, 0), Inserted::New(_)));
        let v = r.valid_rosters();
        assert!(v.contains_key(&r1.cid) && !v.contains_key(&rb.cid));
    }

    #[test]
    fn fingerprints_cover_pinned_kinds_and_recent_days_only() {
        let a = KeypairSigner::from_secret([1; 32]);
        let f = first(&a);
        let mut r = Record::new(f.clone()).unwrap();
        #[derive(serde::Serialize)]
        struct X {
            y: u64,
        }
        let day = crate::entry::DAY_MS;
        let old = Entry::sign(&a, "x.t.n", Some(f.cid), day, &X { y: 1 }).unwrap();
        let new = Entry::sign(&a, "x.t.n", Some(f.cid), 20 * day, &X { y: 2 }).unwrap();
        r.insert(old.clone(), 30 * day, 0);
        r.insert(new.clone(), 30 * day, 0);
        let (all, by) = r.fingerprint(20, 7);
        assert_eq!(all.n, 2); // the first entry (pinned) and `new`
        assert_eq!(by[&a.node()].n, 2);
        assert_eq!(r.cids_of(&a.node(), 1), vec![old.cid]);
        assert_eq!(r.day_fingerprints(&a.node(), 20, 7).len(), 2);
    }
}
