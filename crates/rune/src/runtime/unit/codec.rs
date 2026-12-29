//! Low-level byte encoding primitives, endianness helpers, and opaque errors
//! for bytecode instructions.

mod instructions;

use core::cmp::Ordering;
use core::fmt;
use core::mem::size_of;
use core::num::{NonZeroU32, NonZeroUsize};

use crate::alloc::{self, Vec};
use crate::runtime::format::Flags;
use crate::runtime::inst::OpCode;
use crate::runtime::{Address, Output, Type};
use crate::Hash;

/// Byte order used to encode multi-byte operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Endian {
    /// Little-endian byte order.
    Little,
    /// Big-endian byte order.
    Big,
}

#[allow(dead_code)]
impl Endian {
    /// Native byte order of the host target.
    pub(crate) const NATIVE: Self = if cfg!(target_endian = "big") {
        Self::Big
    } else {
        Self::Little
    };

    #[inline(always)]
    pub(crate) const fn as_u8(self) -> u8 {
        match self {
            Self::Little => 0,
            Self::Big => 1,
        }
    }

    #[inline(always)]
    pub(crate) const fn from_u8(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Little),
            1 => Some(Self::Big),
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) const fn opposite(self) -> Self {
        match self {
            Self::Little => Self::Big,
            Self::Big => Self::Little,
        }
    }
}

/// Error raised when encoding or decoding a [`Unit`][super::Unit].
#[derive(Debug)]
pub(crate) struct UnitFormatError {
    kind: ErrorKind,
}

#[derive(Debug)]
enum ErrorKind {
    Invalid { reason: &'static str },
    Truncated,
    Limit { reason: &'static str },
    Alloc { error: alloc::Error },
}

impl UnitFormatError {
    #[inline]
    pub(crate) const fn invalid(reason: &'static str) -> Self {
        Self {
            kind: ErrorKind::Invalid { reason },
        }
    }

    #[inline]
    pub(crate) const fn truncated() -> Self {
        Self {
            kind: ErrorKind::Truncated,
        }
    }

    #[inline]
    pub(crate) const fn limit(reason: &'static str) -> Self {
        Self {
            kind: ErrorKind::Limit { reason },
        }
    }

    /// Returns `true` if the payload or structure was invalid.
    #[inline]
    #[allow(dead_code)]
    pub(crate) fn is_invalid(&self) -> bool {
        matches!(self.kind, ErrorKind::Invalid { .. })
    }

    /// Returns `true` if the input ended unexpectedly.
    #[inline]
    #[allow(dead_code)]
    pub(crate) fn is_truncated(&self) -> bool {
        matches!(self.kind, ErrorKind::Truncated)
    }

    /// Returns `true` if a configured limit or integer bound was exceeded.
    #[inline]
    #[allow(dead_code)]
    pub(crate) fn is_limit(&self) -> bool {
        matches!(self.kind, ErrorKind::Limit { .. })
    }

    /// Returns `true` if memory allocation failed.
    #[inline]
    #[allow(dead_code)]
    pub(crate) fn is_alloc(&self) -> bool {
        matches!(self.kind, ErrorKind::Alloc { .. })
    }
}

impl From<alloc::Error> for UnitFormatError {
    #[inline]
    fn from(error: alloc::Error) -> Self {
        Self {
            kind: ErrorKind::Alloc { error },
        }
    }
}

impl From<alloc::alloc::AllocError> for UnitFormatError {
    #[inline]
    fn from(error: alloc::alloc::AllocError) -> Self {
        Self {
            kind: ErrorKind::Alloc {
                error: error.into(),
            },
        }
    }
}

impl fmt::Display for UnitFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            ErrorKind::Invalid { reason } => write!(f, "Invalid unit format: {reason}"),
            ErrorKind::Truncated => f.write_str("Truncated unit format"),
            ErrorKind::Limit { reason } => write!(f, "Unit limit exceeded: {reason}"),
            ErrorKind::Alloc { error } => error.fmt(f),
        }
    }
}

impl core::error::Error for UnitFormatError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match &self.kind {
            ErrorKind::Alloc { error } => Some(error),
            _ => None,
        }
    }
}

/// Sink for writing raw bytes in a specified endianness.
pub(crate) trait WriteBytes {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), UnitFormatError>;

    #[inline(always)]
    fn endian(&self) -> Endian {
        Endian::NATIVE
    }
}

/// Source for reading raw bytes in a specified endianness.
pub(crate) trait ReadBytes<'a> {
    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], UnitFormatError>;

    #[inline(always)]
    fn endian(&self) -> Endian {
        Endian::NATIVE
    }
}

/// Native-endian byte writer targeting a `Vec<u8>`.
pub(crate) struct ByteWriter<'a> {
    bytes: &'a mut Vec<u8>,
}

impl<'a> ByteWriter<'a> {
    #[inline]
    pub(crate) fn new(bytes: &'a mut Vec<u8>) -> Self {
        Self { bytes }
    }
}

impl WriteBytes for ByteWriter<'_> {
    #[inline(always)]
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), UnitFormatError> {
        self.bytes.try_extend_from_slice(bytes)?;
        Ok(())
    }
}

/// Zero-overhead native-endian byte reader used by the VM hot loop.
pub(crate) struct ByteReader<'a> {
    bytes: &'a [u8],
}

impl<'a> ByteReader<'a> {
    #[inline(always)]
    pub(crate) const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    #[inline(always)]
    pub(crate) const fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    #[inline(always)]
    pub(crate) const fn remaining(&self) -> usize {
        self.bytes.len()
    }

    #[inline(always)]
    pub(crate) fn read_opcode(&mut self) -> Result<OpCode, UnitFormatError> {
        let byte = u8::decode_fixed(self)?;
        OpCode::from_u8(byte).ok_or_else(|| UnitFormatError::invalid("invalid opcode"))
    }
}

impl<'a> ReadBytes<'a> for ByteReader<'a> {
    #[inline(always)]
    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], UnitFormatError> {
        let head = self
            .bytes
            .get(..len)
            .ok_or_else(UnitFormatError::truncated)?;
        self.bytes = self
            .bytes
            .get(len..)
            .ok_or_else(UnitFormatError::truncated)?;
        Ok(head)
    }
}

/// Byte reader with an explicit runtime byte order, used for portable headers
/// and load-time translation of foreign-endian units.
#[allow(dead_code)]
pub(crate) struct EndianReader<'a> {
    bytes: &'a [u8],
    endian: Endian,
}

#[allow(dead_code)]
impl<'a> EndianReader<'a> {
    #[inline]
    pub(crate) const fn new(bytes: &'a [u8], endian: Endian) -> Self {
        Self { bytes, endian }
    }

    #[inline]
    pub(crate) const fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    #[inline]
    pub(crate) const fn remaining(&self) -> usize {
        self.bytes.len()
    }
}

impl<'a> ReadBytes<'a> for EndianReader<'a> {
    #[inline]
    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], UnitFormatError> {
        let head = self
            .bytes
            .get(..len)
            .ok_or_else(UnitFormatError::truncated)?;
        self.bytes = self
            .bytes
            .get(len..)
            .ok_or_else(UnitFormatError::truncated)?;
        Ok(head)
    }

    #[inline(always)]
    fn endian(&self) -> Endian {
        self.endian
    }
}

/// Fixed-schema encoding for instruction operands (no allocations or limits).
pub(crate) trait FixedEncode {
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes;

    fn fixed_len(&self) -> usize;
}

/// Fixed-schema decoding for instruction operands (no allocations or limits).
pub(crate) trait FixedDecode: Sized {
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>;
}

macro_rules! fixed_int {
    ($($ty:ty),* $(,)?) => {
        $(
            impl FixedEncode for $ty {
                #[inline(always)]
                fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
                where
                    W: WriteBytes,
                {
                    let bytes = match writer.endian() {
                        Endian::Little => self.to_le_bytes(),
                        Endian::Big => self.to_be_bytes(),
                    };
                    writer.write_bytes(&bytes)
                }

                #[inline(always)]
                fn fixed_len(&self) -> usize {
                    size_of::<Self>()
                }
            }

            impl FixedDecode for $ty {
                #[inline(always)]
                fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
                where
                    R: ReadBytes<'a>,
                {
                    let bytes = reader.read_bytes(size_of::<Self>())?;
                    let array: [u8; size_of::<Self>()] = bytes
                        .try_into()
                        .map_err(|_| UnitFormatError::truncated())?;

                    Ok(match reader.endian() {
                        Endian::Little => Self::from_le_bytes(array),
                        Endian::Big => Self::from_be_bytes(array),
                    })
                }
            }
        )*
    };
}

macro_rules! fixed_enum {
    (
        $ty:ty {
            $( $tag:literal => $variant:ident $( ( $( $tup:ident ),* ) )? $( { $( $field:ident ),* $(,)? } )? ),* $(,)?
        }
    ) => {
        impl FixedEncode for $ty {
            #[inline(always)]
            fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
            where
                W: WriteBytes,
            {
                match self {
                    $(
                        Self::$variant $( ( $( $tup ),* ) )? $( { $( $field ),* } )? => {
                            ($tag as u8).encode_fixed(writer)?;
                            $( $( $tup.encode_fixed(writer)?; )* )?
                            $( $( $field.encode_fixed(writer)?; )* )?
                            Ok(())
                        }
                    )*
                }
            }

            #[inline]
            fn fixed_len(&self) -> usize {
                match self {
                    $(
                        Self::$variant $( ( $( $tup ),* ) )? $( { $( $field ),* } )? => {
                            #[allow(unused_mut)]
                            let mut len = 1usize;
                            $( $( len = len.saturating_add($tup.fixed_len()); )* )?
                            $( $( len = len.saturating_add($field.fixed_len()); )* )?
                            len
                        }
                    )*
                }
            }
        }

        impl FixedDecode for $ty {
            #[inline(always)]
            fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
            where
                R: ReadBytes<'a>,
            {
                let tag = u8::decode_fixed(reader)?;

                match tag {
                    $(
                        $tag => Ok(Self::$variant $( ( $( { let _ = stringify!($tup); FixedDecode::decode_fixed(reader)? } ),* ) )? $( { $( $field: FixedDecode::decode_fixed(reader)? ),* } )?),
                    )*
                    _ => Err(UnitFormatError::invalid(concat!(
                        "invalid ",
                        stringify!($ty),
                        " tag"
                    ))),
                }
            }
        }
    };
}

pub(crate) use fixed_enum;

fixed_int!(u16, u32, u64, i64, f64);

impl FixedEncode for u8 {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        writer.write_bytes(core::slice::from_ref(self))
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        1
    }
}

impl FixedDecode for u8 {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        let bytes = reader.read_bytes(1)?;
        bytes
            .first()
            .copied()
            .ok_or_else(UnitFormatError::truncated)
    }
}

impl FixedEncode for usize {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        let value = u32::try_from(*self)
            .map_err(|_| UnitFormatError::limit("integer exceeds u32 range"))?;
        value.encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u32>()
    }
}

impl FixedDecode for usize {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        let value = u32::decode_fixed(reader)?;
        usize::try_from(value).map_err(|_| UnitFormatError::limit("integer exceeds platform usize"))
    }
}

impl FixedEncode for bool {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        u8::from(*self).encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        1
    }
}

impl FixedDecode for bool {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        match u8::decode_fixed(reader)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(UnitFormatError::invalid("invalid boolean byte")),
        }
    }
}

impl FixedEncode for char {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        (*self as u32).encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u32>()
    }
}

impl FixedDecode for char {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        let scalar = u32::decode_fixed(reader)?;
        char::from_u32(scalar).ok_or_else(|| UnitFormatError::invalid("invalid char scalar"))
    }
}

impl<T> FixedEncode for Option<T>
where
    T: FixedEncode,
{
    #[inline]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        match self {
            Some(value) => {
                true.encode_fixed(writer)?;
                value.encode_fixed(writer)
            }
            None => false.encode_fixed(writer),
        }
    }

    #[inline]
    fn fixed_len(&self) -> usize {
        match self {
            Some(value) => 1usize.saturating_add(value.fixed_len()),
            None => 1,
        }
    }
}

impl<T> FixedDecode for Option<T>
where
    T: FixedDecode,
{
    #[inline]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        if bool::decode_fixed(reader)? {
            Ok(Some(T::decode_fixed(reader)?))
        } else {
            Ok(None)
        }
    }
}

impl<T, const N: usize> FixedEncode for [T; N]
where
    T: FixedEncode,
{
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        for value in self {
            value.encode_fixed(writer)?;
        }

        Ok(())
    }

    #[inline]
    fn fixed_len(&self) -> usize {
        let mut len = 0usize;

        for value in self {
            len = len.saturating_add(value.fixed_len());
        }

        len
    }
}

impl<T, const N: usize> FixedDecode for [T; N]
where
    T: FixedDecode + Default + Copy,
{
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        let mut out = [T::default(); N];

        for slot in &mut out {
            *slot = T::decode_fixed(reader)?;
        }

        Ok(out)
    }
}

impl FixedEncode for Hash {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.into_inner().encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u64>()
    }
}

impl FixedDecode for Hash {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        Ok(Hash::new(u64::decode_fixed(reader)?))
    }
}

impl FixedEncode for Type {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.into_hash().encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u64>()
    }
}

impl FixedDecode for Type {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        Ok(Type::new(Hash::decode_fixed(reader)?))
    }
}

impl FixedEncode for Address {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.as_u32().encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u32>()
    }
}

impl FixedDecode for Address {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        Ok(Address::from_u32(u32::decode_fixed(reader)?))
    }
}

impl FixedEncode for Output {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.as_u32().encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u32>()
    }
}

impl FixedDecode for Output {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        let raw = u32::decode_fixed(reader)?;

        if raw == u32::MAX {
            return Ok(Output::discard());
        }

        let offset = usize::try_from(raw)
            .map_err(|_| UnitFormatError::limit("output offset exceeds platform usize"))?;
        Output::try_keep(offset).ok_or_else(|| UnitFormatError::invalid("invalid output offset"))
    }
}

impl FixedEncode for NonZeroU32 {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.get().encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u32>()
    }
}

impl FixedDecode for NonZeroU32 {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        Self::new(u32::decode_fixed(reader)?)
            .ok_or_else(|| UnitFormatError::invalid("zero value for NonZeroU32"))
    }
}

impl FixedEncode for NonZeroUsize {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.get().encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u32>()
    }
}

impl FixedDecode for NonZeroUsize {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        Self::new(usize::decode_fixed(reader)?)
            .ok_or_else(|| UnitFormatError::invalid("zero value for NonZeroUsize"))
    }
}

impl FixedEncode for Ordering {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        let tag = match self {
            Self::Less => 0u8,
            Self::Equal => 1,
            Self::Greater => 2,
        };
        tag.encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        1
    }
}

impl FixedDecode for Ordering {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        match u8::decode_fixed(reader)? {
            0 => Ok(Self::Less),
            1 => Ok(Self::Equal),
            2 => Ok(Self::Greater),
            _ => Err(UnitFormatError::invalid("invalid Ordering tag")),
        }
    }
}

impl FixedEncode for Flags {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.into_u32().encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        size_of::<u32>()
    }
}

impl FixedDecode for Flags {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        let bits = u32::decode_fixed(reader)?;
        Self::from_bits(bits).ok_or_else(|| UnitFormatError::invalid("unknown format flags"))
    }
}

impl FixedEncode for OpCode {
    #[inline(always)]
    fn encode_fixed<W>(&self, writer: &mut W) -> Result<(), UnitFormatError>
    where
        W: WriteBytes,
    {
        self.as_u8().encode_fixed(writer)
    }

    #[inline(always)]
    fn fixed_len(&self) -> usize {
        1
    }
}

impl FixedDecode for OpCode {
    #[inline(always)]
    fn decode_fixed<'a, R>(reader: &mut R) -> Result<Self, UnitFormatError>
    where
        R: ReadBytes<'a>,
    {
        let byte = u8::decode_fixed(reader)?;
        Self::from_u8(byte).ok_or_else(|| UnitFormatError::invalid("invalid opcode"))
    }
}
