use crate::{CryptoError, Result};
use ciborium::value::Value;
use ciborium_ll::{Decoder, Encoder, Header};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

const MAX_DEPTH: usize = 64;
const CANONICAL_NAN: &[u8] = &[0xf9, 0x7e, 0x00];

struct TemporaryValue(Value);

impl Drop for TemporaryValue {
    fn drop(&mut self) {
        fn erase(value: &mut Value) {
            match value {
                Value::Bytes(bytes) => bytes.zeroize(),
                Value::Text(text) => text.zeroize(),
                Value::Tag(_, inner) => erase(inner),
                Value::Array(items) => items.iter_mut().for_each(erase),
                Value::Map(entries) => entries.iter_mut().for_each(|(key, value)| {
                    erase(key);
                    erase(value);
                }),
                _ => (),
            }
        }
        erase(&mut self.0);
    }
}

pub fn to_vec<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>> {
    let value =
        TemporaryValue(Value::serialized(&value).map_err(|_| CryptoError::InvalidEncoding)?);
    let mut bytes = Vec::new();
    if let Err(error) = encode(&value.0, &mut bytes, 0) {
        bytes.zeroize();
        return Err(error);
    }
    Ok(bytes)
}

pub fn from_slice<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    validate(bytes)?;
    ciborium::de::from_reader_with_recursion_limit(bytes, MAX_DEPTH + 2)
        .map_err(|_| CryptoError::InvalidEncoding)
}

pub fn from_slice_exact<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T> {
    let value = from_slice(bytes)?;
    let mut encoded = to_vec(&value)?;
    let exact = encoded == bytes;
    encoded.zeroize();
    if exact {
        Ok(value)
    } else {
        Err(CryptoError::InvalidEncoding)
    }
}

pub fn validate(bytes: &[u8]) -> Result<()> {
    let mut remaining = bytes;
    read_item(&mut remaining, 0)?;
    if remaining.is_empty() {
        Ok(())
    } else {
        Err(CryptoError::InvalidEncoding)
    }
}

fn push(target: &mut Vec<u8>, header: Header) -> Result<()> {
    Encoder::from(target)
        .push(header)
        .map_err(|_| CryptoError::InvalidEncoding)
}

fn encode(value: &Value, target: &mut Vec<u8>, depth: usize) -> Result<()> {
    if depth >= MAX_DEPTH {
        return Err(CryptoError::InvalidEncoding);
    }
    match value {
        Value::Map(entries) => {
            let mut pairs = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                let mut encoded = Zeroizing::new(Vec::new());
                encode(key, &mut encoded, depth + 1)?;
                pairs.push((encoded, value));
            }
            pairs.sort_unstable_by(|left, right| left.0.cmp(&right.0));
            if pairs.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                return Err(CryptoError::InvalidEncoding);
            }
            push(target, Header::Map(Some(pairs.len())))?;
            for (key, value) in pairs {
                target.extend_from_slice(&key);
                encode(value, target, depth + 1)?;
            }
        }
        Value::Array(items) => {
            push(target, Header::Array(Some(items.len())))?;
            for item in items {
                encode(item, target, depth + 1)?;
            }
        }
        Value::Tag(tag @ (2 | 3), value) => {
            let value = value.as_bytes().ok_or(CryptoError::InvalidEncoding)?;
            let start = value
                .iter()
                .position(|byte| *byte != 0)
                .unwrap_or(value.len());
            let value = &value[start..];
            if value.len() <= 8 {
                let mut unsigned = [0; 8];
                unsigned[8 - value.len()..].copy_from_slice(value);
                let integer = u64::from_be_bytes(unsigned);
                push(
                    target,
                    if *tag == 2 {
                        Header::Positive(integer)
                    } else {
                        Header::Negative(integer)
                    },
                )?;
            } else {
                if depth + 1 >= MAX_DEPTH {
                    return Err(CryptoError::InvalidEncoding);
                }
                push(target, Header::Tag(*tag))?;
                push(target, Header::Bytes(Some(value.len())))?;
                target.extend_from_slice(value);
            }
        }
        Value::Tag(tag, inner) => {
            push(target, Header::Tag(*tag))?;
            encode(inner, target, depth + 1)?;
        }
        Value::Float(number) if number.is_nan() => target.extend_from_slice(CANONICAL_NAN),
        rest => {
            ciborium::ser::into_writer(rest, target).map_err(|_| CryptoError::InvalidEncoding)?
        }
    }
    Ok(())
}

fn take<'a>(remaining: &mut &'a [u8], length: usize) -> Result<&'a [u8]> {
    let (prefix, suffix) = remaining
        .split_at_checked(length)
        .ok_or(CryptoError::InvalidEncoding)?;
    *remaining = suffix;
    Ok(prefix)
}

fn read_item(remaining: &mut &[u8], depth: usize) -> Result<()> {
    if depth >= MAX_DEPTH {
        return Err(CryptoError::InvalidEncoding);
    }
    let mut decoder = Decoder::from(*remaining);
    let header = decoder.pull().map_err(|_| CryptoError::InvalidEncoding)?;
    let raw_header = take(remaining, decoder.offset())?;
    if matches!(header, Header::Float(number) if number.is_nan()) {
        return if raw_header == CANONICAL_NAN {
            Ok(())
        } else {
            Err(CryptoError::InvalidEncoding)
        };
    }
    let mut encoded = [0; 9];
    let mut writer = &mut encoded[..];
    Encoder::from(&mut writer)
        .push(header)
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let used = 9 - writer.len();
    if raw_header != &encoded[..used] {
        return Err(CryptoError::InvalidEncoding);
    }
    match header {
        Header::Positive(_) | Header::Negative(_) | Header::Float(_) => (),
        Header::Simple(value) if !(24..=31).contains(&value) => (),
        Header::Bytes(Some(length)) => {
            take(remaining, length)?;
        }
        Header::Text(Some(length)) => {
            std::str::from_utf8(take(remaining, length)?)
                .map_err(|_| CryptoError::InvalidEncoding)?;
        }
        Header::Array(Some(length)) => {
            for _ in 0..length {
                read_item(remaining, depth + 1)?;
            }
        }
        Header::Map(Some(length)) => {
            let mut previous: Option<&[u8]> = None;
            for _ in 0..length {
                let start = *remaining;
                read_item(remaining, depth + 1)?;
                let key = &start[..start.len() - remaining.len()];
                if previous.is_some_and(|last| last >= key) {
                    return Err(CryptoError::InvalidEncoding);
                }
                previous = Some(key);
                read_item(remaining, depth + 1)?;
            }
        }
        Header::Tag(2 | 3) => {
            let payload = *remaining;
            read_item(remaining, depth + 1)?;
            let mut decoder = Decoder::from(payload);
            match decoder.pull().map_err(|_| CryptoError::InvalidEncoding)? {
                Header::Bytes(Some(length)) if length > 8 && payload[decoder.offset()] != 0 => (),
                _ => return Err(CryptoError::InvalidEncoding),
            }
        }
        Header::Tag(_) => read_item(remaining, depth + 1)?,
        _ => return Err(CryptoError::InvalidEncoding),
    }
    Ok(())
}

pub fn signing_bytes<T: Serialize + ?Sized>(domain: &[u8], value: &T) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&(domain.len() as u64).to_be_bytes());
    bytes.extend_from_slice(domain);
    let payload = Zeroizing::new(to_vec(value)?);
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}

pub fn domain_hash(domain: &[u8], bytes: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update((domain.len() as u64).to_be_bytes());
    hash.update(domain);
    hash.update(bytes);
    hash.finalize().into()
}

pub fn digest<T: Serialize + ?Sized>(domain: &[u8], value: &T) -> Result<[u8; 32]> {
    let payload = Zeroizing::new(to_vec(value)?);
    Ok(domain_hash(domain, &payload))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ciborium::value::Value::{Array, Map};

    #[test]
    fn encodes_rfc_8949_core_order_not_length_order() {
        let value = Map(vec![
            ((false).into(), 5.into()),
            ((-1).into(), 3.into()),
            (100.into(), 2.into()),
            (10.into(), 1.into()),
            ("z".into(), 4.into()),
            (Array(vec![]), 6.into()),
        ]);
        let canonical = hex::decode("a60a011864022003617a048006f405").unwrap();
        assert_eq!(to_vec(&value).unwrap(), canonical);
        assert_eq!(
            from_slice::<Value>(&canonical)
                .unwrap()
                .as_map()
                .unwrap()
                .len(),
            6
        );
    }

    #[test]
    fn rejects_non_determinism_and_trailing_data() {
        for invalid in [
            "1801",
            "9f01ff",
            "7f6161ff",
            "a2616100616101",
            "a22000181801",
            "a181a20100010000",
            "5a0000000100",
            "f800",
            "f818",
            "fa3fc00000",
            "f97e01",
            "f9fe00",
            "c24101",
            "c249000000000000000001",
            "c2c549010000000000000000",
            "61ff",
            "0000",
            "ff",
            "8201",
        ] {
            assert_eq!(
                validate(&hex::decode(invalid).unwrap()),
                Err(CryptoError::InvalidEncoding),
                "{invalid}"
            );
        }
        assert_eq!(
            from_slice_exact::<u64>(&[0xc1, 0]).unwrap_err(),
            CryptoError::InvalidEncoding
        );
        let mut deep = vec![0x81; MAX_DEPTH];
        deep.push(0);
        assert_eq!(validate(&deep), Err(CryptoError::InvalidEncoding));
    }

    #[test]
    fn canonical_float_bignum_and_compound_duplicate_vectors() {
        assert_eq!(to_vec(&1.5).unwrap(), [0xf9, 0x3e, 0]);
        assert_eq!(to_vec(&-0.0).unwrap(), [0xf9, 0x80, 0]);
        assert_eq!(
            to_vec(&f64::from_bits(0xfff8_1111_1111_1111)).unwrap(),
            CANONICAL_NAN
        );
        assert_eq!(
            to_vec(&(1u128 << 64)).unwrap(),
            hex::decode("c249010000000000000000").unwrap()
        );
        let first = Map(vec![(1.into(), 0.into()), (2.into(), 0.into())]);
        let second = Map(vec![(2.into(), 0.into()), (1.into(), 0.into())]);
        assert_eq!(
            to_vec(&Map(vec![(first, 1.into()), (second, 2.into())])),
            Err(CryptoError::InvalidEncoding)
        );
    }

    #[test]
    fn framed_domains_separate_digests_and_signed_bytes() {
        assert_ne!(domain_hash(b"ab", b"c"), domain_hash(b"a", b"bc"));
        assert_eq!(
            digest(b"test/v1", &17).unwrap(),
            Sha256::digest(signing_bytes(b"test/v1", &17).unwrap()).as_slice()
        );
    }
}
