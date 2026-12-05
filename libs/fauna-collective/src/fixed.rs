//! Saturating integer and parts-per-million arithmetic, and the `Cost`
//! (`docs/goal/architecture/collective.md` § The build design → *The integer
//! discipline*): fixed width, the same on every target; a product is formed
//! in 128 bits and clamped; division truncates toward zero; no floating
//! point, no `usize` in arithmetic.

#![deny(
    clippy::float_arithmetic,
    clippy::float_cmp,
    clippy::cast_precision_loss
)]

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// One million: the denominator of every parts-per-million figure.
pub const PPM: u64 = 1_000_000;

/// `a + b`, saturating.
pub fn add(a: u64, b: u64) -> u64 {
    a.saturating_add(b)
}

/// `a - b`, saturating at zero.
pub fn sub(a: u64, b: u64) -> u64 {
    a.saturating_sub(b)
}

/// `a × b`, formed in 128 bits and clamped.
pub fn mul(a: u64, b: u64) -> u64 {
    clamp_u(u128::from(a) * u128::from(b))
}

/// `a × b / d`, the product in 128 bits, truncated, clamped; `d` = 0 gives
/// the maximum (a saturating stand-in for an undefined ratio).
pub fn mul_div(a: u64, b: u64, d: u64) -> u64 {
    if d == 0 {
        return u64::MAX;
    }
    clamp_u(u128::from(a) * u128::from(b) / u128::from(d))
}

/// `amount × ppm / 1 000 000`.
pub fn ppm_of(amount: u64, ppm: u64) -> u64 {
    mul_div(amount, ppm, PPM)
}

/// `part / whole` in parts per million; a zero whole gives 0.
pub fn ratio_ppm(part: u64, whole: u64) -> u64 {
    if whole == 0 {
        return 0;
    }
    mul_div(part, PPM, whole)
}

fn clamp_u(v: u128) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

/// Signed saturating helpers for the parts of a [`Cost`].
pub fn add_i(a: i64, b: i64) -> i64 {
    a.saturating_add(b)
}

/// `a × b` in 128 bits, clamped to `i64`.
pub fn mul_i(a: i64, b: i64) -> i64 {
    let p = i128::from(a) * i128::from(b);
    i64::try_from(p).unwrap_or(if p < 0 { i64::MIN } else { i64::MAX })
}

/// A plan's cost: three `i64` — hard, medium, soft — compared in that order,
/// lower is better. Encoded as an array of exactly three integers.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Hash)]
pub struct Cost {
    pub hard: i64,
    pub medium: i64,
    pub soft: i64,
}

impl Cost {
    pub const ZERO: Cost = Cost {
        hard: 0,
        medium: 0,
        soft: 0,
    };

    pub fn new(hard: i64, medium: i64, soft: i64) -> Self {
        Self { hard, medium, soft }
    }

    /// Part-wise saturating sum.
    pub fn plus(self, o: Cost) -> Cost {
        Cost {
            hard: add_i(self.hard, o.hard),
            medium: add_i(self.medium, o.medium),
            soft: add_i(self.soft, o.soft),
        }
    }
}

impl Serialize for Cost {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        [self.hard, self.medium, self.soft].serialize(s)
    }
}

impl<'de> Deserialize<'de> for Cost {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let [hard, medium, soft] = <[i64; 3]>::deserialize(d)?;
        Ok(Cost { hard, medium, soft })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_saturates_and_truncates() {
        assert_eq!(add(u64::MAX, 1), u64::MAX);
        assert_eq!(sub(1, 2), 0);
        assert_eq!(mul(u64::MAX, 2), u64::MAX);
        assert_eq!(mul_div(u64::MAX, 3, 3), u64::MAX);
        assert_eq!(mul_div(7, 1, 2), 3);
        assert_eq!(mul_div(1, 1, 0), u64::MAX);
        assert_eq!(ppm_of(1_000, 250_000), 250);
        assert_eq!(ratio_ppm(1, 3), 333_333);
        assert_eq!(ratio_ppm(5, 0), 0);
        assert_eq!(mul_i(i64::MIN, 2), i64::MIN);
        assert_eq!(mul_i(i64::MAX, -2), i64::MIN);
    }

    #[test]
    fn cost_orders_hard_then_medium_then_soft_and_encodes_as_three() {
        assert!(Cost::new(0, 9, 9) < Cost::new(1, 0, 0));
        assert!(Cost::new(1, 0, 9) < Cost::new(1, 1, 0));
        assert!(Cost::new(1, 1, -5) < Cost::new(1, 1, 0));
        let bytes = fauna_cbor::encode_canonical(&Cost::new(-1, 0, 7)).unwrap();
        assert_eq!(bytes, vec![0x83, 0x20, 0x00, 0x07]);
        let back: Cost = fauna_cbor::decode_strict(&bytes).unwrap();
        assert_eq!(back, Cost::new(-1, 0, 7));
    }
}
