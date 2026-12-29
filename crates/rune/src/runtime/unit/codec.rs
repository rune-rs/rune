//! Container codec primitives, endianness handling, limits, memory accounting,
//! and opaque error type.

mod collections;
mod instructions;
mod metadata;

use core::cmp::Ordering;
use core::fmt;
use core::mem::size_of;
use core::num::{NonZeroU32, NonZeroUsize};

use crate::alloc::{self, Vec};
use crate::runtime::format::Flags;
use crate::runtime::inst::OpCode;
use crate::runtime::{Address, ConstLimits, Output, Type};
use crate::Hash;

pub(crate) use self::collections::{read_str, write_str};

/// Byte order used to encode multi-byte operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    /// Little-endian byte order.
    Little,
    /// Big-endian byte order.
    Big,
}

impl Endian {
    /// Native byte order of the host target.
    pub const NATIVE: Self = if cfg!(target_endian = "big") {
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

    /// Return the opposite byte order.
    #[inline(always)]
    pub const fn opposite(self) -> Self {
        match self {
            Self::Little => Self::Big,
            Self::Big => Self::Little,
        }
    }
}

/// Error raised when encoding or decoding a [`Unit`][super::Unit].
#[derive(Debug)]
pub struct UnitFormatError {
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
    pub fn is_invalid(&self) -> bool {
        matches!(self.kind, ErrorKind::Invalid { .. })
    }

    /// Returns `true` if the input ended unexpectedly.
    #[inline]
    pub fn is_truncated(&self) -> bool {
        matches!(self.kind, ErrorKind::Truncated)
    }

    /// Returns `true` if a configured limit or integer bound was exceeded.
    #[inline]
    pub fn is_limit(&self) -> bool {
        matches!(self.kind, ErrorKind::Limit { .. })
    }

    /// Returns `true` if memory allocation failed.
    #[inline]
    pub fn is_alloc(&self) -> bool {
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

/// Resource limits for unit encoding and decoding.
///
/// The memory budget conservatively bounds cumulative allocation requests,
/// including temporary sorting and validation buffers. Caller-owned input
/// bytes, the existing unit, and allocator bookkeeping are excluded.
#[derive(Debug, Clone, Copy)]
pub struct UnitLimits {
    /// Maximum container size in bytes.
    pub(crate) max_bytes: usize,
    /// Maximum cumulative allocation budget in bytes.
    pub(crate) max_memory: usize,
    /// Maximum entries in any collection or instruction operand count.
    pub(crate) max_items: usize,
    /// Limits on each constant tree.
    pub(crate) constants: ConstLimits,
    /// Include or decode the optional debug section.
    pub(crate) debug: bool,
}

impl UnitLimits {
    /// Default unit limits.
    pub const DEFAULT: Self = Self {
        max_bytes: 64 << 20,
        max_memory: 256 << 20,
        max_items: 1 << 20,
        constants: ConstLimits::DEFAULT,
        debug: true,
    };

    /// Construct unit limits using [`Self::DEFAULT`].
    #[inline]
    pub const fn new() -> Self {
        Self::DEFAULT
    }

    /// Maximum container size in bytes.
    #[inline]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Set the maximum container size in bytes.
    #[inline]
    pub const fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Maximum cumulative allocation budget in bytes.
    #[inline]
    pub const fn max_memory(&self) -> usize {
        self.max_memory
    }

    /// Set the maximum cumulative allocation budget in bytes.
    #[inline]
    pub const fn with_max_memory(mut self, max_memory: usize) -> Self {
        self.max_memory = max_memory;
        self
    }

    /// Maximum entries in any collection or instruction operand count.
    #[inline]
    pub const fn max_items(&self) -> usize {
        self.max_items
    }

    /// Set the maximum entries in any collection or instruction operand count.
    #[inline]
    pub const fn with_max_items(mut self, max_items: usize) -> Self {
        self.max_items = max_items;
        self
    }

    /// Limits on each constant tree.
    #[inline]
    pub const fn constants(&self) -> ConstLimits {
        self.constants
    }

    /// Set limits on each constant tree.
    #[inline]
    pub const fn with_constants(mut self, constants: ConstLimits) -> Self {
        self.constants = constants;
        self
    }

    /// Whether the optional debug section is included or decoded.
    #[inline]
    pub const fn debug(&self) -> bool {
        self.debug
    }

    /// Set whether to include or decode the optional debug section.
    #[inline]
    pub const fn with_debug(mut self, debug: bool) -> Self {
        self.debug = debug;
        self
    }
}

impl Default for UnitLimits {
    #[inline]
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Remaining cumulative allocation budget shared across validation and codec
/// passes.
pub(crate) struct MemoryBudget {
    remaining: usize,
}

impl MemoryBudget {
    #[inline]
    pub(crate) const fn new(limit: usize) -> Self {
        Self { remaining: limit }
    }

    #[inline]
    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), UnitFormatError> {
        self.remaining = self
            .remaining
            .checked_sub(bytes)
            .ok_or_else(|| UnitFormatError::limit("memory budget exceeded"))?;
        Ok(())
    }

    #[inline]
    pub(crate) fn charge_array<T>(&mut self, count: usize) -> Result<(), UnitFormatError> {
        let bytes = count
            .checked_mul(size_of::<T>())
            .ok_or_else(|| UnitFormatError::limit("allocation size overflow"))?;
        self.charge(bytes)
    }
}

/// High-water marks observed while measuring a unit for header generation.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct HighWaterMarks {
    pub(crate) max_depth: usize,
    pub(crate) max_nodes: usize,
    pub(crate) max_items: usize,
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

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.bytes.len()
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
pub(crate) struct EndianReader<'a> {
    bytes: &'a [u8],
    endian: Endian,
}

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

enum EncoderSink<'a> {
    Measure,
    Write { bytes: &'a mut Vec<u8> },
}

/// Stateful container encoder that supports a zero-allocation measuring pass.
pub(crate) struct Encoder<'a> {
    sink: EncoderSink<'a>,
    endian: Endian,
    len: usize,
    limits: &'a UnitLimits,
    budget: &'a mut MemoryBudget,
    marks: HighWaterMarks,
}

impl<'a> Encoder<'a> {
    #[inline]
    pub(crate) fn measuring(
        endian: Endian,
        limits: &'a UnitLimits,
        budget: &'a mut MemoryBudget,
    ) -> Self {
        Self {
            sink: EncoderSink::Measure,
            endian,
            len: 0,
            limits,
            budget,
            marks: HighWaterMarks::default(),
        }
    }

    #[inline]
    pub(crate) fn writing(
        bytes: &'a mut Vec<u8>,
        endian: Endian,
        limits: &'a UnitLimits,
        budget: &'a mut MemoryBudget,
    ) -> Self {
        Self {
            sink: EncoderSink::Write { bytes },
            endian,
            len: 0,
            limits,
            budget,
            marks: HighWaterMarks::default(),
        }
    }

    #[inline]
    pub(crate) fn is_measuring(&self) -> bool {
        matches!(self.sink, EncoderSink::Measure)
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) fn limits(&self) -> &UnitLimits {
        self.limits
    }

    #[inline]
    pub(crate) fn high_water_marks(&self) -> HighWaterMarks {
        self.marks
    }

    #[inline]
    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), UnitFormatError> {
        self.budget.charge(bytes)
    }

    #[inline]
    pub(crate) fn write_count(&mut self, count: usize) -> Result<(), UnitFormatError> {
        if count > self.limits.max_items {
            return Err(UnitFormatError::limit("collection exceeds max_items"));
        }

        self.marks.max_items = self.marks.max_items.max(count);
        count.encode(self)
    }

    #[inline]
    pub(crate) fn record_const(&mut self, depth: usize, nodes: usize) {
        self.marks.max_depth = self.marks.max_depth.max(depth);
        self.marks.max_nodes = self.marks.max_nodes.max(nodes);
    }
}

impl WriteBytes for Encoder<'_> {
    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), UnitFormatError> {
        self.len = self
            .len
            .checked_add(bytes.len())
            .filter(|n| *n <= self.limits.max_bytes)
            .ok_or_else(|| UnitFormatError::limit("container exceeds max_bytes"))?;

        if let EncoderSink::Write { bytes: out } = &mut self.sink {
            out.try_extend_from_slice(bytes)?;
        }

        Ok(())
    }

    #[inline(always)]
    fn endian(&self) -> Endian {
        self.endian
    }
}

/// Stateful container decoder enforcing limits and allocation accounting.
pub(crate) struct Decoder<'a> {
    reader: EndianReader<'a>,
    limits: &'a UnitLimits,
    budget: &'a mut MemoryBudget,
}

impl<'a> Decoder<'a> {
    #[inline]
    pub(crate) fn new(
        bytes: &'a [u8],
        endian: Endian,
        limits: &'a UnitLimits,
        budget: &'a mut MemoryBudget,
    ) -> Self {
        Self {
            reader: EndianReader::new(bytes, endian),
            limits,
            budget,
        }
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.reader.is_empty()
    }

    #[inline]
    pub(crate) fn limits(&self) -> &UnitLimits {
        self.limits
    }

    #[inline]
    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), UnitFormatError> {
        self.budget.charge(bytes)
    }

    #[inline]
    pub(crate) fn charge_array<T>(&mut self, count: usize) -> Result<(), UnitFormatError> {
        self.budget.charge_array::<T>(count)
    }

    #[inline]
    pub(crate) fn read_count(&mut self) -> Result<usize, UnitFormatError> {
        let count = usize::decode(self)?;

        if count > self.limits.max_items {
            return Err(UnitFormatError::limit("collection exceeds max_items"));
        }

        // Every encoded element consumes at least one byte.
        if count > self.reader.remaining() {
            return Err(UnitFormatError::truncated());
        }

        Ok(count)
    }
}

impl<'a> ReadBytes<'a> for Decoder<'a> {
    #[inline]
    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], UnitFormatError> {
        self.reader.read_bytes(len)
    }

    #[inline(always)]
    fn endian(&self) -> Endian {
        self.reader.endian()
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

/// Container-level encoding with limit checks and allocation accounting.
pub(crate) trait Encode {
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError>;
}

/// Container-level decoding with limit checks and allocation accounting.
pub(crate) trait Decode: Sized {
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError>;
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

macro_rules! forward_fixed {
    ($($ty:ty),* $(,)?) => {
        $(
            impl Encode for $ty {
                #[inline]
                fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
                    self.encode_fixed(encoder)
                }
            }

            impl Decode for $ty {
                #[inline]
                fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
                    Self::decode_fixed(decoder)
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

macro_rules! codec_struct {
    (
        $ty:ty {
            $( $field:ident ),* $(,)?
        }
    ) => {
        impl Encode for $ty {
            fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
                $(
                    self.$field.encode(encoder)?;
                )*
                Ok(())
            }
        }

        impl Decode for $ty {
            fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
                Ok(Self {
                    $(
                        $field: Decode::decode(decoder)?,
                    )*
                })
            }
        }
    };
}

macro_rules! codec_enum {
    (
        $ty:ty {
            $( $tag:literal => $variant:ident $( ( $( $tup:ident ),* ) )? $( { $( $field:ident ),* $(,)? } )? ),* $(,)?
        }
    ) => {
        impl Encode for $ty {
            fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
                match self {
                    $(
                        Self::$variant $( ( $( $tup ),* ) )? $( { $( $field ),* } )? => {
                            ($tag as u8).encode(encoder)?;
                            $( $( $tup.encode(encoder)?; )* )?
                            $( $( $field.encode(encoder)?; )* )?
                            Ok(())
                        }
                    )*
                }
            }
        }

        impl Decode for $ty {
            fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
                let tag = u8::decode(decoder)?;

                match tag {
                    $(
                        $tag => Ok(Self::$variant $( ( $( { let _ = stringify!($tup); Decode::decode(decoder)? } ),* ) )? $( { $( $field: Decode::decode(decoder)? ),* } )?),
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

pub(crate) use codec_enum;
pub(crate) use codec_struct;
pub(crate) use fixed_enum;

fixed_int!(u16, u32, u64, i64, f64);
forward_fixed!(
    u8,
    u16,
    u32,
    u64,
    i64,
    f64,
    usize,
    bool,
    char,
    Hash,
    Type,
    Address,
    Output,
    NonZeroU32,
    NonZeroUsize,
    Ordering,
    crate::runtime::Call,
);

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

impl<T> Encode for Option<T>
where
    T: Encode,
{
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        match self {
            Some(value) => {
                true.encode(encoder)?;
                value.encode(encoder)
            }
            None => false.encode(encoder),
        }
    }
}

impl<T> Decode for Option<T>
where
    T: Decode,
{
    #[inline]
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        if bool::decode(decoder)? {
            Ok(Some(T::decode(decoder)?))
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
