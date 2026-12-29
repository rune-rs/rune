use crate::runtime::format::{Alignment, Flags, Type as FormatType};
use crate::runtime::inst::{
    InstArithmeticOp, InstBitwiseOp, InstOp, InstRange, InstShiftOp, InstTarget, InstValue,
    PanicReason,
};
use crate::runtime::{Call, FormatSpec};

use super::{fixed_enum, FixedDecode, FixedEncode, ReadBytes, UnitFormatError, WriteBytes};

fixed_enum!(PanicReason {
    0 => UnmatchedPattern,
});

fixed_enum!(Call {
    0 => Async,
    1 => Immediate,
    2 => Stream,
    3 => Generator,
});

fixed_enum!(Alignment {
    0 => Left,
    1 => Center,
    2 => Right,
});

fixed_enum!(FormatType {
    0 => Display,
    1 => Debug,
    2 => UpperHex,
    3 => LowerHex,
    4 => Binary,
    5 => Pointer,
});

fixed_enum!(InstArithmeticOp {
    0 => Add,
    1 => Sub,
    2 => Mul,
    3 => Div,
    4 => Rem,
});

fixed_enum!(InstBitwiseOp {
    0 => BitAnd,
    1 => BitXor,
    2 => BitOr,
});

fixed_enum!(InstShiftOp {
    0 => Shl,
    1 => Shr,
});

fixed_enum!(InstOp {
    0 => Lt,
    1 => Le,
    2 => Gt,
    3 => Ge,
    4 => Eq,
    5 => Neq,
    6 => As,
    7 => Is,
    8 => IsNot,
    9 => And,
    10 => Or,
});

fixed_enum!(InstValue {
    0 => Unit,
    1 => Bool(v0),
    2 => Char(v0),
    3 => Unsigned(v0),
    4 => Integer(v0),
    5 => Float(v0),
    6 => Type(v0),
    7 => Ordering(v0),
    8 => Hash(v0),
});

fixed_enum!(InstTarget {
    0 => Address(v0),
    1 => Field(v0, v1),
    2 => TupleField(v0, v1),
});

fixed_enum!(InstRange {
    0 => RangeFrom { start },
    1 => RangeFull,
    2 => RangeInclusive { start, end },
    3 => RangeToInclusive { end },
    4 => RangeTo { end },
    5 => Range { start, end },
});

impl FixedEncode for FormatSpec {
    #[inline]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.flags().encode_fixed(writer)?;
        self.fill().encode_fixed(writer)?;
        self.align().encode_fixed(writer)?;
        self.width().encode_fixed(writer)?;
        self.precision().encode_fixed(writer)?;
        self.format_type().encode_fixed(writer)
    }

    #[inline]
    fn fixed_len(&self) -> usize {
        self.flags()
            .fixed_len()
            .saturating_add(self.fill().fixed_len())
            .saturating_add(self.align().fixed_len())
            .saturating_add(self.width().fixed_len())
            .saturating_add(self.precision().fixed_len())
            .saturating_add(self.format_type().fixed_len())
    }
}

impl FixedDecode for FormatSpec {
    #[inline]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        let flags = Flags::decode_fixed(reader)?;
        let fill = char::decode_fixed(reader)?;
        let align = Alignment::decode_fixed(reader)?;
        let width = FixedDecode::decode_fixed(reader)?;
        let precision = FixedDecode::decode_fixed(reader)?;
        let format_type = FormatType::decode_fixed(reader)?;

        Ok(Self::from_parts(
            flags,
            fill,
            align,
            width,
            precision,
            format_type,
        ))
    }
}
