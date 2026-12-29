use core::hash::{BuildHasher, Hash};
use core::mem::size_of;

use crate::alloc::{BTreeMap, Box, HashMap, String, Vec};
use crate::sync::Arc;

use super::{Decode, Decoder, Encode, Encoder, ReadBytes, UnitFormatError, WriteBytes};

/// Conservative upper bound for `Arc` inner control block (strong + weak counts
/// plus alignment slack).
const ARC_HEADER_OVERHEAD: usize = 4 * size_of::<usize>();

/// Hashbrown reserves a power-of-two bucket table with one control byte per
/// bucket. Charging four buckets per entry plus sixteen covers rounding and
/// small tables.
const HASH_BUCKETS_PER_ENTRY: usize = 4;
const HASH_BASE_BUCKETS: usize = 16;

/// `BTreeMap` nodes hold 11 entries and 12 edges. Charging two complete nodes
/// per insertion conservatively covers splits and root growth including padding.
const BTREE_ENTRY_MULTIPLIER: usize = 32;
const BTREE_NODE_BASE_OVERHEAD: usize = 512;

fn write_slice<T>(values: &[T], encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError>
where
    T: Encode,
{
    encoder.write_count(values.len())?;

    for value in values {
        value.encode(encoder)?;
    }

    Ok(())
}

pub(crate) fn write_str(value: &str, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
    encoder.write_count(value.len())?;
    encoder.write_bytes(value.as_bytes())
}

pub(crate) fn read_str<'a>(decoder: &mut Decoder<'a>) -> Result<&'a str, UnitFormatError> {
    let len = decoder.read_count()?;
    let bytes = decoder.read_bytes(len)?;
    core::str::from_utf8(bytes).map_err(|_| UnitFormatError::invalid("invalid UTF-8 string"))
}

impl<T> Encode for Vec<T>
where
    T: Encode,
{
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        write_slice(self, encoder)
    }
}

impl<T> Decode for Vec<T>
where
    T: Decode,
{
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let len = decoder.read_count()?;
        decoder.charge_array::<T>(len)?;

        let mut out = Vec::try_with_capacity(len)?;

        for _ in 0..len {
            out.try_push(T::decode(decoder)?)?;
        }

        Ok(out)
    }
}

impl<T> Encode for Box<[T]>
where
    T: Encode,
{
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        write_slice(self, encoder)
    }
}

impl<T> Decode for Box<[T]>
where
    T: Decode,
{
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        Ok(Vec::<T>::decode(decoder)?.try_into_boxed_slice()?)
    }
}

impl<T> Encode for Box<T>
where
    T: Encode,
{
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        (**self).encode(encoder)
    }
}

impl<T> Decode for Box<T>
where
    T: Decode,
{
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        decoder.charge_array::<T>(1)?;
        Ok(Box::try_new(T::decode(decoder)?)?)
    }
}

impl<T> Encode for Arc<T>
where
    T: Encode,
{
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        (**self).encode(encoder)
    }
}

impl<T> Decode for Arc<T>
where
    T: Decode,
{
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let bytes = size_of::<T>()
            .checked_add(ARC_HEADER_OVERHEAD)
            .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
        decoder.charge(bytes)?;
        Ok(Arc::try_new(T::decode(decoder)?)?)
    }
}

impl<T> Encode for Arc<[T]>
where
    T: Encode,
{
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        write_slice(self, encoder)
    }
}

impl<T> Decode for Arc<[T]>
where
    T: Decode,
{
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let values = Vec::<T>::decode(decoder)?;
        decoder.charge_array::<T>(values.len())?;
        decoder.charge(ARC_HEADER_OVERHEAD)?;
        Ok(Arc::try_from(values)?)
    }
}

impl Encode for String {
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        write_str(self, encoder)
    }
}

impl Decode for String {
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let value = read_str(decoder)?;
        decoder.charge(value.len())?;
        Ok(String::try_from(value)?)
    }
}

impl Encode for Box<str> {
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        write_str(self, encoder)
    }
}

impl Decode for Box<str> {
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let value = read_str(decoder)?;
        decoder.charge(value.len())?;
        Ok(Box::try_from(value)?)
    }
}

impl<K, V, S> Encode for HashMap<K, V, S>
where
    K: Encode + Ord + Hash,
    V: Encode,
    S: BuildHasher + Default,
{
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        encoder.write_count(self.len())?;

        // Measuring only needs the total encoded byte length and high-water
        // marks, so skip allocating and sorting the temporary entry list.
        if encoder.is_measuring() {
            for (key, value) in self {
                key.encode(encoder)?;
                value.encode(encoder)?;
            }

            return Ok(());
        }

        let sort_bytes = self
            .len()
            .checked_mul(size_of::<(&K, &V)>())
            .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
        encoder.charge(sort_bytes)?;

        let mut entries = Vec::try_with_capacity(self.len())?;

        for entry in self {
            entries.try_push(entry)?;
        }

        heapsort_by_key(&mut entries)?;

        for (key, value) in entries {
            key.encode(encoder)?;
            value.encode(encoder)?;
        }

        Ok(())
    }
}

impl<K, V, S> Decode for HashMap<K, V, S>
where
    K: Decode + Ord + Hash,
    V: Decode,
    S: BuildHasher + Default,
{
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let len = decoder.read_count()?;

        let buckets = if len == 0 {
            0
        } else {
            len.checked_mul(HASH_BUCKETS_PER_ENTRY)
                .and_then(|n| n.checked_add(HASH_BASE_BUCKETS))
                .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?
        };
        let slot_size = size_of::<(K, V)>()
            .checked_add(1)
            .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
        let table_bytes = buckets
            .checked_mul(slot_size)
            .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
        decoder.charge(table_bytes)?;

        let mut out = Self::with_hasher(S::default());
        out.try_reserve(len)?;

        let mut previous: Option<(K, V)> = None;

        for _ in 0..len {
            let key = K::decode(decoder)?;

            if let Some((prev, value)) = previous.take() {
                if prev >= key {
                    return Err(UnitFormatError::invalid(
                        "map keys must be strictly increasing",
                    ));
                }

                out.try_insert(prev, value)?;
            }

            previous = Some((key, V::decode(decoder)?));
        }

        if let Some((key, value)) = previous {
            out.try_insert(key, value)?;
        }

        Ok(out)
    }
}

impl<K, V> Encode for BTreeMap<K, V>
where
    K: Encode + Ord,
    V: Encode,
{
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        encoder.write_count(self.len())?;

        for (key, value) in self {
            key.encode(encoder)?;
            value.encode(encoder)?;
        }

        Ok(())
    }
}

impl<K, V> Decode for BTreeMap<K, V>
where
    K: Decode + Ord,
    V: Decode,
{
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let len = decoder.read_count()?;

        let per_entry = size_of::<(K, V)>()
            .checked_mul(BTREE_ENTRY_MULTIPLIER)
            .and_then(|n| n.checked_add(BTREE_NODE_BASE_OVERHEAD))
            .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
        let bytes = len
            .checked_mul(per_entry)
            .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
        decoder.charge(bytes)?;

        let mut out = Self::new();

        for _ in 0..len {
            let key = K::decode(decoder)?;

            if out.last_key_value().is_some_and(|(prev, _)| prev >= &key) {
                return Err(UnitFormatError::invalid(
                    "map keys must be strictly increasing",
                ));
            }

            let value = V::decode(decoder)?;
            out.try_insert(key, value)?;
        }

        Ok(out)
    }
}

/// Iterative heapsort avoids recursion and extra scratch allocations while
/// ordering hash map entries for deterministic encoding.
fn heapsort_by_key<K, V>(entries: &mut [(&K, &V)]) -> Result<(), UnitFormatError>
where
    K: Ord,
{
    fn swap_entries<K, V>(
        entries: &mut [(&K, &V)],
        a: usize,
        b: usize,
    ) -> Result<(), UnitFormatError> {
        let left = *entries
            .get(a)
            .ok_or_else(|| UnitFormatError::invalid("sort index out of bounds"))?;
        let right = *entries
            .get(b)
            .ok_or_else(|| UnitFormatError::invalid("sort index out of bounds"))?;
        *entries
            .get_mut(a)
            .ok_or_else(|| UnitFormatError::invalid("sort index out of bounds"))? = right;
        *entries
            .get_mut(b)
            .ok_or_else(|| UnitFormatError::invalid("sort index out of bounds"))? = left;
        Ok(())
    }

    fn sift_down<K, V>(
        entries: &mut [(&K, &V)],
        mut root: usize,
        end: usize,
    ) -> Result<(), UnitFormatError>
    where
        K: Ord,
    {
        while let Some(mut child) = root
            .checked_mul(2)
            .and_then(|n| n.checked_add(1))
            .filter(|n| *n < end)
        {
            let right = child
                .checked_add(1)
                .ok_or_else(|| UnitFormatError::limit("sort index overflow"))?;

            if right < end {
                let left_key = entries
                    .get(child)
                    .ok_or_else(|| UnitFormatError::invalid("sort index out of bounds"))?
                    .0;
                let right_key = entries
                    .get(right)
                    .ok_or_else(|| UnitFormatError::invalid("sort index out of bounds"))?
                    .0;

                if left_key < right_key {
                    child = right;
                }
            }

            let root_key = entries
                .get(root)
                .ok_or_else(|| UnitFormatError::invalid("sort index out of bounds"))?
                .0;
            let child_key = entries
                .get(child)
                .ok_or_else(|| UnitFormatError::invalid("sort index out of bounds"))?
                .0;

            if root_key >= child_key {
                break;
            }

            swap_entries(entries, root, child)?;
            root = child;
        }

        Ok(())
    }

    let len = entries.len();

    for root in (0..len / 2).rev() {
        sift_down(entries, root, len)?;
    }

    for end in (1..len).rev() {
        swap_entries(entries, 0, end)?;
        sift_down(entries, 0, end)?;
    }

    Ok(())
}
