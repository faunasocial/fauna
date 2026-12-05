//! Links and the message kinds (`docs/goal/architecture/collective.md` § The
//! link; § The build design → *The crate*, "The node never sends"; *The
//! wire*).
//!
//! A link delivers a message to a node's key or to the collective and nothing
//! more is asked of it — not order, not delivery, not a direction. The node
//! emits `Output::Send` and never calls a link; the [`Link`] trait is the
//! shape a host gives each transport, and [`Hub`] carries out the sends.
//!
//! On the wire every message is the canonical map `{kind, body}`, `kind`
//! one of [`msg`]. The ten kinds are constants here and their bodies structs
//! here, but for `report` and `report_sync`, whose bodies are the measurer's
//! ([`crate::measure::Report`], [`crate::measure::ReportSync`]); no nest
//! serves one until a host binds a link to it.

use std::collections::BTreeMap;

use fauna_cbor::Cid;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};

use crate::entry::Carried;
use crate::id::NodeId;
use crate::record::Fingerprint;

pub mod sim;

/// The ten message kinds.
pub mod msg {
    pub const FRAME: &str = "fauna.collective.frame";
    pub const KEY: &str = "fauna.collective.key";
    pub const KEY_WANT: &str = "fauna.collective.key_want";
    pub const HELLO: &str = "fauna.collective.hello";
    pub const HAVE: &str = "fauna.collective.have";
    pub const WANT: &str = "fauna.collective.want";
    pub const ENTRIES: &str = "fauna.collective.entries";
    pub const REPORT: &str = "fauna.collective.report";
    pub const REPORT_SYNC: &str = "fauna.collective.report_sync";
    pub const PLAN_ACK: &str = "fauna.collective.plan_ack";
    /// The three shapes a carrier sees unsealed.
    pub const UNSEALED: [&str; 3] = [FRAME, KEY, KEY_WANT];
}

/// The most bytes of entries in one `entries` message, unless one entry
/// alone is larger.
pub const MAX_ENTRIES_BYTES: usize = 64 * 1024;

/// A link, by the number its host chose.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct LinkId(pub u32);

/// Where a message goes: one node, or every member.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Dest {
    Node(NodeId),
    Collective,
}

/// What a link joins: the node at its far end or the collective, and whether
/// a third party carries the frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Reach {
    pub to: Dest,
    pub direct: bool,
}

/// The two speeds of traffic.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Speed {
    Record,
    Report,
}

/// A host's transport for one link.
pub trait Link {
    fn send(&mut self, to: &Dest, speed: Speed, frame: &[u8]);
}

/// A host's links by id; carries out `Output::Send`.
#[derive(Default)]
pub struct Hub {
    links: BTreeMap<LinkId, Box<dyn Link>>,
}

impl Hub {
    pub fn add(&mut self, id: LinkId, link: Box<dyn Link>) {
        self.links.insert(id, link);
    }

    pub fn remove(&mut self, id: LinkId) {
        self.links.remove(&id);
    }

    /// Carry out one send; a send on a link the hub does not hold is dropped,
    /// as a link may drop anything.
    pub fn send(&mut self, link: LinkId, to: &Dest, speed: Speed, frame: &[u8]) {
        if let Some(l) = self.links.get_mut(&link) {
            l.send(to, speed, frame);
        }
    }
}

/// A message on the wire: `{kind, body}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wire {
    pub kind: String,
    raw: Vec<u8>,
}

#[derive(Serialize)]
struct WireOut<'a, B: Serialize> {
    kind: &'a str,
    body: &'a B,
}

#[derive(Deserialize)]
struct WireHead {
    kind: String,
    #[allow(dead_code)]
    body: IgnoredAny,
}

#[derive(Deserialize)]
struct BodyOnly<B> {
    body: B,
}

impl Wire {
    pub fn encode<B: Serialize>(kind: &str, body: &B) -> Result<Vec<u8>, String> {
        fauna_cbor::encode_canonical(&WireOut { kind, body }).map_err(|e| e.to_string())
    }

    pub fn decode(bytes: &[u8]) -> Result<Wire, String> {
        let h: WireHead = fauna_cbor::decode_strict(bytes).map_err(|e| e.to_string())?;
        Ok(Wire {
            kind: h.kind,
            raw: bytes.to_vec(),
        })
    }

    pub fn body<B: DeserializeOwned>(&self) -> Result<B, String> {
        fauna_cbor::decode_strict::<BodyOnly<B>>(&self.raw)
            .map(|b| b.body)
            .map_err(|e| e.to_string())
    }
}

// ---- sealed message bodies ----

/// One author's fingerprint in a `hello`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByAuthor {
    pub node: NodeId,
    pub n: u64,
    #[serde(with = "crate::bytes::array")]
    pub x: [u8; 32],
}

/// One day's fingerprint in a `have`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByDay {
    pub day: u64,
    pub n: u64,
    #[serde(with = "crate::bytes::array")]
    pub x: [u8; 32],
}

/// `hello`: the sender's present day and the fingerprint of its spread set,
/// whole and per author.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub day: u64,
    pub all: Fingerprint,
    pub by: Vec<ByAuthor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<Cid>,
    pub plans: BTreeMap<String, Cid>,
    pub epoch: u64,
    /// The sender has sealed 2^30 frames under that epoch's key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent: Option<bool>,
    #[serde(with = "crate::bytes::array")]
    pub table: [u8; 8],
}

/// `have`: per-day fingerprints of one author (`days`), or the addresses of
/// one day (`day` + `cids`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Have {
    pub author: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<ByDay>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cids: Option<Vec<Cid>>,
}

/// `want`: addresses asked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Want {
    pub cids: Vec<Cid>,
}

/// `entries`: entries as carried.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entries {
    pub entries: Vec<Carried>,
}

/// `plan_ack`: a node's verdict on a plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanAck {
    pub plan: Cid,
    pub verdict: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wire_message_round_trips_by_kind() {
        let b = Wire::encode(
            msg::WANT,
            &Want {
                cids: vec![Cid::of_raw(b"a")],
            },
        )
        .unwrap();
        let w = Wire::decode(&b).unwrap();
        assert_eq!(w.kind, msg::WANT);
        assert_eq!(w.body::<Want>().unwrap().cids, vec![Cid::of_raw(b"a")]);
    }
}
