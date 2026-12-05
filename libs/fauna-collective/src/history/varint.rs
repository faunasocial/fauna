//! The history's integer forms (`collective.md` § The history, *Integers*).
//!
//! An unsigned varint is base 128, least significant group first, the high bit
//! of a byte set when another follows, in the shortest form, at most ten
//! bytes. A signed value is written as the unsigned varint of its zigzag form.

use super::HistoryError;

/// Appends `v` as an unsigned varint.
pub fn put_u(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Appends `n` as the unsigned varint of its zigzag form.
pub fn put_i(out: &mut Vec<u8>, n: i64) {
    put_u(out, zigzag(n));
}

/// `(n << 1) ^ (n >> 63)` on 64 bits.
pub fn zigzag(n: i64) -> u64 {
    ((n << 1) ^ (n >> 63)) as u64
}

/// The inverse of [`zigzag`].
pub fn unzigzag(u: u64) -> i64 {
    ((u >> 1) as i64) ^ -((u & 1) as i64)
}

/// A cursor over encoded bytes; every read refuses a truncated, overlong or
/// non-shortest form.
pub struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.pos == self.bytes.len()
    }

    pub fn byte(&mut self) -> Result<u8, HistoryError> {
        let b = *self.bytes.get(self.pos).ok_or(HistoryError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], HistoryError> {
        let end = self.pos.checked_add(n).ok_or(HistoryError::Truncated)?;
        let s = self
            .bytes
            .get(self.pos..end)
            .ok_or(HistoryError::Truncated)?;
        self.pos = end;
        Ok(s)
    }

    pub fn u(&mut self) -> Result<u64, HistoryError> {
        let mut v: u64 = 0;
        for i in 0..10u32 {
            let b = self.byte()?;
            let group = u64::from(b & 0x7f);
            if i == 9 && (b & 0x7e) != 0 {
                // The tenth byte may carry only the 64th bit.
                return Err(HistoryError::Varint);
            }
            v |= group << (7 * i);
            if b & 0x80 == 0 {
                if i > 0 && b == 0 {
                    // A trailing zero group is a longer form than needed.
                    return Err(HistoryError::Varint);
                }
                return Ok(v);
            }
        }
        Err(HistoryError::Varint)
    }

    pub fn i(&mut self) -> Result<i64, HistoryError> {
        Ok(unzigzag(self.u()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn enc(v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        put_u(&mut out, v);
        out
    }

    #[test]
    fn known_forms() {
        assert_eq!(enc(0), [0]);
        assert_eq!(enc(127), [0x7f]);
        assert_eq!(enc(128), [0x80, 0x01]);
        assert_eq!(enc(300), [0xac, 0x02]);
        assert_eq!(enc(u64::MAX).len(), 10);
        assert_eq!(zigzag(0), 0);
        assert_eq!(zigzag(-1), 1);
        assert_eq!(zigzag(1), 2);
        assert_eq!(zigzag(-64), 127);
        assert_eq!(zigzag(63), 126);
        assert_eq!(zigzag(i64::MIN), u64::MAX);
    }

    #[test]
    fn refuses_non_shortest_and_overlong() {
        assert!(Reader::new(&[0x80, 0x00]).u().is_err());
        assert!(Reader::new(&[0x80]).u().is_err());
        let mut eleven = vec![0xff; 10];
        eleven.push(0x01);
        assert!(Reader::new(&eleven).u().is_err());
        let mut too_big = vec![0xff; 9];
        too_big.push(0x02);
        assert!(Reader::new(&too_big).u().is_err());
    }

    proptest! {
        #[test]
        fn round_trips(v in any::<u64>(), n in any::<i64>()) {
            let mut out = Vec::new();
            put_u(&mut out, v);
            put_i(&mut out, n);
            let mut r = Reader::new(&out);
            prop_assert_eq!(r.u().unwrap(), v);
            prop_assert_eq!(r.i().unwrap(), n);
            prop_assert!(r.is_empty());
        }
    }
}
