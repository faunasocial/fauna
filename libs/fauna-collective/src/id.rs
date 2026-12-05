//! Identities and the host traits every part needs
//! (`docs/goal/architecture/collective.md` § The build design → *The crate*).

use fauna_cbor::Cid;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A node: an Ed25519 public key, 32 bytes, encoded as a byte string of
/// exactly 32 bytes. Ordered bytewise, which is the key order every rule of
/// the collective uses ("ties broken by key", "the lower key").
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub [u8; 32]);

impl NodeId {
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NodeId(")?;
        for b in &self.0[..4] {
            write!(f, "{b:02x}")?;
        }
        write!(f, "…)")
    }
}

impl Serialize for NodeId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.0)
    }
}

impl<'de> Deserialize<'de> for NodeId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::bytes::array::deserialize(d).map(NodeId)
    }
}

/// A collective: the content address of its first entry.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct CollectiveId(pub Cid);

/// The host's signing key. The host holds the secret; the node only asks.
pub trait Signer {
    /// This node's public key.
    fn node(&self) -> NodeId;
    /// The Ed25519 signature over the address's 36 bytes.
    fn sign(&self, cid: &Cid) -> [u8; 64];
    /// Open a key wrap addressed to this node's key under `context`
    /// (`fauna_core::keywrap::open_key` with the X25519 form of the node key).
    fn open_wrap(&self, context: &str, wrap: &[u8]) -> Option<[u8; 32]>;
}

/// The host's random source. The node draws nothing from anywhere else.
pub trait Entropy {
    fn fill(&mut self, out: &mut [u8]);
}

/// A [`Signer`] over a key the host holds in memory, through the workspace's
/// own keypair type.
pub struct KeypairSigner(pub fauna_core::identity::ActorKeypair);

impl KeypairSigner {
    pub fn from_secret(secret: [u8; 32]) -> Self {
        Self(fauna_core::identity::ActorKeypair::from_secret(secret))
    }
}

impl Signer for KeypairSigner {
    fn node(&self) -> NodeId {
        NodeId(self.0.actor_id().0)
    }
    fn sign(&self, cid: &Cid) -> [u8; 64] {
        self.0.sign_detached(cid.as_bytes())
    }
    fn open_wrap(&self, context: &str, wrap: &[u8]) -> Option<[u8; 32]> {
        fauna_core::keywrap::open_key(context, &self.0.to_x25519_secret(), wrap).ok()
    }
}

/// The strict signature check every signature of the collective takes:
/// `verify_strict` with the weak-key refusal.
pub fn verify(node: &NodeId, cid: &Cid, sig: &[u8; 64]) -> bool {
    fauna_core::identity::verify_detached(&node.0, cid.as_bytes(), sig)
}

/// A deterministic [`Entropy`] for tests and simulations: BLAKE3 in XOF mode
/// over a seed.
pub struct SeededEntropy {
    reader: blake3::OutputReader,
}

impl SeededEntropy {
    pub fn new(seed: &[u8]) -> Self {
        let mut h = blake3::Hasher::new_derive_key("fauna.collective.test-entropy.v1");
        h.update(seed);
        Self {
            reader: h.finalize_xof(),
        }
    }
}

impl Entropy for SeededEntropy {
    fn fill(&mut self, out: &mut [u8]) {
        self.reader.fill(out);
    }
}
