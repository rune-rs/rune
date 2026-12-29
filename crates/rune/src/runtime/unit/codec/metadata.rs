use crate::alloc::borrow::Cow;
use crate::alloc::{String, Vec};
use crate::ast::{ByteIndex, Span};
use crate::item::ComponentRef;
use crate::runtime::const_value::{ConstNodeKind, ConstNodesError};
use crate::runtime::debug::{DebugArgs, DebugSignature};
use crate::runtime::unit::{Logic, UnitFn};
use crate::runtime::{
    ConstValueBuf, DebugGlobal, DebugInfo, DebugInst, DebugLabel, Inline, Rtti, RttiKind,
    StaticString,
};
use crate::{Item, ItemBuf, SourceId};

use super::{
    codec_enum, codec_struct, read_str, write_str, Decode, Decoder, Encode, Encoder,
    UnitFormatError,
};

codec_enum!(UnitFn {
    0 => Offset { offset, call, args, captures },
    1 => EmptyStruct { hash },
    2 => TupleStruct { hash, args },
});

codec_enum!(DebugArgs {
    0 => EmptyArgs,
    1 => TupleArgs(v0),
    2 => Named(v0),
});

codec_enum!(RttiKind {
    0 => Empty,
    1 => Tuple,
    2 => Struct,
});

codec_enum!(Inline {
    0 => Empty,
    1 => Unit,
    2 => Bool(v0),
    3 => Char(v0),
    4 => Signed(v0),
    5 => Unsigned(v0),
    6 => Float(v0),
    7 => Type(v0),
    8 => Ordering(v0),
    9 => Hash(v0),
});

codec_enum!(ConstNodeKind {
    0 => Inline(v0),
    1 => String(v0),
    2 => Bytes(v0),
    3 => Instance { hash, variant_hash, fields },
    4 => Object { keys },
});

codec_struct!(Logic {
    storage,
    functions,
    static_strings,
    static_bytes,
    static_object_keys,
    drop_sets,
    rtti,
    constants,
    globals,
    globals_rev,
});

codec_struct!(DebugInfo {
    instructions,
    functions,
    functions_rev,
    hash_to_ident,
    globals,
    declared,
});

codec_struct!(DebugInst {
    source_id,
    span,
    comment,
    labels,
});

codec_struct!(DebugSignature { path, args });

codec_struct!(DebugGlobal { path });

codec_struct!(Rtti {
    kind,
    hash,
    variant_hash,
    item,
    fields,
});

impl Encode for DebugLabel {
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        write_str(self.name(), encoder)?;
        self.index().encode(encoder)?;
        self.raw_jump().encode(encoder)
    }
}

impl Decode for DebugLabel {
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let name = Cow::Owned(String::decode(decoder)?);
        let index = Decode::decode(decoder)?;
        let jump = Decode::decode(decoder)?;
        Ok(Self::from_parts(name, index, jump))
    }
}

impl Encode for ItemBuf {
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        encoder.write_count(self.iter().count())?;

        for component in self.iter() {
            match component {
                ComponentRef::Crate(name) => {
                    0u8.encode(encoder)?;
                    write_str(name, encoder)?;
                }
                ComponentRef::Str(name) => {
                    1u8.encode(encoder)?;
                    write_str(name, encoder)?;
                }
                ComponentRef::Id(id) => {
                    2u8.encode(encoder)?;
                    id.encode(encoder)?;
                }
            }
        }

        Ok(())
    }
}

impl Decode for ItemBuf {
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let len = decoder.read_count()?;
        let mut item = Self::new();

        for _ in 0..len {
            let tag = u8::decode(decoder)?;

            let component = match tag {
                0 | 1 => {
                    let name = read_str(decoder)?;

                    if name.len() >= Item::MAX_DATA {
                        return Err(UnitFormatError::invalid("item component exceeds MAX_DATA"));
                    }

                    // Each string component carries a 2-byte tag at both ends
                    // and may trigger Vec doubling on push.
                    let charge = name
                        .len()
                        .checked_add(4)
                        .and_then(|n| n.checked_mul(4))
                        .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
                    decoder.charge(charge)?;

                    if tag == 0 {
                        ComponentRef::Crate(name)
                    } else {
                        ComponentRef::Str(name)
                    }
                }
                2 => {
                    let id = usize::decode(decoder)?;

                    if id >= Item::MAX_DATA {
                        return Err(UnitFormatError::invalid("item id exceeds MAX_DATA"));
                    }

                    decoder.charge(16)?;
                    ComponentRef::Id(id)
                }
                _ => return Err(UnitFormatError::invalid("invalid item component tag")),
            };

            item.push(component)?;
        }

        Ok(item)
    }
}

impl Encode for SourceId {
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        self.into_index().encode(encoder)
    }
}

impl Decode for SourceId {
    #[inline]
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        Ok(Self::new(u32::decode(decoder)?))
    }
}

impl Encode for Span {
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        self.start.0.encode(encoder)?;
        self.end.0.encode(encoder)
    }
}

impl Decode for Span {
    #[inline]
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let start = u32::decode(decoder)?;
        let end = u32::decode(decoder)?;

        if start > end {
            return Err(UnitFormatError::invalid("inverted span range"));
        }

        Ok(Self {
            start: ByteIndex(start),
            end: ByteIndex(end),
        })
    }
}

impl Encode for StaticString {
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        write_str(self.as_ref(), encoder)
    }
}

impl Decode for StaticString {
    #[inline]
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let value = read_str(decoder)?;
        decoder.charge(value.len())?;
        Ok(Self::new(value)?)
    }
}

impl Encode for ConstValueBuf {
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        let nodes = self.kinds().len();
        let depth = self.height() as usize;

        if nodes > encoder.limits().constants.max_nodes
            || depth > encoder.limits().constants.max_depth
        {
            return Err(UnitFormatError::limit("constant exceeds configured limits"));
        }

        encoder.record_const(depth, nodes);
        encoder.write_count(nodes)?;

        for kind in self.kinds() {
            kind.encode(encoder)?;
        }

        Ok(())
    }
}

impl Decode for ConstValueBuf {
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let len = decoder.read_count()?;

        if len == 0 {
            return Err(UnitFormatError::invalid("constant value is empty"));
        }

        if len > decoder.limits().constants.max_nodes {
            return Err(UnitFormatError::limit("constant exceeds max_nodes"));
        }

        decoder.charge_array::<ConstNodeKind>(len)?;
        let scratch = Self::from_kinds_scratch_bytes(len)
            .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
        decoder.charge(scratch)?;

        let mut kinds = Vec::try_with_capacity(len)?;

        for _ in 0..len {
            let kind = ConstNodeKind::decode(decoder)?;

            match &kind {
                ConstNodeKind::Inline(Inline::Empty) => {
                    return Err(UnitFormatError::invalid("constant cannot contain empty"));
                }
                ConstNodeKind::Object { keys }
                    if keys.windows(2).any(|pair| matches!(pair, [a, b] if a >= b)) =>
                {
                    return Err(UnitFormatError::invalid(
                        "constant object keys must be strictly increasing",
                    ));
                }
                _ => {}
            }

            kinds.try_push(kind)?;
        }

        Self::from_kinds(kinds, &decoder.limits().constants).map_err(|error| match error {
            ConstNodesError::Alloc(error) => error.into(),
            ConstNodesError::TooDeep { .. } | ConstNodesError::TooLarge { .. } => {
                UnitFormatError::limit("constant exceeds configured limits")
            }
            ConstNodesError::Empty | ConstNodesError::Malformed => {
                UnitFormatError::invalid("constant value is not a tree")
            }
        })
    }
}

#[cfg(all(test, not(miri)))]
mod tests {
    use crate::alloc::{Box, Vec};
    use crate::runtime::{ConstValueBuf, Inline, OwnedTuple};
    use crate::{Hash, TypeHash};

    use super::super::{Endian, MemoryBudget, UnitLimits};
    use super::{ConstNodeKind, Decode, Decoder, Encode, Encoder};

    /// Without this, corrupted constant arrays (empty, dangling children,
    /// extra roots, empty inline placeholders, or unsorted object keys) could
    /// be accepted when decoding a unit.
    #[test]
    fn malformed_serialized_constants_are_rejected() {
        let parent = || ConstNodeKind::Instance {
            hash: OwnedTuple::HASH,
            variant_hash: Hash::EMPTY,
            fields: 1,
        };
        let leaf = || ConstNodeKind::Inline(Inline::Unit);

        let mut cases = Vec::new();
        cases.try_push(Vec::new()).unwrap();
        cases.try_push(Vec::try_from([parent()]).unwrap()).unwrap();
        cases
            .try_push(Vec::try_from([leaf(), leaf()]).unwrap())
            .unwrap();
        cases
            .try_push(Vec::try_from([ConstNodeKind::Inline(Inline::Empty)]).unwrap())
            .unwrap();

        for names in [["a", "a"], ["z", "a"]] {
            let keys = Box::try_from([
                Box::try_from(names[0]).unwrap(),
                Box::try_from(names[1]).unwrap(),
            ])
            .unwrap();
            cases
                .try_push(Vec::try_from([ConstNodeKind::Object { keys }, leaf(), leaf()]).unwrap())
                .unwrap();
        }

        let limits = UnitLimits::DEFAULT;

        for kinds in cases {
            let mut bytes = Vec::new();
            let mut budget = MemoryBudget::new(limits.max_memory);
            let mut encoder = Encoder::writing(&mut bytes, Endian::NATIVE, &limits, &mut budget);
            kinds.encode(&mut encoder).unwrap();

            let mut decode_budget = MemoryBudget::new(limits.max_memory);
            let mut decoder = Decoder::new(&bytes, Endian::NATIVE, &limits, &mut decode_budget);
            let error = ConstValueBuf::decode(&mut decoder).unwrap_err();
            assert!(error.is_invalid(), "{error}");
        }

        // Valid node count (1) followed by Inline tag (0) and invalid inline tag (255).
        let bad = [1, 0, 0, 0, 0, 255];
        let mut budget = MemoryBudget::new(limits.max_memory);
        let mut decoder = Decoder::new(&bad, Endian::NATIVE, &limits, &mut budget);
        let error = ConstValueBuf::decode(&mut decoder).unwrap_err();
        assert!(error.is_invalid(), "{error}");
    }
}
