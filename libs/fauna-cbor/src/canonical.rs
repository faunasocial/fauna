//! Pre-parse canonical-form validator for IPLD-dag-cbor.
//!
//! Walks the raw byte stream before `serde_ipld_dagcbor::from_slice` ever
//! sees it. Rejects every non-canonical input axis the spec calls out:
//!
//! - Non-shortest-form integer length-encoding (positive ints, negative
//!   ints, byte/text string lengths, array lengths, map lengths, tag IDs).
//! - Map keys not in length-first-then-bytewise ascending order.
//! - Duplicate map keys.
//! - Floats (major 7 with additional info 25/26/27).
//! - Tags other than 42 (major 6).
//! - Indefinite-length items (any major with additional info 31).
//! - Reserved additional-info values (28–30).
//! - Trailing bytes after a complete top-level item.
//!
//! Truncation policy: if the walker can't tell because input is truncated
//! mid-item, return `Ok(())` and let `serde_ipld_dagcbor::from_slice`
//! reject it as `NotValidCbor`. This keeps the canonical/non-canonical vs
//! malformed-bytes split clean.
//!
//! No serde dependency — pure byte-level walk.

use crate::error::DecodeError;

/// Validate that `bytes` is canonical IPLD-dag-cbor. Does not decode values.
pub(crate) fn validate_canonical(bytes: &[u8]) -> Result<(), DecodeError> {
    let mut pos = 0usize;
    walk_item(bytes, &mut pos, 0)?;
    if pos < bytes.len() {
        return Err(not_canonical("trailing data"));
    }
    Ok(())
}

/// Maximum nesting depth accepted by the validator. A hostile input shaped
/// `[[[[…]]]]` could otherwise consume one stack frame per level and crash
/// `decode_strict` (which sits on the security path) with a stack overflow.
/// 256 matches `cbor4ii::SliceReader`'s default `step_in` limit (the depth
/// guard the downstream decoder uses), so we reject the same hostile shapes
/// the downstream rejects — just earlier and with a typed error instead of
/// a stack-overflow abort. Well above any plausible legitimate wire payload.
const MAX_NESTING_DEPTH: u16 = 256;

fn not_canonical(reason: &str) -> DecodeError {
    DecodeError::NotCanonical {
        reason: reason.to_string(),
    }
}

/// Walk a single CBOR item starting at `*pos`. Advances `*pos` past the item.
///
/// On truncation (not enough bytes to cover a length-encoding or payload)
/// advances `*pos` to `bytes.len()` and returns `Ok(())`, leaving the
/// malformed-bytes classification to the downstream decoder. (Advancing the
/// cursor avoids a spurious "trailing data" classification at the top level.)
///
/// `depth` counts container nesting; recursive calls into arrays, maps, and
/// tag inner items pass `depth + 1`. Exceeding `MAX_NESTING_DEPTH` is rejected
/// as `NotCanonical("nesting too deep")`.
fn walk_item(bytes: &[u8], pos: &mut usize, depth: u16) -> Result<(), DecodeError> {
    if depth > MAX_NESTING_DEPTH {
        return Err(not_canonical("nesting too deep"));
    }
    let start = *pos;
    if start >= bytes.len() {
        // Truncation: defer to NotValidCbor downstream.
        return Ok(());
    }
    let initial = bytes[start];
    let major = initial >> 5;
    let info = initial & 0x1f;
    *pos = start + 1;

    // Reject reserved info values (28–30) for every major type.
    if (28..=30).contains(&info) {
        return Err(not_canonical("reserved additional-info"));
    }

    // Reject indefinite-length (info 31) for major types 2..=5.
    // Major 7 with info 31 is the "break" stop code; only legal inside an
    // indefinite item, which we reject anyway. So treat it as non-canonical.
    if info == 31 {
        if major == 7 {
            // A bare break with no enclosing indefinite item is structural
            // garbage; classify as non-canonical for symmetry with the
            // indefinite-length rejection.
            return Err(not_canonical("break stop code outside indefinite item"));
        }
        return Err(not_canonical("indefinite-length item"));
    }

    match major {
        0 => {
            // Positive integer.
            read_length_value(bytes, pos, info)?;
            Ok(())
        }
        1 => {
            // Negative integer.
            read_length_value(bytes, pos, info)?;
            Ok(())
        }
        2 => {
            // Byte string: length, then `length` bytes.
            let len = match read_length_value(bytes, pos, info)? {
                Some(v) => v,
                None => return Ok(()), // truncated — defer
            };
            let len_usize = len as usize;
            if bytes.len().saturating_sub(*pos) < len_usize {
                // Truncated payload — defer. Advance cursor to end so the
                // top-level trailing-data check doesn't misfire.
                *pos = bytes.len();
                return Ok(());
            }
            *pos += len_usize;
            Ok(())
        }
        3 => {
            // Text string: same shape as byte string.
            let len = match read_length_value(bytes, pos, info)? {
                Some(v) => v,
                None => return Ok(()),
            };
            let len_usize = len as usize;
            if bytes.len().saturating_sub(*pos) < len_usize {
                *pos = bytes.len();
                return Ok(());
            }
            *pos += len_usize;
            Ok(())
        }
        4 => {
            // Array: length, then that many items.
            let len = match read_length_value(bytes, pos, info)? {
                Some(v) => v,
                None => return Ok(()),
            };
            for _ in 0..len {
                if *pos >= bytes.len() {
                    return Ok(());
                }
                walk_item(bytes, pos, depth + 1)?;
            }
            Ok(())
        }
        5 => {
            // Map: length, then 2*length items. Track key encodings to
            // verify length-first then bytewise ascending order, with
            // strict inequality (rejects duplicates).
            let len = match read_length_value(bytes, pos, info)? {
                Some(v) => v,
                None => return Ok(()),
            };
            let mut prev_key: Option<&[u8]> = None;
            for _ in 0..len {
                if *pos >= bytes.len() {
                    return Ok(());
                }
                let key_start = *pos;
                walk_item(bytes, pos, depth + 1)?;
                let key_end = *pos;
                // Guard against the truncation case where walk_item returned
                // Ok without advancing past a partial item.
                if key_end > bytes.len() {
                    return Ok(());
                }
                let key_slice = &bytes[key_start..key_end];
                if let Some(prev) = prev_key
                    && !key_strictly_greater(prev, key_slice)
                {
                    if prev == key_slice {
                        return Err(not_canonical("duplicate map key"));
                    }
                    return Err(not_canonical(
                        "map keys not in length-first bytewise ascending order",
                    ));
                }
                prev_key = Some(key_slice);
                if *pos >= bytes.len() {
                    return Ok(());
                }
                walk_item(bytes, pos, depth + 1)?;
            }
            Ok(())
        }
        6 => {
            // Tag: read tag ID (shortest-form-checked), require == 42, recurse.
            let tag_id = match read_length_value(bytes, pos, info)? {
                Some(v) => v,
                None => return Ok(()),
            };
            if tag_id != 42 {
                return Err(not_canonical("tag other than 42"));
            }
            if *pos >= bytes.len() {
                return Ok(());
            }
            walk_item(bytes, pos, depth + 1)?;
            Ok(())
        }
        7 => {
            // Simple value / float.
            // info 0..=19: simple values inline.
            // info 20=false, 21=true, 22=null, 23=undefined.
            // info 24: next byte is simple value (must be >= 32, else
            //   it's a duplicate of the inline encoding and non-canonical).
            // info 25/26/27: half/single/double float — REJECT.
            match info {
                0..=23 => Ok(()),
                24 => {
                    if *pos >= bytes.len() {
                        return Ok(());
                    }
                    let v = bytes[*pos];
                    *pos += 1;
                    if v < 32 {
                        return Err(not_canonical(
                            "1-byte simple value duplicates inline encoding",
                        ));
                    }
                    Ok(())
                }
                25 => Err(not_canonical("half-precision float")),
                26 => Err(not_canonical("single-precision float")),
                27 => Err(not_canonical("double-precision float")),
                _ => unreachable!("info 28..=31 already rejected above"),
            }
        }
        _ => unreachable!("major type is 3 bits, 0..=7"),
    }
}

/// Read the length/value field for an item with `additional info = info`,
/// enforcing shortest-form encoding. Returns:
/// - `Ok(Some(v))` — `v` is the length/value, shortest-form OK.
/// - `Ok(None)`     — truncated; defer to downstream decoder.
/// - `Err(_)`       — non-shortest-form (canonical violation).
fn read_length_value(bytes: &[u8], pos: &mut usize, info: u8) -> Result<Option<u64>, DecodeError> {
    match info {
        0..=23 => Ok(Some(info as u64)),
        24 => {
            if *pos + 1 > bytes.len() {
                return Ok(None);
            }
            let v = bytes[*pos] as u64;
            *pos += 1;
            // Shortest-form: 1-byte ext only valid for v >= 24.
            if v < 24 {
                return Err(not_canonical(
                    "non-shortest-form integer (1-byte ext for value < 24)",
                ));
            }
            Ok(Some(v))
        }
        25 => {
            if *pos + 2 > bytes.len() {
                return Ok(None);
            }
            let v = u64::from(u16::from_be_bytes([bytes[*pos], bytes[*pos + 1]]));
            *pos += 2;
            // Shortest-form: 2-byte ext only valid for v >= 256.
            if v < 256 {
                return Err(not_canonical(
                    "non-shortest-form integer (2-byte ext for value < 256)",
                ));
            }
            Ok(Some(v))
        }
        26 => {
            if *pos + 4 > bytes.len() {
                return Ok(None);
            }
            let v = u64::from(u32::from_be_bytes([
                bytes[*pos],
                bytes[*pos + 1],
                bytes[*pos + 2],
                bytes[*pos + 3],
            ]));
            *pos += 4;
            // Shortest-form: 4-byte ext only valid for v >= 65536.
            if v < 0x10000 {
                return Err(not_canonical(
                    "non-shortest-form integer (4-byte ext for value < 65536)",
                ));
            }
            Ok(Some(v))
        }
        27 => {
            if *pos + 8 > bytes.len() {
                return Ok(None);
            }
            let v = u64::from_be_bytes([
                bytes[*pos],
                bytes[*pos + 1],
                bytes[*pos + 2],
                bytes[*pos + 3],
                bytes[*pos + 4],
                bytes[*pos + 5],
                bytes[*pos + 6],
                bytes[*pos + 7],
            ]);
            *pos += 8;
            // Shortest-form: 8-byte ext only valid for v >= 0x1_0000_0000.
            if v < 0x1_0000_0000 {
                return Err(not_canonical(
                    "non-shortest-form integer (8-byte ext for value < 2^32)",
                ));
            }
            Ok(Some(v))
        }
        _ => unreachable!("info 28..=31 handled by caller"),
    }
}

/// Strict "key b > key a" comparator: length-first, then bytewise.
/// Returns true iff b is strictly greater than a (so equal keys → false,
/// surfacing duplicates).
fn key_strictly_greater(a: &[u8], b: &[u8]) -> bool {
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => a < b,
    }
}

/// The byte span of the value under the top-level text key `key` of the
/// canonical dag-cbor map `bytes` — `Ok(None)` when the map has no such key.
///
/// The span is the value exactly as it sits in the buffer, never a
/// re-encode: a signature made over a nested value's own canonical encoding
/// verifies over this span, and a field the reader's types do not name stays
/// inside it (canonical dag-cbor encodes a value the same alone and nested,
/// so the author's encoding IS the span). The buffer is validated canonical
/// first, so a duplicate or unsorted key is refused and the span is the one
/// value of `key`.
///
/// **Precondition:** `bytes` was already accepted by
/// [`crate::decode_strict`] — the canonical walk defers truncation to the
/// decoder, so on a truncated buffer the span is not meaningful. Every
/// caller decodes the record before it looks for the span.
///
/// # Errors
/// A non-canonical buffer (as [`crate::decode_strict`] refuses it), a root
/// that is not a map ([`DecodeError::SchemaMismatch`]), or a buffer that ends
/// before the map does ([`DecodeError::NotValidCbor`]).
pub fn map_value_span(
    bytes: &[u8],
    key: &str,
) -> Result<Option<std::ops::Range<usize>>, DecodeError> {
    validate_canonical(bytes)?;
    let first = *bytes.first().ok_or(DecodeError::NotValidCbor)?;
    if first >> 5 != 5 {
        return Err(DecodeError::SchemaMismatch("root is not a map".into()));
    }
    let mut pos = 1usize;
    let len = read_length_value(bytes, &mut pos, first & 0x1f)?.ok_or(DecodeError::NotValidCbor)?;
    let wanted = encoded_text_key(key);
    for _ in 0..len {
        if pos >= bytes.len() {
            return Err(DecodeError::NotValidCbor);
        }
        let key_start = pos;
        walk_item(bytes, &mut pos, 1)?;
        let key_end = pos;
        if key_end >= bytes.len() {
            return Err(DecodeError::NotValidCbor);
        }
        let value_start = pos;
        walk_item(bytes, &mut pos, 1)?;
        if bytes[key_start..key_end] == wanted[..] {
            return Ok(Some(value_start..pos));
        }
    }
    Ok(None)
}

/// The canonical encoding of the text string `key` (major type 3,
/// shortest-form length) — what a map key reads as in the buffer.
fn encoded_text_key(key: &str) -> Vec<u8> {
    let len = key.len() as u64;
    let mut out = Vec::with_capacity(key.len() + 9);
    if len < 24 {
        out.push(0x60 | len as u8);
    } else if len < 0x100 {
        out.extend_from_slice(&[0x78, len as u8]);
    } else if len < 0x1_0000 {
        out.push(0x79);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else if len < 0x1_0000_0000 {
        out.push(0x7a);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    } else {
        out.push(0x7b);
        out.extend_from_slice(&len.to_be_bytes());
    }
    out.extend_from_slice(key.as_bytes());
    out
}

#[cfg(test)]
mod span_tests {
    use super::map_value_span;
    use crate::{DecodeError, Value, encode_canonical};
    use std::collections::BTreeMap;

    fn map(entries: Vec<(&str, Value)>) -> Value {
        Value::Map(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect::<BTreeMap<_, _>>(),
        )
    }

    /// The span of each key is exactly the value's own canonical encoding —
    /// nested maps, byte strings, arrays and a long key included.
    #[test]
    fn the_span_is_the_value_as_encoded_alone() {
        let nested = map(vec![
            ("a", Value::Integer(1)),
            ("bb", Value::List(vec![Value::Bool(true), Value::Null])),
        ]);
        let core = map(vec![
            ("scope", Value::Bytes(vec![7; 40])),
            ("nested", nested),
            ("stamp", Value::Integer(1_700_000_000_000)),
        ]);
        let long_key = "k".repeat(300);
        let root = map(vec![
            ("core", core.clone()),
            ("authorization", Value::Bytes(vec![1, 2, 3])),
            ("signature", Value::Bytes(vec![9; 64])),
            (long_key.as_str(), Value::String("x".into())),
        ]);
        let bytes = encode_canonical(&root).unwrap();
        let span = map_value_span(&bytes, "core")
            .unwrap()
            .expect("core is present");
        assert_eq!(bytes[span], encode_canonical(&core).unwrap()[..]);
        let sig = map_value_span(&bytes, "signature").unwrap().unwrap();
        assert_eq!(
            bytes[sig],
            encode_canonical(&Value::Bytes(vec![9; 64])).unwrap()[..]
        );
        let long = map_value_span(&bytes, &long_key).unwrap().unwrap();
        assert_eq!(
            bytes[long],
            encode_canonical(&Value::String("x".into())).unwrap()[..]
        );
        // A nested key is not a top-level key.
        assert_eq!(map_value_span(&bytes, "nested").unwrap(), None);
    }

    #[test]
    fn a_missing_key_is_none() {
        let bytes = encode_canonical(&map(vec![("a", Value::Integer(1))])).unwrap();
        assert_eq!(map_value_span(&bytes, "core").unwrap(), None);
        let empty = encode_canonical(&map(vec![])).unwrap();
        assert_eq!(map_value_span(&empty, "core").unwrap(), None);
    }

    #[test]
    fn a_root_that_is_not_a_map_is_refused() {
        let list = encode_canonical(&Value::List(vec![Value::Integer(1)])).unwrap();
        assert!(matches!(
            map_value_span(&list, "core"),
            Err(DecodeError::SchemaMismatch(_))
        ));
        assert!(matches!(
            map_value_span(&[], "core"),
            Err(DecodeError::NotValidCbor)
        ));
    }

    /// A duplicate key is refused before any span is read, so a reader can
    /// never be shown one `core` while the decoder honours another.
    #[test]
    fn a_duplicate_key_is_refused() {
        // {"a": 1, "a": 2}
        let dup = [0xa2, 0x61, b'a', 0x01, 0x61, b'a', 0x02];
        assert!(matches!(
            map_value_span(&dup, "a"),
            Err(DecodeError::NotCanonical { .. })
        ));
    }
}
