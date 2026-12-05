//! The node: `Node::handle(input, now) -> Vec<Output>`
//! (`docs/goal/architecture/collective.md` § The build design → *The crate*).
//!
//! This first part runs the record and its spread, the seal and its keys, the
//! offer and its renewal, and the term. The worker, the planner, the
//! verifier's plan checks, settlement and the measurer join it in later parts;
//! their inputs and outputs are added to [`Input`] and [`Output`] with them.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use fauna_cbor::Cid;
use serde::Serialize;

use crate::entry::{
    Body, CollectiveBody, DAY_MS, DOMAIN_PREFIX, Entry, EntryError, OfferBody, RosterBody,
    StandingBody, TermBody, admin_only_at_receipt, kind,
};
use crate::id::{Entropy, NodeId, Signer};
use crate::link::{
    ByAuthor, ByDay, Dest, Entries, Have, Hello, LinkId, MAX_ENTRIES_BYTES, Reach, Speed, Want,
    Wire, msg,
};
use crate::offer::{self, Offer, OfferSpec};
use crate::record::{Inserted, Record, RecordStore};
use crate::roster::{Admission, Admissions, View};
use crate::seal::{self, EpochKey, Frame, KeyMsg, KeyWant, Keys, ROTATE_AFTER_FRAMES, Tag};
use crate::term::{self, Against, Hearing, Situation, Term};

/// How often a node says `hello` to one peer, in key order.
pub const HELLO_EVERY_MS: u64 = 30_000;
/// How many refused addresses a node keeps, newest first, in memory only.
pub const REFUSED_KEPT: usize = 256;

/// What a host hands the node.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Input {
    /// A message off a link.
    Frame {
        link: LinkId,
        bytes: Vec<u8>,
    },
    /// Time passed; the node does what is due.
    Tick,
    LinkUp {
        link: LinkId,
        reach: Reach,
    },
    LinkDown {
        link: LinkId,
    },
    /// The host's budget: the content of the node's next offer.
    Budget(OfferSpec),
    /// A domain's own entry (`x.<domain>.<name>`); `body` is the canonical
    /// DAG-CBOR of a map.
    Publish {
        kind: String,
        body: Vec<u8>,
    },
    /// An admin's next roster.
    WriteRoster(RosterBody),
    /// An admin's next standing entry.
    WriteStanding(StandingBody),
}

/// What the node asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Output {
    Send {
        link: LinkId,
        to: Dest,
        speed: Speed,
        frame: Vec<u8>,
    },
    /// The tags this node listens for on a relayed link to the collective:
    /// its own address tag under each epoch key it holds, newest first.
    Listen {
        link: LinkId,
        tags: Vec<Tag>,
    },
    /// Call `handle(Input::Tick, ..)` again at this time.
    WakeAt(u64),
    Event(Event),
}

/// What a host shows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The current term changed.
    Term { n: u64, coordinator: NodeId },
    /// A new epoch key was taken.
    Epoch { n: u64 },
    /// A domain's entry was accepted.
    Domain { kind: String, cid: Cid },
    /// The record store failed; the entry is held in memory.
    StoreFailed(String),
    /// An input was refused.
    Refused(String),
}

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("the first entry is not a collective entry")]
    NotFirst,
    #[error("the record store failed: {0}")]
    Store(String),
}

/// A new collective's first entry.
pub fn found(
    signer: &dyn Signer,
    name: &str,
    nonce: [u8; 16],
    mut admins: Vec<NodeId>,
    at: u64,
) -> Result<Entry, EntryError> {
    admins.sort();
    admins.dedup();
    Entry::sign(
        signer,
        kind::COLLECTIVE,
        None,
        at,
        &CollectiveBody {
            name: name.into(),
            nonce,
            admins,
        },
    )
}

/// The host's registration surface.
pub struct NodeBuilder {
    first: Entry,
    signer: Box<dyn Signer>,
    entropy: Box<dyn Entropy>,
    store: Box<dyn RecordStore>,
    admissions: Admissions,
    links: BTreeMap<LinkId, Reach>,
}

impl NodeBuilder {
    pub fn new(
        first: Entry,
        signer: Box<dyn Signer>,
        entropy: Box<dyn Entropy>,
        store: Box<dyn RecordStore>,
    ) -> Self {
        NodeBuilder {
            first,
            signer,
            entropy,
            store,
            admissions: Admissions::default(),
            links: BTreeMap::new(),
        }
    }

    pub fn admission(mut self, a: Box<dyn Admission>) -> Self {
        self.admissions.register(a);
        self
    }

    pub fn link(mut self, id: LinkId, reach: Reach) -> Self {
        self.links.insert(id, reach);
        self
    }

    /// Build the node, loading the record from the store. `now` starts its
    /// clock of hearing.
    pub fn build(mut self, now: u64) -> Result<Node, BuildError> {
        let mut record = Record::new(self.first.clone()).ok_or(BuildError::NotFirst)?;
        let loaded = self.store.load().map_err(|e| BuildError::Store(e.0))?;
        let had_first = loaded
            .iter()
            .any(|c| Cid::of_dag_cbor(&c.bytes) == self.first.cid);
        for c in loaded {
            if let Ok(e) = Entry::from_carried(&c) {
                record.insert(e, u64::MAX / 2, 0);
            }
        }
        if !had_first {
            let _ = self.store.put(&self.first.carried());
        }
        let view = View::derive(&record, &self.admissions);
        let mut node = Node {
            me: self.signer.node(),
            signer: self.signer,
            entropy: self.entropy,
            store: self.store,
            admissions: self.admissions,
            record,
            view,
            hearing: Hearing::new(now),
            keys: Keys::default(),
            links: self.links,
            budget: None,
            against: None,
            next_hello: now,
            hello_cursor: None,
            answered_want: BTreeMap::new(),
            asked_key: BTreeMap::new(),
            asked_admin: BTreeMap::new(),
            frames_under_key: 0,
            spent_heard: false,
            refused: VecDeque::new(),
            listening: BTreeMap::new(),
            term_seen: None,
            out: Vec::new(),
        };
        node.term_seen = node.current_term().map(|t| t.cid);
        Ok(node)
    }
}

/// One running instance of the component.
pub struct Node {
    me: NodeId,
    signer: Box<dyn Signer>,
    entropy: Box<dyn Entropy>,
    store: Box<dyn RecordStore>,
    admissions: Admissions,
    record: Record,
    view: View,
    hearing: Hearing,
    keys: Keys,
    links: BTreeMap<LinkId, Reach>,
    budget: Option<OfferSpec>,
    against: Option<Against>,
    next_hello: u64,
    hello_cursor: Option<NodeId>,
    answered_want: BTreeMap<NodeId, u64>,
    asked_key: BTreeMap<LinkId, u64>,
    asked_admin: BTreeMap<NodeId, u64>,
    /// Frames this node sealed under its newest key.
    frames_under_key: u64,
    /// A member's `hello` said it spent the newest key.
    spent_heard: bool,
    /// The addresses of `cost` and `interaction` entries refused at receipt,
    /// newest last; never stored or spread.
    refused: VecDeque<Cid>,
    /// The tags last told the host for each relayed link to the collective.
    listening: BTreeMap<LinkId, Vec<Tag>>,
    term_seen: Option<Cid>,
    out: Vec<Output>,
}

impl Node {
    pub fn id(&self) -> NodeId {
        self.me
    }

    pub fn record(&self) -> &Record {
        &self.record
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// Whether `cid` is the address of a `cost` or `interaction` entry this
    /// node refused at receipt.
    pub fn refused(&self, cid: &Cid) -> bool {
        self.refused.contains(cid)
    }

    pub fn collective(&self) -> Cid {
        self.record.collective()
    }

    /// The current term, by the acceptance rule.
    pub fn current_term(&self) -> Option<Term> {
        term::current(&self.record, &self.view)
    }

    /// Every member's standing offer at `now`.
    pub fn offers(&self, now: u64) -> BTreeMap<NodeId, Offer> {
        offer::standing(&self.record, &self.view, now)
    }

    /// Set the objection or challenge in force against the current
    /// coordinator; the plan checks of a later part feed it.
    pub fn set_against(&mut self, a: Option<Against>) {
        self.against = a;
    }

    pub fn handle(&mut self, input: Input, now: u64) -> Vec<Output> {
        match input {
            Input::Frame { link, bytes } => self.on_frame(link, &bytes, now),
            Input::Tick => {}
            Input::LinkUp { link, reach } => {
                self.links.insert(link, reach);
                self.contact(link, now);
            }
            Input::LinkDown { link } => {
                self.links.remove(&link);
                self.listening.remove(&link);
            }
            Input::Budget(spec) => {
                self.budget = Some(spec);
                self.write_offer(now, true);
            }
            Input::Publish { kind, body } => self.publish(&kind, &body, now),
            Input::WriteRoster(b) => self.write_admin(kind::ROSTER, &b, now),
            Input::WriteStanding(b) => self.write_admin(kind::STANDING, &b, now),
        }
        self.due(now);
        std::mem::take(&mut self.out)
    }

    // ---- what is due at every call ----

    fn due(&mut self, now: u64) {
        let skew = self.view.params.skew_ms;
        let released = self.record.release_aside(now, skew);
        if !released.is_empty() {
            self.accepted(released, now);
        }
        self.renew_offer(now);
        self.epoch_duty(now);
        self.listen_duty();
        self.term_duty(now);
        if now >= self.next_hello {
            self.periodic_hello(now);
            self.next_hello = now.saturating_add(HELLO_EVERY_MS);
        }
        let silence = self.view.params.silence_ms;
        let renew = self.my_offer(now).map(|o| o.from + (o.until - o.from) / 2);
        let wake = [
            Some(self.next_hello),
            Some(now.saturating_add(silence / 4).max(now + 1)),
            renew,
        ]
        .into_iter()
        .flatten()
        .filter(|t| *t > now)
        .min()
        .unwrap_or(now + 1);
        self.out.push(Output::WakeAt(wake));
    }

    // ---- entries ----

    fn insert(&mut self, e: Entry, now: u64) {
        // A `cost` or `interaction` entry is accepted only from an admin and
        // refused at receipt from anyone else: neither kept nor spread.
        if admin_only_at_receipt(&e.kind) && !self.view.admin_stands(&e.author, e.at) {
            self.refuse(e.cid);
            return;
        }
        let skew = self.view.params.skew_ms;
        if let Inserted::New(cids) = self.record.insert(e, now, skew) {
            self.accepted(cids, now);
        }
    }

    fn refuse(&mut self, cid: Cid) {
        if self.refused.contains(&cid) {
            return;
        }
        self.refused.push_back(cid);
        while self.refused.len() > REFUSED_KEPT {
            self.refused.pop_front();
        }
    }

    /// A carried entry that does not decode: keep its address when it is a
    /// `cost` or `interaction` entry, which is refused at receipt.
    fn refuse_malformed(&mut self, c: &crate::entry::Carried) {
        #[derive(serde::Deserialize)]
        struct KindOnly {
            kind: String,
        }
        if let Ok(k) = fauna_cbor::decode_strict::<KindOnly>(&c.bytes)
            && admin_only_at_receipt(&k.kind)
        {
            self.refuse(Cid::of_dag_cbor(&c.bytes));
        }
    }

    /// Persist, re-derive the view, forward once, and tell the host.
    fn accepted(&mut self, cids: Vec<Cid>, now: u64) {
        for c in &cids {
            let e = self.record.get(c).expect("accepted").clone();
            if let Err(err) = self.store.put(&e.carried()) {
                self.out.push(Output::Event(Event::StoreFailed(err.0)));
            }
            if e.kind.starts_with(DOMAIN_PREFIX) {
                self.out.push(Output::Event(Event::Domain {
                    kind: e.kind.clone(),
                    cid: e.cid,
                }));
            }
        }
        self.view = View::derive(&self.record, &self.admissions);
        let carried = cids
            .iter()
            .filter_map(|c| self.record.get(c))
            .map(|e| e.carried())
            .collect();
        self.broadcast_entries(carried, now);
        let cur = self.current_term();
        if cur.as_ref().map(|t| t.cid) != self.term_seen {
            self.term_seen = cur.as_ref().map(|t| t.cid);
            if let Some(t) = cur {
                self.out.push(Output::Event(Event::Term {
                    n: t.n,
                    coordinator: t.coordinator,
                }));
            }
        }
    }

    fn sign_and_insert<B: Serialize>(&mut self, k: &str, body: &B, now: u64) -> Option<Cid> {
        match Entry::sign(&*self.signer, k, Some(self.collective()), now, body) {
            Ok(e) => {
                let cid = e.cid;
                self.insert(e, now);
                Some(cid)
            }
            Err(err) => {
                self.out
                    .push(Output::Event(Event::Refused(err.to_string())));
                None
            }
        }
    }

    fn publish(&mut self, k: &str, body: &[u8], now: u64) {
        if admin_only_at_receipt(k) {
            if !self.view.is_admin(&self.me) {
                self.out.push(Output::Event(Event::Refused(format!(
                    "only an admin publishes `{k}`"
                ))));
                return;
            }
        } else if !k.starts_with(DOMAIN_PREFIX) {
            self.out.push(Output::Event(Event::Refused(format!(
                "`{k}` is not a domain kind"
            ))));
            return;
        }
        match fauna_cbor::decode_strict::<fauna_cbor::Value>(body) {
            Ok(v @ fauna_cbor::Value::Map(_)) => {
                self.sign_and_insert(k, &v, now);
            }
            _ => self.out.push(Output::Event(Event::Refused(
                "a domain body is a canonical map".into(),
            ))),
        }
    }

    fn write_admin<B: Serialize>(&mut self, k: &str, body: &B, now: u64) {
        if !self.view.is_admin(&self.me) {
            self.out.push(Output::Event(Event::Refused(format!(
                "only an admin writes `{k}`"
            ))));
            return;
        }
        self.sign_and_insert(k, body, now);
    }

    // ---- the offer ----

    fn my_offer(&self, now: u64) -> Option<Offer> {
        offer::standing_of(&self.record, &self.me, now)
    }

    fn write_offer(&mut self, now: u64, changed: bool) {
        let Some(spec) = self.budget.clone() else {
            return;
        };
        let life = self.view.params.offer_life_ms.max(1);
        let current = self.my_offer(now);
        let body = match current {
            Some(o) if !changed && o.content == spec => OfferBody::renewal(now, now + life, o.cid),
            _ => OfferBody::full(now, now + life, &spec),
        };
        self.sign_and_insert(kind::OFFER, &body, now);
    }

    fn renew_offer(&mut self, now: u64) {
        if self.budget.is_none() || !self.view.is_member(&self.me) {
            return;
        }
        match self.my_offer(now) {
            Some(o) if now < o.from + (o.until - o.from) / 2 => {}
            _ => self.write_offer(now, false),
        }
    }

    // ---- the term ----

    fn term_duty(&mut self, now: u64) {
        if !self.view.is_member(&self.me) {
            return;
        }
        let offers = self.offers(now);
        let cur = self.current_term();
        let raise = term::decide(&Situation {
            me: self.me,
            now,
            silence_ms: self.view.params.silence_ms,
            current: cur.as_ref(),
            offers: &offers,
            hearing: &self.hearing,
            against: self.against,
        });
        let Some(r) = raise else { return };
        let Some(o) = offers.get(&r.coordinator) else {
            return;
        };
        let body = TermBody {
            n: r.n,
            prev: r.prev,
            coordinator: r.coordinator,
            cause: r.cause.to_string(),
            offer: o.cid,
        };
        self.against = None;
        self.sign_and_insert(kind::TERM, &body, now);
    }

    // ---- keys ----

    fn epoch_duty(&mut self, now: u64) {
        let Some(roster) = self.view.roster().cloned() else {
            return;
        };
        let newest = self.keys.newest().cloned();
        let mine_for_roster = roster.author == self.me
            && !self
                .keys
                .iter()
                .any(|k| k.roster == roster.cid && k.author == self.me)
            && newest.as_ref().is_none_or(|k| k.roster != roster.cid);
        let coordinator = self
            .current_term()
            .is_some_and(|t| t.coordinator == self.me);
        let stale = newest.as_ref().is_some_and(|k| {
            now.saturating_sub(k.at) >= self.view.params.epoch_days.saturating_mul(DAY_MS)
                || self.frames_under_key >= ROTATE_AFTER_FRAMES
                || self.spent_heard
        });
        if !(mine_for_roster || (coordinator && stale)) {
            return;
        }
        let mut key = [0u8; 32];
        self.entropy.fill(&mut key);
        let k = EpochKey {
            n: newest.map_or(1, |k| k.n + 1),
            key,
            author: self.me,
            roster: roster.cid,
            at: now,
        };
        self.keys.take(k.clone());
        self.new_newest();
        self.out.push(Output::Event(Event::Epoch { n: k.n }));
        let members: Vec<NodeId> = self
            .view
            .members
            .iter()
            .copied()
            .filter(|m| *m != self.me)
            .collect();
        self.send_key(&k, &members, now);
    }

    /// A new newest key: nothing is sealed under it yet, and no member has
    /// spent it.
    fn new_newest(&mut self) {
        self.frames_under_key = 0;
        self.spent_heard = false;
    }

    /// `key` messages for `to`, with no address, on every link that is up.
    fn send_key(&mut self, k: &EpochKey, to: &[NodeId], now: u64) {
        let col = self.collective();
        if let Ok(msgs) = seal::make_key(&*self.signer, &mut *self.entropy, k, col, to, now) {
            for bytes in msgs {
                self.send_unaddressed(bytes);
            }
        }
    }

    /// Send an unsealed message that names nobody on every link that is up.
    fn send_unaddressed(&mut self, bytes: Vec<u8>) {
        let links: Vec<(LinkId, Reach)> = self.links.iter().map(|(l, r)| (*l, *r)).collect();
        for (link, reach) in links {
            self.out.push(Output::Send {
                link,
                to: reach.to,
                speed: Speed::Record,
                frame: bytes.clone(),
            });
        }
    }

    /// Tell the host, for each relayed link to the collective, this node's
    /// own tags whenever they change.
    fn listen_duty(&mut self) {
        let tags = self.keys.tags_of(&self.me);
        let relayed: Vec<LinkId> = self
            .links
            .iter()
            .filter(|(_, r)| r.to == Dest::Collective && !r.direct)
            .map(|(l, _)| *l)
            .collect();
        for link in relayed {
            if self.listening.get(&link) != Some(&tags) {
                self.listening.insert(link, tags.clone());
                self.out.push(Output::Listen {
                    link,
                    tags: tags.clone(),
                });
            }
        }
    }

    fn routes_to(&self, to: NodeId) -> Vec<(LinkId, Dest)> {
        let direct: Vec<(LinkId, Dest)> = self
            .links
            .iter()
            .filter(|(_, r)| r.to == Dest::Node(to))
            .map(|(l, _)| (*l, Dest::Node(to)))
            .collect();
        if !direct.is_empty() {
            return direct;
        }
        self.links
            .iter()
            .filter(|(_, r)| r.to == Dest::Collective)
            .map(|(l, _)| (*l, Dest::Collective))
            .collect()
    }

    fn on_key(&mut self, m: &KeyMsg, link: LinkId, now: u64) {
        if m.collective != self.collective() {
            return;
        }
        let Ok(k) = seal::open_key_msg(&*self.signer, m) else {
            return;
        };
        let roster_author = self
            .view
            .chain
            .iter()
            .find(|l| l.cid == k.roster)
            .map(|l| l.author);
        let coordinator = self.current_term().map(|t| t.coordinator);
        let allowed = match roster_author {
            Some(a) => a == k.author,
            None => {
                self.view.admins.contains(&k.author)
                    || self.view.founders.contains(&k.author)
                    || coordinator == Some(k.author)
            }
        } || coordinator == Some(k.author);
        if !allowed {
            return;
        }
        let first = self.keys.is_empty();
        let n = k.n;
        let newest = self.keys.newest().map(|k| k.n);
        if self.keys.take(k) {
            if newest.is_none_or(|old| n > old) {
                self.new_newest();
            }
            self.out.push(Output::Event(Event::Epoch { n }));
            if first {
                self.contact(link, now);
            }
        }
    }

    fn on_key_want(&mut self, m: &KeyWant, now: u64) {
        if m.collective != self.collective() {
            return;
        }
        let Some(asker) = seal::open_key_want(&*self.signer, m) else {
            return;
        };
        if !self.view.is_member(&asker) {
            return;
        }
        let silence = self.view.params.silence_ms;
        if self
            .answered_want
            .get(&asker)
            .is_some_and(|t| now.saturating_sub(*t) < silence)
        {
            return;
        }
        let Some(k) = self.keys.newest().cloned() else {
            return;
        };
        self.answered_want.insert(asker, now);
        self.send_key(&k, &[asker], now);
    }

    fn ask_key(&mut self, link: LinkId, now: u64) {
        let silence = self.view.params.silence_ms;
        if self
            .asked_key
            .get(&link)
            .is_some_and(|t| now.saturating_sub(*t) < silence)
        {
            return;
        }
        let Some(reach) = self.links.get(&link).copied() else {
            return;
        };
        let to = match reach.to {
            Dest::Node(n) => n,
            Dest::Collective => {
                let first_admins = self.record.first().admins.clone();
                let Some(a) = first_admins.into_iter().find(|a| {
                    *a != self.me
                        && self
                            .asked_admin
                            .get(a)
                            .is_none_or(|t| now.saturating_sub(*t) >= silence)
                }) else {
                    return;
                };
                self.asked_admin.insert(a, now);
                a
            }
        };
        self.asked_key.insert(link, now);
        let col = self.collective();
        if let Ok(Some(bytes)) = seal::make_key_want(&*self.signer, &mut *self.entropy, col, to) {
            self.out.push(Output::Send {
                link,
                to: reach.to,
                speed: Speed::Record,
                frame: bytes,
            });
        }
    }

    // ---- sealed traffic ----

    fn seal_out<B: Serialize>(
        &mut self,
        to: Option<NodeId>,
        tagged: bool,
        kind: &str,
        body: &B,
        now: u64,
    ) -> Option<Vec<u8>> {
        let k = self.keys.newest()?.clone();
        let col = self.collective();
        match seal::seal(
            &*self.signer,
            &mut *self.entropy,
            &k,
            col,
            to,
            tagged,
            kind,
            now,
            body,
        ) {
            Ok(b) => {
                self.frames_under_key = self.frames_under_key.saturating_add(1);
                Some(b)
            }
            Err(e) => {
                self.out.push(Output::Event(Event::Refused(e.to_string())));
                None
            }
        }
    }

    /// A record frame: once on every link that is up.
    fn broadcast<B: Serialize>(&mut self, kind: &str, body: &B, now: u64) {
        let links: Vec<(LinkId, Reach)> = self.links.iter().map(|(l, r)| (*l, *r)).collect();
        for (link, reach) in links {
            if let Some(frame) = self.seal_out(None, false, kind, body, now) {
                self.out.push(Output::Send {
                    link,
                    to: reach.to,
                    speed: Speed::Record,
                    frame,
                });
            }
        }
    }

    /// A record frame to one node.
    fn send_to<B: Serialize>(&mut self, to: NodeId, kind: &str, body: &B, now: u64) {
        for (link, dest) in self.routes_to(to) {
            let tagged = dest == Dest::Collective;
            if let Some(frame) = self.seal_out(Some(to), tagged, kind, body, now) {
                self.out.push(Output::Send {
                    link,
                    to: dest,
                    speed: Speed::Record,
                    frame,
                });
            }
        }
    }

    fn send_on<B: Serialize>(&mut self, link: LinkId, kind: &str, body: &B, now: u64) {
        let Some(reach) = self.links.get(&link).copied() else {
            return;
        };
        let to = match reach.to {
            Dest::Node(n) => Some(n),
            Dest::Collective => None,
        };
        if let Some(frame) = self.seal_out(to, false, kind, body, now) {
            self.out.push(Output::Send {
                link,
                to: reach.to,
                speed: Speed::Record,
                frame,
            });
        }
    }

    fn chunks(entries: Vec<crate::entry::Carried>) -> Vec<Entries> {
        let mut out = Vec::new();
        let mut cur = Vec::new();
        let mut size = 0usize;
        for e in entries {
            let n = e.bytes.len() + 80;
            if !cur.is_empty() && size + n > MAX_ENTRIES_BYTES {
                out.push(Entries {
                    entries: std::mem::take(&mut cur),
                });
                size = 0;
            }
            size += n;
            cur.push(e);
        }
        if !cur.is_empty() {
            out.push(Entries { entries: cur });
        }
        out
    }

    fn broadcast_entries(&mut self, entries: Vec<crate::entry::Carried>, now: u64) {
        for m in Self::chunks(entries) {
            self.broadcast(msg::ENTRIES, &m, now);
        }
    }

    fn on_frame(&mut self, link: LinkId, bytes: &[u8], now: u64) {
        let Ok(w) = Wire::decode(bytes) else { return };
        match w.kind.as_str() {
            msg::FRAME => {
                let Ok(f) = w.body::<Frame>() else { return };
                if f.collective != self.collective() {
                    return;
                }
                if let Some(t) = f.to
                    && !self.keys.tags_of(&self.me).contains(&t.0)
                {
                    return;
                }
                match seal::open(&f, &self.keys) {
                    Ok(o) if o.to.is_some_and(|t| t != self.me) => {}
                    Ok(o) => self.on_sealed(link, o, now),
                    Err(seal::SealError::NoKey) => self.ask_key(link, now),
                    Err(_) => {}
                }
            }
            msg::KEY => {
                if let Ok(m) = w.body::<KeyMsg>() {
                    self.on_key(&m, link, now);
                }
            }
            msg::KEY_WANT => {
                if let Ok(m) = w.body::<KeyWant>() {
                    self.on_key_want(&m, now);
                }
            }
            _ => {}
        }
    }

    fn on_sealed(&mut self, link: LinkId, o: seal::Opened, now: u64) {
        // A sender must be a member once this node holds a roster; before,
        // holding the epoch key is what admits it.
        if !self.view.chain.is_empty() && !self.view.is_member(&o.from) {
            return;
        }
        if o.from == self.me {
            return;
        }
        self.hearing.heard(o.from, now, self.view.params.silence_ms);
        match o.kind.as_str() {
            msg::HELLO => {
                if let Ok(h) = o.body::<Hello>() {
                    self.on_hello(o.from, &h, now);
                }
            }
            msg::HAVE => {
                if let Ok(h) = o.body::<Have>() {
                    self.on_have(o.from, &h, now);
                }
            }
            msg::WANT => {
                if let Ok(wn) = o.body::<Want>() {
                    let carried: Vec<_> = wn
                        .cids
                        .iter()
                        .filter_map(|c| self.record.get(c))
                        .map(|e| e.carried())
                        .collect();
                    for m in Self::chunks(carried) {
                        self.send_to(o.from, msg::ENTRIES, &m, now);
                    }
                }
            }
            msg::ENTRIES => {
                if let Ok(es) = o.body::<Entries>() {
                    for c in &es.entries {
                        match Entry::from_carried(c) {
                            Ok(e) => self.insert(e, now),
                            Err(_) => self.refuse_malformed(c),
                        }
                    }
                }
            }
            _ => {}
        }
        let _ = link;
    }

    // ---- the spread ----

    fn day(now: u64) -> u64 {
        now / DAY_MS
    }

    fn hello_body(&self, day: u64) -> Hello {
        let (all, by) = self.record.fingerprint(day, self.view.params.spread_days);
        Hello {
            day,
            all,
            by: by
                .into_iter()
                .map(|(node, f)| ByAuthor {
                    node,
                    n: f.n,
                    x: f.x,
                })
                .collect(),
            term: self.current_term().map(|t| t.cid),
            plans: BTreeMap::new(),
            epoch: self.keys.newest().map_or(0, |k| k.n),
            spent: (self.frames_under_key >= ROTATE_AFTER_FRAMES).then_some(true),
            table: [0; 8],
        }
    }

    /// At every new contact: a `hello` on that link, or a `key_want` while
    /// this node holds no key.
    fn contact(&mut self, link: LinkId, now: u64) {
        if self.keys.is_empty() {
            self.ask_key(link, now);
            return;
        }
        let h = self.hello_body(Self::day(now));
        self.send_on(link, msg::HELLO, &h, now);
    }

    /// Every 30 seconds, a `hello` to one peer, in key order.
    fn periodic_hello(&mut self, now: u64) {
        if self.keys.is_empty() {
            let links: Vec<LinkId> = self.links.keys().copied().collect();
            for l in links {
                self.ask_key(l, now);
            }
            return;
        }
        let peers: Vec<NodeId> = self
            .view
            .members
            .iter()
            .copied()
            .filter(|m| *m != self.me)
            .collect();
        if peers.is_empty() {
            return;
        }
        let next = match self.hello_cursor {
            Some(c) => peers.iter().copied().find(|p| *p > c).unwrap_or(peers[0]),
            None => peers[0],
        };
        self.hello_cursor = Some(next);
        let h = self.hello_body(Self::day(now));
        self.send_to(next, msg::HELLO, &h, now);
    }

    fn on_hello(&mut self, from: NodeId, h: &Hello, now: u64) {
        if h.spent == Some(true) && self.keys.newest().is_some_and(|k| k.n == h.epoch) {
            self.spent_heard = true;
        }
        let sd = self.view.params.spread_days;
        let (all, mine) = self.record.fingerprint(h.day, sd);
        if all == h.all {
            return;
        }
        let theirs: BTreeMap<NodeId, (u64, [u8; 32])> =
            h.by.iter().map(|b| (b.node, (b.n, b.x))).collect();
        let authors: BTreeSet<NodeId> =
            mine.keys().copied().chain(theirs.keys().copied()).collect();
        for a in authors {
            let m = mine.get(&a).map(|f| (f.n, f.x));
            if m == theirs.get(&a).copied() {
                continue;
            }
            let days = self
                .record
                .day_fingerprints(&a, h.day, sd)
                .into_iter()
                .map(|(day, f)| ByDay {
                    day,
                    n: f.n,
                    x: f.x,
                })
                .collect();
            self.send_to(
                from,
                msg::HAVE,
                &Have {
                    author: a,
                    days: Some(days),
                    day: None,
                    cids: None,
                },
                now,
            );
        }
        // Answer with this node's own hello, which covers its own day.
        let mine = self.hello_body(Self::day(now));
        if mine.day != h.day {
            self.send_to(from, msg::HELLO, &mine, now);
        }
    }

    fn on_have(&mut self, from: NodeId, h: &Have, now: u64) {
        if let Some(days) = &h.days {
            // Compare day by day; for each day that differs, say its
            // addresses, and push what the other side lacks.
            let theirs: BTreeMap<u64, (u64, [u8; 32])> =
                days.iter().map(|d| (d.day, (d.n, d.x))).collect();
            let my_days: BTreeSet<u64> = self
                .record
                .day_fingerprints(&h.author, Self::day(now), self.view.params.spread_days)
                .into_keys()
                .collect();
            let all: BTreeSet<u64> = theirs.keys().copied().chain(my_days).collect();
            for day in all {
                let f = self.record.day_fingerprint(&h.author, day);
                if theirs.get(&day).copied() == Some((f.n, f.x)) {
                    continue;
                }
                let cids = self.record.cids_of(&h.author, day);
                self.send_to(
                    from,
                    msg::HAVE,
                    &Have {
                        author: h.author,
                        days: None,
                        day: Some(day),
                        cids: Some(cids),
                    },
                    now,
                );
            }
        }
        if let (Some(day), Some(cids)) = (h.day, &h.cids) {
            let theirs: BTreeSet<Cid> = cids.iter().copied().collect();
            let want: Vec<Cid> = theirs
                .iter()
                .filter(|c| !self.record.contains(c))
                .copied()
                .collect();
            if !want.is_empty() {
                self.send_to(from, msg::WANT, &Want { cids: want }, now);
            }
            let push: Vec<_> = self
                .record
                .cids_of(&h.author, day)
                .into_iter()
                .filter(|c| !theirs.contains(c))
                .filter_map(|c| self.record.get(&c).map(|e| e.carried()))
                .collect();
            for m in Self::chunks(push) {
                self.send_to(from, msg::ENTRIES, &m, now);
            }
        }
    }
}

impl Body {
    /// The roster body, if this is one.
    pub fn as_roster(&self) -> Option<&RosterBody> {
        match self {
            Body::Roster(b) => Some(b),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::Buf;
    use crate::entry::{ADMIN_SIGNED, AdmissionSpec, CostBody, CostItem, Member, Params};
    use crate::id::{KeypairSigner, SeededEntropy};
    use crate::link::{Entries, LinkId, msg};
    use crate::record::MemoryStore;

    fn cost(s: &KeypairSigner, c: Cid, at: u64) -> Entry {
        let body = CostBody {
            name: "f".into(),
            terms: vec![CostItem {
                id: "x.t.late".into(),
                rev: 1,
                level: "hard".into(),
                weight: 1,
                params: Some(Buf(vec![1])),
            }],
        };
        Entry::sign(s, kind::COST, Some(c), at, &body).unwrap()
    }

    #[test]
    fn a_frame_sealed_to_another_node_or_tagged_for_one_is_dropped() {
        let admin = KeypairSigner::from_secret([1; 32]);
        let member = KeypairSigner::from_secret([2; 32]);
        let other = KeypairSigner::from_secret([3; 32]);
        let first = found(&admin, "t", [0; 16], vec![admin.node()], 0).unwrap();
        let c = first.cid;
        let mut node = NodeBuilder::new(
            first,
            Box::new(KeypairSigner::from_secret([1; 32])),
            Box::new(SeededEntropy::new(b"n")),
            Box::new(MemoryStore::default()),
        )
        .build(0)
        .unwrap();
        let mut members: Vec<Member> = [&admin, &member, &other]
            .iter()
            .map(|s| Member {
                node: s.node(),
                label: None,
            })
            .collect();
        members.sort_by_key(|m| m.node);
        node.handle(
            Input::WriteRoster(RosterBody {
                rev: 1,
                prev: None,
                members,
                admins: vec![admin.node()],
                admission: AdmissionSpec {
                    rule: ADMIN_SIGNED.into(),
                    arg: Buf::new(),
                },
                params: Params::default(),
                resources: Default::default(),
            }),
            10,
        );
        let k = node
            .keys()
            .newest()
            .expect("the roster's author made an epoch")
            .clone();
        #[derive(Serialize)]
        struct D {
            y: u64,
        }
        let mut ent = SeededEntropy::new(b"m");
        let mut frame_with = |y: u64, to: Option<NodeId>, tagged: bool| {
            let e = Entry::sign(&member, "x.test.d", Some(c), 20, &D { y }).unwrap();
            let bytes = seal::seal(
                &member,
                &mut ent,
                &k,
                c,
                to,
                tagged,
                msg::ENTRIES,
                20,
                &Entries {
                    entries: vec![e.carried()],
                },
            )
            .unwrap();
            (e.cid, bytes)
        };
        let me = node.id();
        for (y, to, tagged, kept) in [
            (1, Some(other.node()), false, false),
            (2, Some(other.node()), true, false),
            (3, Some(me), true, true),
            (4, Some(me), false, true),
            (5, None, false, true),
        ] {
            let (cid, bytes) = frame_with(y, to, tagged);
            node.handle(
                Input::Frame {
                    link: LinkId(1),
                    bytes,
                },
                30,
            );
            assert_eq!(node.record().contains(&cid), kept, "case {y}");
        }
    }

    #[test]
    fn a_refused_cost_address_is_kept_in_memory() {
        let admin = KeypairSigner::from_secret([1; 32]);
        let member = KeypairSigner::from_secret([2; 32]);
        let first = found(&admin, "t", [0; 16], vec![admin.node()], 0).unwrap();
        let c = first.cid;
        let mut node = NodeBuilder::new(
            first,
            Box::new(KeypairSigner::from_secret([1; 32])),
            Box::new(SeededEntropy::new(b"n")),
            Box::new(MemoryStore::default()),
        )
        .build(0)
        .unwrap();
        let mut ids = Vec::new();
        for at in 0..(REFUSED_KEPT as u64 + 1) {
            let e = cost(&member, c, at);
            ids.push(e.cid);
            node.insert(e, 1_000);
        }
        assert!(!node.refused(&ids[0]), "only the newest 256 are kept");
        assert!(ids[1..].iter().all(|i| node.refused(i)));
        assert!(ids.iter().all(|i| !node.record().contains(i)));
    }

    #[test]
    fn a_cost_entry_is_kept_only_from_an_admin_then() {
        let admin = KeypairSigner::from_secret([1; 32]);
        let member = KeypairSigner::from_secret([2; 32]);
        let first = found(&admin, "t", [0; 16], vec![admin.node()], 0).unwrap();
        let c = first.cid;
        let mut node = NodeBuilder::new(
            first,
            Box::new(KeypairSigner::from_secret([1; 32])),
            Box::new(SeededEntropy::new(b"n")),
            Box::new(MemoryStore::default()),
        )
        .build(0)
        .unwrap();
        let mut members = vec![
            Member {
                node: admin.node(),
                label: None,
            },
            Member {
                node: member.node(),
                label: None,
            },
        ];
        members.sort_by_key(|m| m.node);
        let roster = RosterBody {
            rev: 1,
            prev: None,
            members,
            admins: vec![admin.node()],
            admission: AdmissionSpec {
                rule: ADMIN_SIGNED.into(),
                arg: Buf::new(),
            },
            params: Params::default(),
            resources: Default::default(),
        };
        node.handle(Input::WriteRoster(roster), 10);

        let by_member = cost(&member, c, 20);
        node.insert(by_member.clone(), 30);
        assert!(
            !node.record().contains(&by_member.cid),
            "a member's cost entry is refused"
        );

        let by_admin = cost(&admin, c, 20);
        node.insert(by_admin.clone(), 30);
        assert!(node.record().contains(&by_admin.cid));

        // A malformed body is refused before anything is signed.
        let outs = node.handle(
            Input::Publish {
                kind: kind::COST.into(),
                body: vec![0xa0],
            },
            40,
        );
        assert!(
            outs.iter()
                .any(|o| matches!(o, Output::Event(Event::Refused(_))))
        );
    }
}
