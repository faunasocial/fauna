//! Sealing to the collective's members: the epoch key, the sealed frame, the
//! address tag, and the `key` and `key_want` messages
//! (`docs/goal/architecture/collective.md` § Access and privacy; § The build
//! design → *The wire*, "Sealing", "The epoch key and its wrap" and "What a
//! relay learns, exactly").
//!
//! A sealed message is the canonical map `{kind, from, to?, at, epoch, body}`,
//! signed over its address like an entry; what is encrypted is `{bytes, sig}`
//! with ONE byte in front counting the zero bytes of padding behind it (0 to
//! 63), so that the whole is a multiple of 64, under the epoch key with a
//! random 12-byte nonce, the associated data being the frame's map without
//! `nonce` and `ct`. A frame's own `to` is the addressee's address tag under
//! the epoch key, never its node key. A relay sees the collective's id, a
//! tag, the shape, the rounded length.

use std::collections::BTreeMap;

use crate::bytes::{Buf, Fixed};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead, aead::Payload};
use fauna_cbor::Cid;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};

use crate::entry::{Carried, MAX_ENTRY_BYTES};
use crate::id::{Entropy, NodeId, Signer, verify};
use crate::link::{Wire, msg};

/// The wrap context of an epoch key.
pub const EPOCH_CONTEXT: &str = "fauna.collective.epoch.v1";
/// The wrap context of a `key_want`.
pub const KEYWANT_CONTEXT: &str = "fauna.collective.keywant.v1";
/// The derivation context of the address tag's key.
pub const TAG_CONTEXT: &str = "fauna.collective.to.v1";
/// The kind of the signed map inside a `key` message's proof.
pub const EPOCH_PROOF_KIND: &str = "epoch";
/// Plaintext is padded to a multiple of this.
pub const PAD: usize = 64;
/// The largest plaintext sealed: the wire table's largest message, an
/// `entries` message carrying one entry of [`MAX_ENTRY_BYTES`], with room for
/// the two signed maps around it.
pub const MAX_PLAINTEXT: usize = MAX_ENTRY_BYTES + 4096;
/// A key is rotated after this many frames under it.
pub const ROTATE_AFTER_FRAMES: u64 = 1 << 30;
/// The most wraps one `key` message carries.
pub const MAX_WRAPS: usize = 512;
/// The length of one wrap.
pub const WRAP_BYTES: usize = 92;
/// An address tag: the first 16 bytes of a keyed hash.
pub type Tag = [u8; 16];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SealError {
    #[error("no epoch key opens the frame")]
    NoKey,
    #[error("the sealed message is malformed: {0}")]
    Malformed(String),
    #[error("the inner signature does not verify")]
    Signature,
    #[error("the inner epoch {inner} is not the key's {key}")]
    Epoch { inner: u64, key: u64 },
    #[error("plaintext of {0} bytes is over the largest message the wire carries")]
    TooLarge(usize),
    #[error("encode failed: {0}")]
    Encode(String),
}

/// One epoch key: its number, its 32 bytes, who made it, for which roster,
/// when.
#[derive(Clone, PartialEq, Eq)]
pub struct EpochKey {
    pub n: u64,
    pub key: [u8; 32],
    pub author: NodeId,
    pub roster: Cid,
    pub at: u64,
}

impl std::fmt::Debug for EpochKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EpochKey")
            .field("n", &self.n)
            .field("author", &self.author)
            .finish()
    }
}

impl EpochKey {
    /// `node`'s address tag under this key: the first 16 bytes of
    /// `blake3::keyed_hash(blake3::derive_key(TAG_CONTEXT, key), node)`.
    pub fn tag(&self, node: &NodeId) -> Tag {
        address_tag(&self.key, node)
    }
}

/// The address tag of `node` under the epoch key `key`.
pub fn address_tag(key: &[u8; 32], node: &NodeId) -> Tag {
    let k = blake3::derive_key(TAG_CONTEXT, key);
    let h = blake3::keyed_hash(&k, &node.0);
    let mut t = [0u8; 16];
    t.copy_from_slice(&h.as_bytes()[..16]);
    t
}

/// The epoch keys a node keeps: the newest two. The highest epoch stands; on
/// a tie the lower author key.
#[derive(Clone, Debug, Default)]
pub struct Keys {
    keys: BTreeMap<u64, EpochKey>,
}

impl Keys {
    /// Take `k` if it is among the newest two and wins its number; returns
    /// whether it was taken.
    pub fn take(&mut self, k: EpochKey) -> bool {
        if let Some(have) = self.keys.get(&k.n)
            && (have.author <= k.author)
        {
            return false;
        }
        if self.keys.len() >= 2 && self.keys.keys().next().is_some_and(|lo| k.n < *lo) {
            return false;
        }
        self.keys.insert(k.n, k);
        while self.keys.len() > 2 {
            let lo = *self.keys.keys().next().expect("non-empty");
            self.keys.remove(&lo);
        }
        true
    }

    pub fn newest(&self) -> Option<&EpochKey> {
        self.keys.values().next_back()
    }

    /// Newest first.
    pub fn iter(&self) -> impl Iterator<Item = &EpochKey> {
        self.keys.values().rev()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// `node`'s tags under each key held, newest first: the tags a frame to
    /// it may carry.
    pub fn tags_of(&self, node: &NodeId) -> Vec<Tag> {
        self.iter().map(|k| k.tag(node)).collect()
    }
}

/// The outer `frame` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub collective: Cid,
    /// The addressee's address tag, on a link to the collective.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Fixed<16>>,
    #[serde(with = "crate::bytes::array")]
    pub nonce: [u8; 12],
    pub ct: Buf,
}

#[derive(Serialize)]
struct Aad<'a> {
    collective: &'a Cid,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: &'a Option<Fixed<16>>,
}

#[derive(Serialize)]
struct InnerOut<'a, B: Serialize> {
    kind: &'a str,
    from: NodeId,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<NodeId>,
    at: u64,
    epoch: u64,
    body: &'a B,
}

#[derive(Deserialize)]
struct InnerHead {
    kind: String,
    from: NodeId,
    #[serde(default)]
    to: Option<NodeId>,
    at: u64,
    epoch: u64,
    #[allow(dead_code)]
    body: IgnoredAny,
}

#[derive(Deserialize)]
struct BodyOnly<B> {
    body: B,
}

/// A sealed message opened and its signature checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub kind: String,
    pub from: NodeId,
    /// The one node it is for, from inside the seal.
    pub to: Option<NodeId>,
    pub at: u64,
    pub epoch: u64,
    inner: Vec<u8>,
}

impl Opened {
    /// The body, decoded as the kind's struct.
    pub fn body<B: DeserializeOwned>(&self) -> Result<B, SealError> {
        fauna_cbor::decode_strict::<BodyOnly<B>>(&self.inner)
            .map(|b| b.body)
            .map_err(|e| SealError::Malformed(e.to_string()))
    }
}

fn enc<T: Serialize>(v: &T) -> Result<Vec<u8>, SealError> {
    fauna_cbor::encode_canonical(v).map_err(|e| SealError::Encode(e.to_string()))
}

/// Sign `bytes` (a canonical map) and return its `{bytes, sig}` encoding.
fn carried(signer: &dyn Signer, bytes: Vec<u8>) -> Result<Vec<u8>, SealError> {
    let cid = Cid::of_dag_cbor(&bytes);
    let sig = signer.sign(&cid);
    enc(&Carried {
        bytes: Buf::from(bytes),
        sig,
    })
}

/// Open `{bytes, sig}`: the signed map's bytes and its signer, the signature
/// checked against `from` as the map names it.
fn open_carried<H: DeserializeOwned>(
    plain: &[u8],
    from: impl Fn(&H) -> NodeId,
) -> Result<(H, Vec<u8>), SealError> {
    let c: Carried =
        fauna_cbor::decode_strict(plain).map_err(|e| SealError::Malformed(e.to_string()))?;
    let head: H =
        fauna_cbor::decode_strict(&c.bytes).map_err(|e| SealError::Malformed(e.to_string()))?;
    if !verify(&from(&head), &Cid::of_dag_cbor(&c.bytes), &c.sig) {
        return Err(SealError::Signature);
    }
    Ok((head, c.bytes.into_vec()))
}

/// The plaintext with its count byte in front and its zero padding behind.
pub fn pad(plain: &[u8]) -> Result<Vec<u8>, SealError> {
    if plain.len() > MAX_PLAINTEXT {
        return Err(SealError::TooLarge(plain.len()));
    }
    let total = (plain.len() + 1).div_ceil(PAD) * PAD;
    let count = total - 1 - plain.len();
    let mut out = Vec::with_capacity(total);
    out.push(u8::try_from(count).expect("under 64"));
    out.extend_from_slice(plain);
    out.resize(total, 0);
    Ok(out)
}

/// The plaintext of a padded message: refused when the count is over 63, the
/// length is not a multiple of 64, or a padding byte is not zero.
pub fn unpad(padded: &[u8]) -> Result<&[u8], SealError> {
    if padded.is_empty() || !padded.len().is_multiple_of(PAD) {
        return Err(SealError::Malformed("padded length".into()));
    }
    let count = usize::from(padded[0]);
    if count >= PAD {
        return Err(SealError::Malformed("padding count".into()));
    }
    let end = padded.len() - count;
    if end < 1 {
        return Err(SealError::Malformed("padding count".into()));
    }
    if padded[end..].iter().any(|b| *b != 0) {
        return Err(SealError::Malformed("padding".into()));
    }
    Ok(&padded[1..end])
}

/// Seal a message of `kind` under `key` and return the wire bytes of its
/// `frame`. `to` is the one node it is for, sealed inside; `tagged` puts that
/// node's address tag on the frame, for a link to the collective.
#[allow(clippy::too_many_arguments)]
pub fn seal<B: Serialize>(
    signer: &dyn Signer,
    entropy: &mut dyn Entropy,
    key: &EpochKey,
    collective: Cid,
    to: Option<NodeId>,
    tagged: bool,
    kind: &str,
    at: u64,
    body: &B,
) -> Result<Vec<u8>, SealError> {
    let inner = enc(&InnerOut {
        kind,
        from: signer.node(),
        to,
        at,
        epoch: key.n,
        body,
    })?;
    let plain = pad(&carried(signer, inner)?)?;
    let tag = to.filter(|_| tagged).map(|n| Fixed(key.tag(&n)));
    let mut nonce = [0u8; 12];
    entropy.fill(&mut nonce);
    let aad = enc(&Aad {
        collective: &collective,
        to: &tag,
    })?;
    let ct = ChaCha20Poly1305::new((&key.key).into())
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &plain,
                aad: &aad,
            },
        )
        .map_err(|_| SealError::Encode("aead".into()))?;
    Wire::encode(
        msg::FRAME,
        &Frame {
            collective,
            to: tag,
            nonce,
            ct: Buf::from(ct),
        },
    )
    .map_err(SealError::Encode)
}

/// Open a frame with the newest key, then the one before it. Whether the
/// frame's tag and the sealed `to` are the receiver's is the caller's.
pub fn open(frame: &Frame, keys: &Keys) -> Result<Opened, SealError> {
    let aad = enc(&Aad {
        collective: &frame.collective,
        to: &frame.to,
    })?;
    for k in keys.iter() {
        let Ok(padded) = ChaCha20Poly1305::new((&k.key).into()).decrypt(
            Nonce::from_slice(&frame.nonce),
            Payload {
                msg: &frame.ct,
                aad: &aad,
            },
        ) else {
            continue;
        };
        let (head, inner) = open_carried(unpad(&padded)?, |h: &InnerHead| h.from)?;
        if head.epoch != k.n {
            return Err(SealError::Epoch {
                inner: head.epoch,
                key: k.n,
            });
        }
        return Ok(Opened {
            kind: head.kind,
            from: head.from,
            to: head.to,
            at: head.at,
            epoch: head.epoch,
            inner,
        });
    }
    Err(SealError::NoKey)
}

/// The outer `key` body: it names nobody.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyMsg {
    pub collective: Cid,
    /// One 92-byte wrap per member it is for, sorted bytewise.
    pub wraps: Vec<Buf>,
    pub proof: Buf,
}

/// The outer `key_want` body: it names nobody either.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyWant {
    pub collective: Cid,
    pub wrap: Buf,
}

/// The signed map inside a `key` proof: `{kind: "epoch", from, at, n,
/// roster}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochProof {
    pub kind: String,
    pub from: NodeId,
    pub at: u64,
    pub n: u64,
    pub roster: Cid,
}

fn wrap_to(
    entropy: &mut dyn Entropy,
    context: &str,
    to: &NodeId,
    key: &[u8; 32],
) -> Option<[u8; WRAP_BYTES]> {
    let pk = fauna_core::keywrap::x25519_public_of(&to.0)?;
    let mut eph = [0u8; 32];
    entropy.fill(&mut eph);
    let mut nonce = [0u8; 12];
    entropy.fill(&mut nonce);
    Some(fauna_core::keywrap::wrap_key(context, &pk, key, eph, nonce))
}

/// The `key` messages carrying `key` to each of `to`: one wrap a member, at
/// most [`MAX_WRAPS`] a message, each message whole in itself. A member
/// whose key is not a valid key gets no wrap.
pub fn make_key(
    signer: &dyn Signer,
    entropy: &mut dyn Entropy,
    key: &EpochKey,
    collective: Cid,
    to: &[NodeId],
    at: u64,
) -> Result<Vec<Vec<u8>>, SealError> {
    let mut wraps: Vec<Vec<u8>> = to
        .iter()
        .filter_map(|n| wrap_to(entropy, EPOCH_CONTEXT, n, &key.key))
        .map(|w| w.to_vec())
        .collect();
    if wraps.is_empty() {
        return Ok(Vec::new());
    }
    let proof_plain = carried(
        signer,
        enc(&EpochProof {
            kind: EPOCH_PROOF_KIND.into(),
            from: signer.node(),
            at,
            n: key.n,
            roster: key.roster,
        })?,
    )?;
    let mut out = Vec::new();
    for chunk in wraps.chunks_mut(MAX_WRAPS) {
        chunk.sort();
        let mut nonce = [0u8; 12];
        entropy.fill(&mut nonce);
        let ct = ChaCha20Poly1305::new((&key.key).into())
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &proof_plain,
                    aad: collective.as_bytes(),
                },
            )
            .map_err(|_| SealError::Encode("aead".into()))?;
        let mut proof = nonce.to_vec();
        proof.extend_from_slice(&ct);
        out.push(
            Wire::encode(
                msg::KEY,
                &KeyMsg {
                    collective,
                    wraps: chunk.iter().map(|w| Buf::from(w.clone())).collect(),
                    proof: Buf::from(proof),
                },
            )
            .map_err(SealError::Encode)?,
        );
    }
    Ok(out)
}

/// Open a `key` message: try each wrap until one opens, then read the proof.
/// Returns the key, who made it, for which roster; `NoKey` when no wrap is
/// this node's. Whether its author may make it is the caller's judgement.
pub fn open_key_msg(signer: &dyn Signer, m: &KeyMsg) -> Result<EpochKey, SealError> {
    if m.wraps.is_empty()
        || m.wraps.len() > MAX_WRAPS
        || m.wraps.iter().any(|w| w.len() != WRAP_BYTES)
        || m.wraps.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(SealError::Malformed("wraps".into()));
    }
    let key = m
        .wraps
        .iter()
        .find_map(|w| signer.open_wrap(EPOCH_CONTEXT, w))
        .ok_or(SealError::NoKey)?;
    if m.proof.len() < 12 {
        return Err(SealError::Malformed("proof".into()));
    }
    let plain = ChaCha20Poly1305::new((&key).into())
        .decrypt(
            Nonce::from_slice(&m.proof[..12]),
            Payload {
                msg: &m.proof[12..],
                aad: m.collective.as_bytes(),
            },
        )
        .map_err(|_| SealError::Malformed("proof".into()))?;
    let (p, _) = open_carried(&plain, |p: &EpochProof| p.from)?;
    if p.kind != EPOCH_PROOF_KIND {
        return Err(SealError::Malformed("proof kind".into()));
    }
    Ok(EpochKey {
        n: p.n,
        key,
        author: p.from,
        roster: p.roster,
        at: p.at,
    })
}

/// A `key_want` from this node, its own key wrapped to `to`.
pub fn make_key_want(
    signer: &dyn Signer,
    entropy: &mut dyn Entropy,
    collective: Cid,
    to: NodeId,
) -> Result<Option<Vec<u8>>, SealError> {
    let Some(wrap) = wrap_to(entropy, KEYWANT_CONTEXT, &to, &signer.node().0) else {
        return Ok(None);
    };
    Wire::encode(
        msg::KEY_WANT,
        &KeyWant {
            collective,
            wrap: Buf::from(wrap.to_vec()),
        },
    )
    .map(Some)
    .map_err(SealError::Encode)
}

/// The asker of a `key_want`, when its wrap is to this node.
pub fn open_key_want(signer: &dyn Signer, m: &KeyWant) -> Option<NodeId> {
    signer.open_wrap(KEYWANT_CONTEXT, &m.wrap).map(NodeId)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::Carried;
    use crate::id::{KeypairSigner, SeededEntropy};
    use crate::link::Entries;

    fn key(n: u64, author: &KeypairSigner) -> EpochKey {
        EpochKey {
            n,
            key: [n as u8; 32],
            author: author.node(),
            roster: Cid::of_raw(b"r"),
            at: 0,
        }
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Ping {
        x: u64,
    }

    fn frame_of(bytes: &[u8]) -> Frame {
        let w = Wire::decode(bytes).unwrap();
        assert_eq!(w.kind, msg::FRAME);
        w.body().unwrap()
    }

    #[test]
    fn a_frame_opens_under_its_key_and_carries_its_signer() {
        let a = KeypairSigner::from_secret([1; 32]);
        let mut ent = SeededEntropy::new(b"t");
        let mut keys = Keys::default();
        keys.take(key(1, &a));
        let c = Cid::of_raw(b"c");
        let bytes = seal(
            &a,
            &mut ent,
            &key(1, &a),
            c,
            None,
            false,
            "x",
            7,
            &Ping { x: 3 },
        )
        .unwrap();
        let o = open(&frame_of(&bytes), &keys).unwrap();
        assert_eq!(
            (o.kind.as_str(), o.from, o.to, o.at, o.epoch),
            ("x", a.node(), None, 7, 1)
        );
        assert_eq!(o.body::<Ping>().unwrap(), Ping { x: 3 });
        assert_eq!(
            open(&frame_of(&bytes), &Keys::default()),
            Err(SealError::NoKey)
        );
    }

    #[test]
    fn the_addressee_is_sealed_inside_and_tagged_outside() {
        let a = KeypairSigner::from_secret([1; 32]);
        let b = KeypairSigner::from_secret([2; 32]);
        let mut ent = SeededEntropy::new(b"t");
        let mut keys = Keys::default();
        keys.take(key(1, &a));
        let c = Cid::of_raw(b"c");
        let k = key(1, &a);
        let direct = seal(
            &a,
            &mut ent,
            &k,
            c,
            Some(b.node()),
            false,
            "x",
            7,
            &Ping { x: 1 },
        )
        .unwrap();
        let f = frame_of(&direct);
        assert_eq!(f.to, None, "a link to one node carries no tag");
        assert_eq!(open(&f, &keys).unwrap().to, Some(b.node()));

        let relayed = seal(
            &a,
            &mut ent,
            &k,
            c,
            Some(b.node()),
            true,
            "x",
            7,
            &Ping { x: 1 },
        )
        .unwrap();
        let f = frame_of(&relayed);
        assert_eq!(f.to, Some(Fixed(k.tag(&b.node()))));
        assert_ne!(k.tag(&b.node()), k.tag(&a.node()));
        assert_ne!(
            k.tag(&b.node()),
            key(2, &a).tag(&b.node()),
            "a tag is the epoch's"
        );
        assert!(
            !relayed.windows(32).any(|w| w == b.node().0),
            "the addressee's key is not on the frame"
        );
        assert_eq!(open(&f, &keys).unwrap().to, Some(b.node()));
        // The tag is bound: changing it fails the associated data.
        let mut moved = f.clone();
        moved.to = Some(Fixed(k.tag(&a.node())));
        assert_eq!(open(&moved, &keys), Err(SealError::NoKey));
    }

    #[test]
    fn the_ciphertext_length_is_rounded_to_64() {
        let a = KeypairSigner::from_secret([1; 32]);
        let mut ent = SeededEntropy::new(b"t");
        let c = Cid::of_raw(b"c");
        let lens: Vec<usize> = (0..40u64)
            .map(|x| {
                let b = seal(
                    &a,
                    &mut ent,
                    &key(1, &a),
                    c,
                    None,
                    false,
                    "x",
                    7,
                    &Ping { x },
                )
                .unwrap();
                frame_of(&b).ct.len()
            })
            .collect();
        assert!(lens.iter().all(|l| (l - 16) % PAD == 0));
        assert!(lens.windows(2).all(|w| w[0] == w[1]));
    }

    #[test]
    fn the_count_byte_pads_every_length_and_unpads_exactly() {
        for n in 0..300usize {
            let plain: Vec<u8> = (0..n).map(|i| (i % 251) as u8 + 1).collect();
            let p = pad(&plain).unwrap();
            assert_eq!(p.len() % PAD, 0);
            assert!(
                p.len() - plain.len() <= PAD,
                "at most one block of overhead"
            );
            assert_eq!(unpad(&p).unwrap(), plain.as_slice());
        }
        assert_eq!(
            pad(&vec![0; MAX_PLAINTEXT + 1]),
            Err(SealError::TooLarge(MAX_PLAINTEXT + 1))
        );
    }

    #[test]
    fn a_bad_count_length_or_padding_is_refused() {
        let p = pad(b"hello").unwrap();
        assert_eq!(p.len(), 64);
        let mut over = p.clone();
        over[0] = 64;
        assert!(
            matches!(unpad(&over), Err(SealError::Malformed(_))),
            "count over 63"
        );
        assert!(
            matches!(unpad(&p[..63]), Err(SealError::Malformed(_))),
            "not a multiple of 64"
        );
        assert!(matches!(unpad(&[]), Err(SealError::Malformed(_))));
        let mut dirty = p.clone();
        *dirty.last_mut().unwrap() = 1;
        assert!(
            matches!(unpad(&dirty), Err(SealError::Malformed(_))),
            "non-zero padding"
        );
    }

    #[test]
    fn an_entries_message_with_one_256_kib_entry_seals_and_opens() {
        let a = KeypairSigner::from_secret([1; 32]);
        let mut ent = SeededEntropy::new(b"big");
        let mut keys = Keys::default();
        keys.take(key(1, &a));
        let c = Cid::of_raw(b"c");
        let m = Entries {
            entries: vec![Carried {
                bytes: Buf(vec![0x5a; MAX_ENTRY_BYTES]),
                sig: [3; 64],
            }],
        };
        let bytes = seal(
            &a,
            &mut ent,
            &key(1, &a),
            c,
            None,
            false,
            msg::ENTRIES,
            9,
            &m,
        )
        .unwrap();
        let f = frame_of(&bytes);
        assert!(f.ct.len() > u16::MAX as usize);
        let o = open(&f, &keys).unwrap();
        assert_eq!(o.body::<Entries>().unwrap(), m);
    }

    #[test]
    fn keys_keep_the_newest_two_and_a_tie_goes_to_the_lower_author() {
        let a = KeypairSigner::from_secret([1; 32]);
        let b = KeypairSigner::from_secret([2; 32]);
        let (lo, hi) = if a.node() < b.node() {
            (&a, &b)
        } else {
            (&b, &a)
        };
        let mut k = Keys::default();
        assert!(k.take(key(1, hi)));
        assert!(k.take(key(1, lo)));
        assert!(!k.take(key(1, hi)));
        assert!(k.take(key(2, hi)));
        assert!(k.take(key(3, hi)));
        assert!(!k.take(key(1, lo)));
        assert_eq!(k.iter().map(|x| x.n).collect::<Vec<_>>(), vec![3, 2]);
    }

    #[test]
    fn a_key_names_nobody_opens_for_each_member_and_proves_its_author() {
        let a = KeypairSigner::from_secret([1; 32]);
        let b = KeypairSigner::from_secret([2; 32]);
        let c = KeypairSigner::from_secret([3; 32]);
        let d = KeypairSigner::from_secret([4; 32]);
        let mut ent = SeededEntropy::new(b"k");
        let col = Cid::of_raw(b"c");
        let msgs = make_key(&a, &mut ent, &key(4, &a), col, &[b.node(), c.node()], 9).unwrap();
        assert_eq!(msgs.len(), 1);
        let bytes = &msgs[0];
        for n in [&a, &b, &c, &d] {
            assert!(
                !bytes.windows(32).any(|w| w == n.node().0),
                "no node key is on a key message"
            );
        }
        let m: KeyMsg = Wire::decode(bytes).unwrap().body().unwrap();
        assert_eq!(m.wraps.len(), 2);
        assert!(m.wraps[0] < m.wraps[1], "wraps are sorted");
        for r in [&b, &c] {
            let got = open_key_msg(r, &m).unwrap();
            assert_eq!(
                (got.n, got.key, got.author, got.at),
                (4, [4; 32], a.node(), 9)
            );
        }
        assert_eq!(open_key_msg(&d, &m), Err(SealError::NoKey));
        // The proof is bound to the collective.
        let mut other = m.clone();
        other.collective = Cid::of_raw(b"other");
        assert!(matches!(
            open_key_msg(&b, &other),
            Err(SealError::Malformed(_))
        ));
        let mut unsorted = m.clone();
        unsorted.wraps.reverse();
        assert!(matches!(
            open_key_msg(&b, &unsorted),
            Err(SealError::Malformed(_))
        ));

        let want = make_key_want(&b, &mut ent, col, a.node()).unwrap().unwrap();
        assert!(!want.windows(32).any(|w| w == b.node().0 || w == a.node().0));
        let kw: KeyWant = Wire::decode(&want).unwrap().body().unwrap();
        assert_eq!(open_key_want(&a, &kw), Some(b.node()));
        assert_eq!(open_key_want(&c, &kw), None);
    }

    #[test]
    fn a_key_for_more_than_512_members_is_several_whole_messages() {
        let a = KeypairSigner::from_secret([1; 32]);
        let mut ent = SeededEntropy::new(b"many");
        let col = Cid::of_raw(b"c");
        let members: Vec<KeypairSigner> = (0..513u32)
            .map(|i| {
                let mut s = [9u8; 32];
                s[..4].copy_from_slice(&i.to_le_bytes());
                KeypairSigner::from_secret(s)
            })
            .collect();
        let ids: Vec<NodeId> = members.iter().map(|m| m.node()).collect();
        let msgs = make_key(&a, &mut ent, &key(2, &a), col, &ids, 1).unwrap();
        assert_eq!(msgs.len(), 2);
        let last: KeyMsg = Wire::decode(&msgs[1]).unwrap().body().unwrap();
        assert_eq!(last.wraps.len(), 1);
        assert_eq!(open_key_msg(&members[512], &last).unwrap().n, 2);
    }
}
