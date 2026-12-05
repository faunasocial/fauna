//! Byte strings, written as CBOR byte strings (never arrays of integers)
//! with no dependency beyond serde (`docs/goal/architecture/serialization.md`
//! § Canonical IPLD dag-cbor, "Fixed-size byte arrays" and "Variable-length
//! byte fields").

use serde::de::{Error, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

struct BytesVisitor;

impl<'de> Visitor<'de> for BytesVisitor {
    type Value = Vec<u8>;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a byte string")
    }
    fn visit_bytes<E: Error>(self, v: &[u8]) -> Result<Vec<u8>, E> {
        Ok(v.to_vec())
    }
    fn visit_byte_buf<E: Error>(self, v: Vec<u8>) -> Result<Vec<u8>, E> {
        Ok(v)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, _: A) -> Result<Vec<u8>, A::Error> {
        Err(A::Error::custom("an array where a byte string belongs"))
    }
}

fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    d.deserialize_bytes(BytesVisitor)
}

/// A variable-length byte string.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Buf(pub Vec<u8>);

impl Buf {
    pub fn new() -> Self {
        Buf(Vec::new())
    }
    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }
}

impl std::fmt::Debug for Buf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Buf({} bytes)", self.0.len())
    }
}

impl std::ops::Deref for Buf {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for Buf {
    fn from(v: Vec<u8>) -> Self {
        Buf(v)
    }
}

impl From<&[u8]> for Buf {
    fn from(v: &[u8]) -> Self {
        Buf(v.to_vec())
    }
}

impl Serialize for Buf {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.0)
    }
}

impl<'de> Deserialize<'de> for Buf {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        read(d).map(Buf)
    }
}

/// `#[serde(with = "crate::bytes::array")]` for a `[u8; N]`: a byte string
/// of exactly N bytes.
pub mod array {
    use super::*;

    pub fn serialize<S: Serializer, const N: usize>(v: &[u8; N], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(v)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, const N: usize>(
        d: D,
    ) -> Result<[u8; N], D::Error> {
        let v = read(d)?;
        <[u8; N]>::try_from(v.as_slice())
            .map_err(|_| D::Error::custom(format!("a byte string of {} bytes, not {N}", v.len())))
    }
}

/// A fixed-width byte string as a value: `[u8; N]` that serializes as bytes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Fixed<const N: usize>(pub [u8; N]);

impl<const N: usize> Serialize for Fixed<N> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.0)
    }
}

impl<'de, const N: usize> Deserialize<'de> for Fixed<N> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        array::deserialize(d).map(Fixed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct T {
        b: Buf,
        #[serde(with = "array")]
        a: [u8; 3],
        f: Option<Fixed<2>>,
    }

    #[test]
    fn byte_fields_encode_as_byte_strings_and_widths_are_strict() {
        let t = T {
            b: Buf(vec![1, 2]),
            a: [3, 4, 5],
            f: Some(Fixed([6, 7])),
        };
        let bytes = fauna_cbor::encode_canonical(&t).unwrap();
        assert_eq!(fauna_cbor::decode_strict::<T>(&bytes).unwrap(), t);
        // `a` as a byte string of 3: 0x43.
        assert!(bytes.windows(4).any(|w| w == [0x43, 3, 4, 5]));
        #[derive(Serialize)]
        struct Short {
            b: Buf,
            a: Buf,
            f: Option<Buf>,
        }
        let short = fauna_cbor::encode_canonical(&Short {
            b: Buf::new(),
            a: Buf(vec![1]),
            f: None,
        })
        .unwrap();
        assert!(fauna_cbor::decode_strict::<T>(&short).is_err());
    }
}
