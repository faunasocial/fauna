//! The entry envelope and the bodies of the record's entries
//! (`docs/goal/architecture/collective.md` § The build design → *The record's
//! entries*).
//!
//! An entry is a canonical DAG-CBOR map signed over its content address and
//! carried as its bytes beside its 64-byte signature. The bytes are what is
//! kept and re-emitted, so a key this build does not know survives untouched;
//! an entry of a kind this build does not act on is kept and spread
//! ([`Body::Other`]).

use std::collections::BTreeMap;

use crate::bytes::Buf;
use fauna_cbor::Cid;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};

use crate::id::{NodeId, Signer, verify};

/// The family prefix of the collective's own entry and message kinds.
pub const PREFIX: &str = "fauna.collective.";
/// The prefix of a domain's own entry kinds (`x.<domain>.<name>`).
pub const DOMAIN_PREFIX: &str = "x.";

/// The entry kinds, spelled in full.
pub mod kind {
    pub const COLLECTIVE: &str = "fauna.collective.collective";
    pub const ROSTER: &str = "fauna.collective.roster";
    pub const STANDING: &str = "fauna.collective.standing";
    pub const COST: &str = "fauna.collective.cost";
    pub const INTERACTION: &str = "fauna.collective.interaction";
    pub const OFFER: &str = "fauna.collective.offer";
    pub const TASKS: &str = "fauna.collective.tasks";
    pub const PARAMS: &str = "fauna.collective.params";
    pub const TERM: &str = "fauna.collective.term";
    pub const PLAN: &str = "fauna.collective.plan";
    pub const OBJECTION: &str = "fauna.collective.objection";
    pub const RESULT: &str = "fauna.collective.result";
    pub const SETTLEMENT: &str = "fauna.collective.settlement";
    pub const PLAN_SETTLEMENT: &str = "fauna.collective.plan_settlement";
    /// The fourteen entry kinds of the family.
    pub const ALL: [&str; 14] = [
        COLLECTIVE,
        ROSTER,
        STANDING,
        COST,
        INTERACTION,
        OFFER,
        TASKS,
        PARAMS,
        TERM,
        PLAN,
        OBJECTION,
        RESULT,
        SETTLEMENT,
        PLAN_SETTLEMENT,
    ];
}

/// The envelope version this build writes and reads.
pub const VERSION: u64 = 1;
/// The largest entry, in bytes.
pub const MAX_ENTRY_BYTES: usize = 256 * 1024;
/// The longest `text` field, in bytes, unless a field says otherwise.
pub const MAX_TEXT: usize = 64;
/// The longest `bytes` field, in bytes, unless a field says otherwise.
pub const MAX_BYTES: usize = 1024;
/// Milliseconds in a UTC day: an entry's day is its `at` divided by this.
pub const DAY_MS: u64 = 86_400_000;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EntryError {
    #[error("entry is {0} bytes, over the 256 KiB limit")]
    TooLarge(usize),
    #[error("not canonical DAG-CBOR or not an entry: {0}")]
    Decode(String),
    #[error("envelope version {0} is not 1")]
    Version(u64),
    #[error("signature does not verify")]
    Signature,
    #[error("body of {kind} refused: {why}")]
    Body { kind: String, why: String },
    #[error("encode failed: {0}")]
    Encode(String),
}

/// The envelope's fields as decoded, the body skipped.
#[derive(Deserialize)]
struct Head {
    v: u64,
    kind: String,
    #[serde(default)]
    collective: Option<Cid>,
    author: NodeId,
    at: u64,
    #[allow(dead_code)]
    body: IgnoredAny,
}

#[derive(Deserialize)]
struct BodyOnly<B> {
    body: B,
}

#[derive(Serialize)]
struct EnvelopeOut<'a, B: Serialize> {
    v: u64,
    kind: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    collective: Option<Cid>,
    author: NodeId,
    at: u64,
    body: &'a B,
}

/// An entry as carried in an `entries` message: its bytes beside its
/// signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Carried {
    pub bytes: Buf,
    #[serde(with = "crate::bytes::array")]
    pub sig: [u8; 64],
}

/// A verified entry: the address checked, the strict signature checked, the
/// body decoded and its field rules held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub cid: Cid,
    pub bytes: Vec<u8>,
    pub sig: [u8; 64],
    pub kind: String,
    pub collective: Option<Cid>,
    pub author: NodeId,
    pub at: u64,
    pub body: Body,
}

impl Entry {
    /// Encode, sign and verify a new entry.
    pub fn sign<B: Serialize>(
        signer: &dyn Signer,
        kind: &str,
        collective: Option<Cid>,
        at: u64,
        body: &B,
    ) -> Result<Entry, EntryError> {
        let out = EnvelopeOut {
            v: VERSION,
            kind,
            collective,
            author: signer.node(),
            at,
            body,
        };
        let bytes =
            fauna_cbor::encode_canonical(&out).map_err(|e| EntryError::Encode(e.to_string()))?;
        let cid = Cid::of_dag_cbor(&bytes);
        let sig = signer.sign(&cid);
        Entry::decode(bytes, sig)
    }

    /// Verify and decode an entry off the wire or out of a store.
    pub fn decode(bytes: Vec<u8>, sig: [u8; 64]) -> Result<Entry, EntryError> {
        if bytes.len() > MAX_ENTRY_BYTES {
            return Err(EntryError::TooLarge(bytes.len()));
        }
        let head: Head =
            fauna_cbor::decode_strict(&bytes).map_err(|e| EntryError::Decode(e.to_string()))?;
        if head.v != VERSION {
            return Err(EntryError::Version(head.v));
        }
        let cid = Cid::of_dag_cbor(&bytes);
        if !verify(&head.author, &cid, &sig) {
            return Err(EntryError::Signature);
        }
        let body = Body::decode(&head.kind, &bytes, head.collective.is_none()).map_err(|why| {
            EntryError::Body {
                kind: head.kind.clone(),
                why,
            }
        })?;
        Ok(Entry {
            cid,
            bytes,
            sig,
            kind: head.kind,
            collective: head.collective,
            author: head.author,
            at: head.at,
            body,
        })
    }

    pub fn from_carried(c: &Carried) -> Result<Entry, EntryError> {
        Entry::decode(c.bytes.to_vec(), c.sig)
    }

    pub fn carried(&self) -> Carried {
        Carried {
            bytes: Buf::from(self.bytes.clone()),
            sig: self.sig,
        }
    }

    /// The entry's UTC day number: its own `at` / 86 400 000, truncated.
    pub fn day(&self) -> u64 {
        self.at / DAY_MS
    }

    /// The `collective`, `roster` and `standing` entries are spread whatever
    /// their day.
    pub fn is_pinned(&self) -> bool {
        matches!(
            self.kind.as_str(),
            kind::COLLECTIVE | kind::ROSTER | kind::STANDING
        )
    }
}

/// An entry's body, decoded for the kinds this build acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    Collective(CollectiveBody),
    Roster(RosterBody),
    Standing(StandingBody),
    Offer(OfferBody),
    Term(TermBody),
    Cost(CostBody),
    Interaction(InteractionBody),
    /// A kind this part of the build does not act on — a later part's, a
    /// domain's (`x.<domain>.<name>`) or one no build here names. Kept and
    /// spread by its bytes.
    Other,
}

impl Body {
    fn decode(kind: &str, bytes: &[u8], first: bool) -> Result<Body, String> {
        if first != (kind == kind::COLLECTIVE) {
            return Err(if first {
                "only the collective's first entry has no `collective`".into()
            } else {
                "the first entry has no `collective`".into()
            });
        }
        fn get<B: DeserializeOwned>(bytes: &[u8]) -> Result<B, String> {
            fauna_cbor::decode_strict::<BodyOnly<B>>(bytes)
                .map(|b| b.body)
                .map_err(|e| e.to_string())
        }
        Ok(match kind {
            kind::COLLECTIVE => {
                let b: CollectiveBody = get(bytes)?;
                b.check()?;
                Body::Collective(b)
            }
            kind::ROSTER => {
                let b: RosterBody = get(bytes)?;
                b.check()?;
                Body::Roster(b)
            }
            kind::STANDING => {
                let b: StandingBody = get(bytes)?;
                b.check()?;
                Body::Standing(b)
            }
            kind::OFFER => {
                let b: OfferBody = get(bytes)?;
                b.check()?;
                Body::Offer(b)
            }
            kind::TERM => {
                let b: TermBody = get(bytes)?;
                b.check()?;
                Body::Term(b)
            }
            kind::COST => {
                let b: CostBody = get(bytes)?;
                b.check()?;
                Body::Cost(b)
            }
            kind::INTERACTION => {
                let b: InteractionBody = get(bytes)?;
                b.check()?;
                Body::Interaction(b)
            }
            _ => {
                // Every kind must still name a map body; its fields are not ours.
                let _: BTreeMap<String, IgnoredAny> = get(bytes)?;
                Body::Other
            }
        })
    }
}

// ---- field rules ----

pub(crate) fn text(name: &str, s: &str) -> Result<(), String> {
    text_max(name, s, MAX_TEXT)
}

pub(crate) fn text_max(name: &str, s: &str, max: usize) -> Result<(), String> {
    if s.len() > max {
        return Err(format!("`{name}` is {} bytes, over {max}", s.len()));
    }
    Ok(())
}

pub(crate) fn bytes_max(name: &str, b: &[u8], max: usize) -> Result<(), String> {
    if b.len() > max {
        return Err(format!("`{name}` is {} bytes, over {max}", b.len()));
    }
    Ok(())
}

/// A list the table calls sorted: bytewise ascending by its key, no repeat.
pub(crate) fn sorted<T, K: AsRef<[u8]>>(
    name: &str,
    items: &[T],
    key: impl Fn(&T) -> K,
) -> Result<(), String> {
    for w in items.windows(2) {
        if key(&w[0]).as_ref() >= key(&w[1]).as_ref() {
            return Err(format!("`{name}` is not sorted bytewise without repeats"));
        }
    }
    Ok(())
}

fn texts(name: &str, items: &[String]) -> Result<(), String> {
    for t in items {
        text(name, t)?;
    }
    sorted(name, items, |t| t.as_bytes().to_vec())
}

fn links(name: &str, items: &[Cid]) -> Result<(), String> {
    sorted(name, items, |c| c.as_bytes().to_vec())
}

fn nodes(name: &str, items: &[NodeId]) -> Result<(), String> {
    sorted(name, items, |n| n.0)
}

// ---- bodies ----

/// `collective`: the first entry; its address is the collective's id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectiveBody {
    pub name: String,
    #[serde(with = "crate::bytes::array")]
    pub nonce: [u8; 16],
    pub admins: Vec<NodeId>,
}

impl CollectiveBody {
    fn check(&self) -> Result<(), String> {
        text("name", &self.name)?;
        nodes("admins", &self.admins)
    }
}

/// One member line of a roster.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub node: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// The admission rule, as data of the collective.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionSpec {
    pub rule: String,
    pub arg: Buf,
}

/// The built-in admission rule: a member is whoever a roster signed by an
/// admin lists.
pub const ADMIN_SIGNED: &str = "admin-signed";

/// The collective's parameters, each an unsigned integer, riding in the
/// roster; an absent one takes its default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
    pub silence_ms: u64,
    pub offer_life_ms: u64,
    pub quiet_ms: u64,
    pub grid_ms: u64,
    pub skew_ms: u64,
    pub spread_days: u64,
    pub epoch_days: u64,
    /// Each a step and a keep in seconds; a keep of 0 is for good.
    pub tiers: Vec<[u64; 2]>,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            silence_ms: 90_000,
            offer_life_ms: 300_000,
            quiet_ms: 5_000,
            grid_ms: 60_000,
            skew_ms: 2_000,
            spread_days: 7,
            epoch_days: 7,
            tiers: vec![[1, 604_800], [10, 7_776_000], [60, 0]],
        }
    }
}

/// `roster`: who belongs, who administers, how a node joins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterBody {
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<Cid>,
    pub members: Vec<Member>,
    pub admins: Vec<NodeId>,
    pub admission: AdmissionSpec,
    pub params: Params,
    /// Domain resource names, each `rate` or `flow`.
    pub resources: BTreeMap<String, String>,
}

impl RosterBody {
    fn check(&self) -> Result<(), String> {
        for m in &self.members {
            if let Some(l) = &m.label {
                text("label", l)?;
            }
        }
        sorted("members", &self.members, |m| m.node.0)?;
        nodes("admins", &self.admins)?;
        text("admission.rule", &self.admission.rule)?;
        bytes_max("admission.arg", &self.admission.arg, MAX_BYTES)?;
        for (name, class) in &self.resources {
            text("resources", name)?;
            if class != "rate" && class != "flow" {
                return Err(format!("resource `{name}` is `{class}`, not rate or flow"));
            }
        }
        Ok(())
    }
}

/// The standing of `main`: `advisory` or `binding`.
pub const ADVISORY: &str = "advisory";
pub const BINDING: &str = "binding";

/// `standing`: what `main` is — the switch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingBody {
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<Cid>,
    pub main: String,
    pub kinds: Vec<String>,
    pub cost_fn: Cid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction: Option<Cid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planner: Option<String>,
    pub settled: Vec<Cid>,
}

impl StandingBody {
    fn check(&self) -> Result<(), String> {
        if self.main != ADVISORY && self.main != BINDING {
            return Err(format!("`main` is `{}`", self.main));
        }
        texts("kinds", &self.kinds)?;
        if let Some(p) = &self.planner {
            text("planner", p)?;
        }
        links("settled", &self.settled)
    }

    pub fn binding(&self) -> bool {
        self.main == BINDING
    }
}

/// One line of an offer's `holds`: a cost term or interaction form the
/// node's build holds, by id, and the `rev`s of it the build holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub id: String,
    pub revs: Vec<u64>,
}

/// The conditions under which an offer holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct When {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mains: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unmetered: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away: Option<bool>,
    /// `[from, to]` in minutes of the UTC week, 0 to 10 080.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Vec<[u64; 2]>>,
}

/// Minutes in a week: the range of an offer's `hours`.
pub const WEEK_MINUTES: u64 = 10_080;

/// What an offer sets aside: everything but its life. A renewal carries
/// none of it and names the offer it repeats in `same`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferContent {
    pub amounts: BTreeMap<String, u64>,
    pub when: When,
    pub kinds: Vec<String>,
    pub access: Vec<Buf>,
    pub holds: Vec<Held>,
    pub coord: u64,
    pub asleep: bool,
}

/// `offer`: a node's own statement of what it sets aside. A full offer
/// carries every content field; a renewal carries only `from`, `until` and
/// `same`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferBody {
    pub from: u64,
    pub until: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amounts: Option<BTreeMap<String, u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<Vec<Buf>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holds: Option<Vec<Held>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coord: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asleep: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same: Option<Cid>,
}

impl OfferBody {
    /// A full offer.
    pub fn full(from: u64, until: u64, c: &OfferContent) -> OfferBody {
        OfferBody {
            from,
            until,
            amounts: Some(c.amounts.clone()),
            when: Some(c.when.clone()),
            kinds: Some(c.kinds.clone()),
            access: Some(c.access.clone()),
            holds: Some(c.holds.clone()),
            coord: Some(c.coord),
            asleep: c.asleep.then_some(true),
            same: None,
        }
    }

    /// A renewal of `same`, unchanged.
    pub fn renewal(from: u64, until: u64, same: Cid) -> OfferBody {
        OfferBody {
            from,
            until,
            amounts: None,
            when: None,
            kinds: None,
            access: None,
            holds: None,
            coord: None,
            asleep: None,
            same: Some(same),
        }
    }

    /// The content of a full offer; `None` for a renewal.
    pub fn content(&self) -> Option<OfferContent> {
        Some(OfferContent {
            amounts: self.amounts.clone()?,
            when: self.when.clone()?,
            kinds: self.kinds.clone()?,
            access: self.access.clone()?,
            holds: self.holds.clone()?,
            coord: self.coord?,
            asleep: self.asleep.unwrap_or(false),
        })
    }

    fn check(&self) -> Result<(), String> {
        if self.until <= self.from {
            return Err("`until` is not after `from`".into());
        }
        let content_fields = [
            self.amounts.is_some(),
            self.when.is_some(),
            self.kinds.is_some(),
            self.access.is_some(),
            self.holds.is_some(),
            self.coord.is_some(),
        ];
        match self.same {
            Some(_) => {
                if content_fields.iter().any(|x| *x) || self.asleep.is_some() {
                    return Err("a renewal carries only `from`, `until` and `same`".into());
                }
            }
            None => {
                if !content_fields.iter().all(|x| *x) {
                    return Err("a full offer carries every content field".into());
                }
            }
        }
        if let Some(a) = &self.amounts {
            for name in a.keys() {
                text("amounts", name)?;
            }
        }
        if let Some(w) = &self.when
            && let Some(h) = &w.hours
        {
            for [f, t] in h {
                if *f > WEEK_MINUTES || *t > WEEK_MINUTES {
                    return Err("`hours` lies outside the week".into());
                }
                if t <= f {
                    return Err("an `hours` pair's `to` is not above its `from`".into());
                }
            }
            if h.windows(2).any(|w| w[0] >= w[1]) {
                return Err("`hours` is not sorted".into());
            }
        }
        if let Some(k) = &self.kinds {
            texts("kinds", k)?;
        }
        if let Some(a) = &self.access {
            for t in a {
                bytes_max("access", t, MAX_TEXT)?;
            }
            sorted("access", a, |t| t.to_vec())?;
        }
        if let Some(h) = &self.holds {
            for x in h {
                text("holds.id", &x.id)?;
                sorted("holds.revs", &x.revs, |r| r.to_be_bytes())?;
            }
            sorted("holds", h, |x| x.id.as_bytes().to_vec())?;
        }
        Ok(())
    }
}

/// The three levels of a cost, compared in this order.
pub mod level {
    pub const HARD: &str = "hard";
    pub const MEDIUM: &str = "medium";
    pub const SOFT: &str = "soft";
}

/// The most items of a cost function.
pub const MAX_COST_ITEMS: usize = 32;
/// The most bytes of one item's parameters.
pub const MAX_COST_PARAMS: usize = 256;
/// The most bytes of an interaction model's tables.
pub const MAX_INTERACTION_PARAMS: usize = 64 * 1024;

/// One item of a cost function: a cost term by id and `rev`, its level,
/// its weight and its parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostItem {
    pub id: String,
    pub rev: u64,
    pub level: String,
    pub weight: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Buf>,
}

/// `cost`: the collective's cost function, published by an admin. The
/// caps are the component's and no collective raises them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostBody {
    pub name: String,
    pub terms: Vec<CostItem>,
}

impl CostBody {
    fn check(&self) -> Result<(), String> {
        text("name", &self.name)?;
        if self.terms.is_empty() || self.terms.len() > MAX_COST_ITEMS {
            return Err(format!(
                "`terms` has {} items, not 1 to {MAX_COST_ITEMS}",
                self.terms.len()
            ));
        }
        for t in &self.terms {
            text("terms.id", &t.id)?;
            if ![level::HARD, level::MEDIUM, level::SOFT].contains(&t.level.as_str()) {
                return Err(format!("level `{}` is not hard, medium or soft", t.level));
            }
            if t.weight == 0 || t.weight > u64::from(u32::MAX) {
                return Err(format!("weight {} is not 1 to {}", t.weight, u32::MAX));
            }
            if let Some(p) = &t.params {
                bytes_max("terms.params", p, MAX_COST_PARAMS)?;
            }
        }
        Ok(())
    }
}

/// `interaction`: an interaction model, published by an admin: a compiled
/// form by id and `rev`, and its tuned tables.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractionBody {
    pub name: String,
    pub form: String,
    pub rev: u64,
    pub params: Buf,
}

impl InteractionBody {
    fn check(&self) -> Result<(), String> {
        text("name", &self.name)?;
        text("form", &self.form)?;
        bytes_max("params", &self.params, MAX_INTERACTION_PARAMS)
    }
}

/// Whether `kind` is accepted only from an admin, and refused at receipt
/// from anyone else (`cost`, `interaction`).
pub fn admin_only_at_receipt(kind: &str) -> bool {
    kind == kind::COST || kind == kind::INTERACTION
}

/// Why a term was raised.
pub mod cause {
    pub const FIRST: &str = "first";
    pub const HANDOVER: &str = "handover";
    pub const SILENCE: &str = "silence";
    pub const OBJECTION: &str = "objection";
}

/// `term`: the collective's term `n`, naming its coordinator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermBody {
    pub n: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<Cid>,
    pub coordinator: NodeId,
    pub cause: String,
    /// The coordinator's own offer.
    pub offer: Cid,
}

impl TermBody {
    fn check(&self) -> Result<(), String> {
        match self.cause.as_str() {
            cause::FIRST | cause::HANDOVER | cause::SILENCE | cause::OBJECTION => Ok(()),
            other => Err(format!("`cause` is `{other}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::KeypairSigner;

    fn first(s: &KeypairSigner) -> Entry {
        Entry::sign(
            s,
            kind::COLLECTIVE,
            None,
            1_000,
            &CollectiveBody {
                name: "c".into(),
                nonce: [1; 16],
                admins: vec![s.node()],
            },
        )
        .unwrap()
    }

    #[test]
    fn an_entry_round_trips_and_its_address_is_its_bytes() {
        let s = KeypairSigner::from_secret([1; 32]);
        let e = first(&s);
        assert_eq!(e.cid, Cid::of_dag_cbor(&e.bytes));
        let back = Entry::from_carried(&e.carried()).unwrap();
        assert_eq!(back, e);
        assert!(matches!(back.body, Body::Collective(_)));
    }

    #[test]
    fn a_tampered_signature_or_byte_is_refused() {
        let s = KeypairSigner::from_secret([1; 32]);
        let e = first(&s);
        let mut sig = e.sig;
        sig[0] ^= 1;
        assert_eq!(
            Entry::decode(e.bytes.clone(), sig),
            Err(EntryError::Signature)
        );
        let mut bytes = e.bytes.clone();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert!(Entry::decode(bytes, e.sig).is_err());
    }

    #[test]
    fn an_unsorted_list_is_refused() {
        let a = KeypairSigner::from_secret([1; 32]);
        let b = KeypairSigner::from_secret([2; 32]);
        let mut admins = vec![a.node(), b.node()];
        admins.sort();
        admins.reverse();
        let r = Entry::sign(
            &a,
            kind::COLLECTIVE,
            None,
            1,
            &CollectiveBody {
                name: "c".into(),
                nonce: [0; 16],
                admins,
            },
        );
        assert!(matches!(r, Err(EntryError::Body { .. })));
    }

    #[test]
    fn an_unknown_kind_is_kept_and_an_unknown_key_is_re_emitted() {
        let s = KeypairSigner::from_secret([1; 32]);
        let c = first(&s);
        #[derive(Serialize)]
        struct Odd {
            whatever: u64,
        }
        let e = Entry::sign(&s, "x.test.thing", Some(c.cid), 5, &Odd { whatever: 3 }).unwrap();
        assert_eq!(e.body, Body::Other);

        // A term body with a key this build does not know: kept in the bytes.
        #[derive(Serialize)]
        struct TermPlus {
            n: u64,
            coordinator: NodeId,
            cause: String,
            offer: Cid,
            later: u64,
        }
        let t = Entry::sign(
            &s,
            kind::TERM,
            Some(c.cid),
            5,
            &TermPlus {
                n: 1,
                coordinator: s.node(),
                cause: "first".into(),
                offer: c.cid,
                later: 9,
            },
        )
        .unwrap();
        let back = Entry::from_carried(&t.carried()).unwrap();
        assert_eq!(back.bytes, t.bytes);
        assert!(matches!(back.body, Body::Term(TermBody { n: 1, .. })));
    }

    #[test]
    fn a_renewal_carries_only_its_life() {
        let s = KeypairSigner::from_secret([1; 32]);
        let c = first(&s);
        let mut bad = OfferBody::renewal(1, 2, c.cid);
        bad.coord = Some(3);
        assert!(Entry::sign(&s, kind::OFFER, Some(c.cid), 1, &bad).is_err());
        assert!(
            Entry::sign(
                &s,
                kind::OFFER,
                Some(c.cid),
                1,
                &OfferBody::renewal(1, 2, c.cid)
            )
            .is_ok()
        );
    }

    #[test]
    fn a_cost_entry_past_a_cap_or_with_a_bad_level_or_weight_is_malformed() {
        let s = KeypairSigner::from_secret([1; 32]);
        let c = first(&s);
        let item = |level: &str, weight: u64, params: usize| CostItem {
            id: "x.t.late".into(),
            rev: 1,
            level: level.into(),
            weight,
            params: (params > 0).then(|| Buf(vec![0; params])),
        };
        let mk = |terms: Vec<CostItem>| {
            Entry::sign(
                &s,
                kind::COST,
                Some(c.cid),
                1,
                &CostBody {
                    name: "f".into(),
                    terms,
                },
            )
        };
        assert!(mk(vec![item("hard", 1, 256)]).is_ok());
        assert!(mk(vec![]).is_err());
        assert!(mk(vec![item("hard", 1, 0); 33]).is_err());
        assert!(mk(vec![item("urgent", 1, 0)]).is_err());
        assert!(mk(vec![item("soft", 0, 0)]).is_err());
        assert!(mk(vec![item("soft", u64::from(u32::MAX) + 1, 0)]).is_err());
        assert!(mk(vec![item("soft", 1, 257)]).is_err());
        let ok = mk(vec![item("medium", 3, 0)]).unwrap();
        assert!(matches!(ok.body, Body::Cost(_)));
    }

    #[test]
    fn an_offers_holds_are_sorted_by_id_and_rev() {
        let s = KeypairSigner::from_secret([1; 32]);
        let c = first(&s);
        let content = |holds: Vec<Held>| OfferContent {
            amounts: Default::default(),
            when: When::default(),
            kinds: vec![],
            access: vec![],
            holds,
            coord: 1,
            asleep: false,
        };
        let h = |id: &str, revs: Vec<u64>| Held {
            id: id.into(),
            revs,
        };
        let mk = |holds| {
            Entry::sign(
                &s,
                kind::OFFER,
                Some(c.cid),
                1,
                &OfferBody::full(1, 2, &content(holds)),
            )
        };
        assert!(mk(vec![h("a", vec![1, 2]), h("b", vec![1])]).is_ok());
        assert!(mk(vec![h("b", vec![1]), h("a", vec![1])]).is_err());
        assert!(mk(vec![h("a", vec![2, 1])]).is_err());
    }

    #[test]
    fn an_offers_hours_are_sorted_pairs_with_to_above_from() {
        let s = KeypairSigner::from_secret([1; 32]);
        let c = first(&s);
        let mk = |hours: Vec<[u64; 2]>| {
            let content = OfferContent {
                amounts: Default::default(),
                when: When {
                    hours: Some(hours),
                    ..When::default()
                },
                kinds: vec![],
                access: vec![],
                holds: vec![],
                coord: 1,
                asleep: false,
            };
            Entry::sign(
                &s,
                kind::OFFER,
                Some(c.cid),
                1,
                &OfferBody::full(1, 2, &content),
            )
        };
        assert!(mk(vec![[0, 60], [120, WEEK_MINUTES]]).is_ok());
        assert!(mk(vec![[60, 60]]).is_err(), "an empty pair");
        assert!(mk(vec![[90, 60]]).is_err(), "`to` below `from`");
        assert!(mk(vec![[120, 180], [0, 60]]).is_err(), "unsorted");
        assert!(mk(vec![[0, 60], [0, 60]]).is_err(), "a repeated pair");
        assert!(mk(vec![[0, WEEK_MINUTES + 1]]).is_err(), "past the week");
    }

    #[test]
    fn an_oversized_entry_is_refused() {
        assert_eq!(
            Entry::decode(vec![0; MAX_ENTRY_BYTES + 1], [0; 64]),
            Err(EntryError::TooLarge(MAX_ENTRY_BYTES + 1))
        );
    }
}
