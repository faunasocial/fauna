//! The signed input of the three group records of one shape — the file row,
//! the name and the endpoints cell (`group-set.md` decision 2's carriage) —
//! and where a reader finds the core bytes it checks.
//!
//! **The core is verified over the bytes it arrived as** (`group-set.md`
//! decision 10, ruled 2026-11-23): the author signs the canonical encoding of
//! the core it built, and a reader checks the signature over the byte span of
//! the record's `core` value exactly as it sits in the entry's value — never
//! over a re-encode of the core it parsed. Canonical dag-cbor encodes a value
//! the same alone and nested, so the author's encoding IS that span; a field
//! a reader's types do not name is dropped by its parse but stays inside the
//! span, so a newer author's row still verifies at an older reader. The
//! signed input itself is what decision 2 froze: the record's context, the
//! BLAKE3 of the core bytes, the BLAKE3 of the carried authorization.

/// The bytes a record's author signs and a reader checks: `context`, then
/// the BLAKE3 of `core_bytes`, then the BLAKE3 of `authorization` — the one
/// home of the layout, used by every signer and every verifier of the three
/// records.
pub(crate) fn signing_bytes(context: &[u8], core_bytes: &[u8], authorization: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(context.len() + 64);
    out.extend_from_slice(context);
    out.extend_from_slice(blake3::hash(core_bytes).as_bytes());
    out.extend_from_slice(blake3::hash(authorization).as_bytes());
    out
}

/// The `core` value of a record's entry `value`, as the bytes it arrived as.
/// Called only after the record decoded strictly, so the buffer is canonical
/// and its one `core` key is the value the parse read.
///
/// # Errors
/// A value with no `core` key, or one the canonical walk refuses — neither
/// reachable after a strict decode of a record type, and never swallowed.
pub(crate) fn received_core(value: &[u8]) -> Result<&[u8], String> {
    match fauna_cbor::map_value_span(value, "core") {
        Ok(Some(span)) => Ok(&value[span]),
        Ok(None) => Err("record carries no core".into()),
        Err(e) => Err(format!("record core span: {e}")),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A newer writer, for the tests: a record whose core carries a field
    //! this build does not name, signed with the record's real context.

    use ed25519_dalek::{Signer, SigningKey};
    use fauna_cbor::Value;

    use crate::encoding::{canonical_decode, canonical_encode};

    fn map_mut<'a>(
        value: &'a mut Value,
        what: &str,
    ) -> &'a mut std::collections::BTreeMap<String, Value> {
        match value {
            Value::Map(m) => m,
            _ => panic!("{what} is not a map"),
        }
    }

    /// `value` (an entry value this build wrote) with `field = extra` added
    /// to its core and, when `device` is given, re-signed by that device
    /// under `context` over the new core's canonical encoding — exactly what
    /// a newer build naming the field would write. Without `device` the
    /// signature is left as it was: a relay that changed the core.
    pub(crate) fn with_unknown_core_field(
        value: &[u8],
        context: &[u8],
        device: Option<&SigningKey>,
        field: &str,
        extra: Value,
    ) -> Vec<u8> {
        let mut record: Value = canonical_decode(value).expect("record decodes");
        let root = map_mut(&mut record, "record");
        let core = root.get_mut("core").expect("record has a core");
        map_mut(core, "core").insert(field.to_string(), extra);
        if let Some(device) = device {
            let core_bytes = canonical_encode(&root["core"]).expect("core encodes");
            let Value::Bytes(authorization) = &root["authorization"] else {
                panic!("authorization is not bytes");
            };
            let signed = super::signing_bytes(context, &core_bytes, authorization);
            let signature = device.sign(&signed).to_bytes().to_vec();
            root.insert("signature".into(), Value::Bytes(signature));
        }
        canonical_encode(&record).expect("record encodes")
    }
}
