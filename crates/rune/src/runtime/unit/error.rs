//! Errors raised while encoding, decoding, or validating a [`Unit`][super::Unit].

use core::num::TryFromIntError;
use core::str::Utf8Error;

use crate::alloc;

/// Error raised when encoding or decoding a [`Unit`][super::Unit].
#[derive(because::Error)]
pub struct UnitFormatError {
    message: ErrorMessage,
    source: Option<ErrorSource>,
}

impl UnitFormatError {
    /// Returns `true` if the payload or structure was invalid.
    #[inline]
    pub fn is_invalid(&self) -> bool {
        matches!(self.message.category(), ErrorCategory::Invalid)
    }

    /// Returns `true` if the input ended unexpectedly.
    #[inline]
    pub fn is_truncated(&self) -> bool {
        matches!(self.message.category(), ErrorCategory::Truncated)
    }

    /// Returns `true` if a configured limit or integer bound was exceeded.
    #[inline]
    pub fn is_limit(&self) -> bool {
        matches!(self.message.category(), ErrorCategory::Limit)
    }

    /// Returns `true` if memory allocation failed.
    #[inline]
    pub fn is_alloc(&self) -> bool {
        matches!(self.message.category(), ErrorCategory::Alloc)
    }
}

impl From<alloc::Error> for UnitFormatError {
    #[inline]
    fn from(error: alloc::Error) -> Self {
        Self {
            message: ErrorMessage::Allocating,
            source: Some(ErrorSource::Alloc(error)),
        }
    }
}

impl From<alloc::alloc::AllocError> for UnitFormatError {
    #[inline]
    fn from(error: alloc::alloc::AllocError) -> Self {
        Self::from(alloc::Error::from(error))
    }
}

enum ErrorCategory {
    Invalid,
    Truncated,
    Limit,
    Alloc,
}

#[derive(Debug, because::Source)]
enum ErrorSource {
    Alloc(alloc::Error),
    Utf8(Utf8Error),
    TryFromInt(TryFromIntError),
}

#[derive(because::Message)]
pub(crate) enum ErrorMessage {
    #[message("Allocating memory")]
    Allocating,
    #[message("Truncated unit format")]
    Truncated,
    #[message("Container exceeds max_bytes")]
    ContainerExceedsMaxBytes,
    #[message("Memory budget exceeded")]
    MemoryBudgetExceeded,
    #[message("Allocation size overflow")]
    AllocationSizeOverflow,
    #[message("Collection exceeds max_items")]
    CollectionExceedsMaxItems,
    #[message("Integer exceeds u16 range")]
    IntegerExceedsU16,
    #[message("Integer exceeds u32 range")]
    IntegerExceedsU32,
    #[message("Integer exceeds u64 range")]
    IntegerExceedsU64,
    #[message("Integer exceeds platform usize")]
    IntegerExceedsUsize,
    #[message("Constant exceeds configured limits")]
    ConstantExceedsLimits,
    #[message("Unit header exceeds configured limits")]
    HeaderExceedsLimits,
    #[message("Too many encoded sections")]
    TooManySections,
    #[message("Section index exceeds u16 range")]
    SectionIndexTooLarge,
    #[message("Instruction byte offset exceeds u32")]
    InstructionOffsetTooLarge,
    #[message("Instruction count exceeds u32")]
    InstructionCountTooLarge,
    #[message("Instruction stream exceeds u32")]
    InstructionStreamTooLarge,
    #[message("Sort index overflow")]
    SortIndexOverflow,
    #[message("Bad unit magic")]
    BadMagic,
    #[message("Unsupported unit version {0}")]
    UnsupportedVersion(u32),
    #[message("Header keys must be strictly increasing")]
    HeaderKeysOutOfOrder,
    #[message("Unknown critical header key {0:#06x}")]
    UnknownCriticalHeaderKey(u16),
    #[message("Trailing bytes in header value")]
    TrailingHeaderBytes,
    #[message("Missing endianness header")]
    MissingHeaderEndian,
    #[message("Missing section index header")]
    MissingHeaderSections,
    #[message("Missing max constant depth header")]
    MissingHeaderMaxConstDepth,
    #[message("Missing max constant nodes header")]
    MissingHeaderMaxConstNodes,
    #[message("Missing max items header")]
    MissingHeaderMaxItems,
    #[message("Invalid endianness value {0}")]
    InvalidEndianness(u8),
    #[message("Section index length is not a multiple of entry size")]
    InvalidSectionIndexLength,
    #[message("Section types must be strictly increasing")]
    SectionTypesOutOfOrder,
    #[message("Section offset points inside preamble or header")]
    SectionOffsetInHeader,
    #[message("Overlapping section ranges")]
    OverlappingSections,
    #[message("Unknown critical section {0:#06x}")]
    UnknownCriticalSection(u16),
    #[message("Trailing bytes in container")]
    TrailingContainerBytes,
    #[message("Trailing bytes in section")]
    TrailingSectionBytes,
    #[message("Invalid section byte length")]
    InvalidSectionLength,
    #[message("Invalid UTF-8 string")]
    InvalidUtf8,
    #[message("Invalid boolean byte {0}")]
    InvalidBool(u8),
    #[message("Invalid char scalar {0:#x}")]
    InvalidChar(u32),
    #[message("Invalid Ordering tag {0}")]
    InvalidOrdering(u8),
    #[message("Invalid enum tag {0}")]
    InvalidEnumTag(u8),
    #[message("Invalid opcode {0}")]
    InvalidOpcode(u8),
    #[message("Unknown format flags {0:#x}")]
    UnknownFormatFlags(u32),
    #[message("Zero value for non-zero integer")]
    ZeroNonZeroValue,
    #[message("Invalid output offset")]
    InvalidOutputOffset,
    #[message("Map keys must be strictly increasing")]
    UnsortedMapKeys,
    #[message("Sort index out of bounds")]
    SortIndexOutOfBounds,
    #[message("Invalid item component tag {0}")]
    InvalidItemComponentTag(u8),
    #[message("Item component exceeds MAX_DATA")]
    ItemComponentTooLong,
    #[message("Inverted span range")]
    InvertedSpan,
    #[message("Constant value is empty")]
    EmptyConstant,
    #[message("Constant cannot contain empty inline value")]
    EmptyInlineInConstant,
    #[message("Constant object keys must be strictly increasing")]
    UnsortedConstantObjectKeys,
    #[message("Constant value is not a valid tree")]
    MalformedConstant,
    #[message("Instruction offset underflow")]
    InstructionOffsetUnderflow,
    #[message("Trailing bytes in instruction stream")]
    TrailingInstructionBytes,
    #[message("Register address out of bounds")]
    AddressOutOfBounds,
    #[message("Register range out of bounds")]
    RegisterRangeOutOfBounds,
    #[message("Invalid function entry metadata")]
    InvalidFunctionEntry,
    #[message("Function entry must start with Allocate")]
    FunctionEntryMissingAllocate,
    #[message("Struct RTTI missing")]
    MissingStructRtti,
    #[message("Invalid tuple struct constructor metadata")]
    InvalidTupleStructMetadata,
    #[message("Global slot out of bounds")]
    GlobalSlotOutOfBounds,
    #[message("Static object keys must be strictly increasing")]
    UnsortedStaticObjectKeys,
    #[message("RTTI map key mismatch")]
    RttiKeyMismatch,
    #[message("RTTI field index out of bounds")]
    RttiFieldIndexOutOfBounds,
    #[message("Duplicate RTTI field index")]
    DuplicateRttiFieldIndex,
    #[message("Debug global count exceeds unit globals")]
    DebugGlobalsExceedUnit,
    #[message("Debug instruction offset out of bounds")]
    DebugInstructionOutOfBounds,
    #[message("Debug label jump out of bounds")]
    DebugLabelJumpOutOfBounds,
    #[message("Invalid reverse debug function entry")]
    InvalidDebugFunctionRev,
    #[message("Frame size exceeds limit")]
    FrameSizeExceedsLimit,
    #[message("Call offset target invalid")]
    InvalidCallTarget,
    #[message("Tuple index exceeds limit")]
    TupleIndexExceedsLimit,
    #[message("Static string slot out of bounds")]
    StaticStringSlotOutOfBounds,
    #[message("Static bytes slot out of bounds")]
    StaticBytesSlotOutOfBounds,
    #[message("Drop set index out of bounds")]
    DropSetOutOfBounds,
    #[message("Jump target invalid")]
    InvalidJumpTarget,
    #[message("Object key slot out of bounds")]
    ObjectKeySlotOutOfBounds,
    #[message("Sequence match length exceeds limit")]
    SequenceMatchExceedsLimit,
    #[message("Iterator jump target invalid")]
    InvalidIterJumpTarget,
    #[message("Jump table index out of bounds")]
    JumpTableOutOfBounds,
}

impl ErrorMessage {
    #[inline]
    fn category(&self) -> ErrorCategory {
        match self {
            Self::Allocating => ErrorCategory::Alloc,
            Self::Truncated => ErrorCategory::Truncated,
            Self::ContainerExceedsMaxBytes
            | Self::MemoryBudgetExceeded
            | Self::AllocationSizeOverflow
            | Self::CollectionExceedsMaxItems
            | Self::IntegerExceedsU16
            | Self::IntegerExceedsU32
            | Self::IntegerExceedsU64
            | Self::IntegerExceedsUsize
            | Self::ConstantExceedsLimits
            | Self::HeaderExceedsLimits
            | Self::TooManySections
            | Self::SectionIndexTooLarge
            | Self::InstructionOffsetTooLarge
            | Self::InstructionCountTooLarge
            | Self::InstructionStreamTooLarge
            | Self::SortIndexOverflow => ErrorCategory::Limit,
            Self::BadMagic
            | Self::UnsupportedVersion(_)
            | Self::HeaderKeysOutOfOrder
            | Self::UnknownCriticalHeaderKey(_)
            | Self::TrailingHeaderBytes
            | Self::MissingHeaderEndian
            | Self::MissingHeaderSections
            | Self::MissingHeaderMaxConstDepth
            | Self::MissingHeaderMaxConstNodes
            | Self::MissingHeaderMaxItems
            | Self::InvalidEndianness(_)
            | Self::InvalidSectionIndexLength
            | Self::SectionTypesOutOfOrder
            | Self::SectionOffsetInHeader
            | Self::OverlappingSections
            | Self::UnknownCriticalSection(_)
            | Self::TrailingContainerBytes
            | Self::TrailingSectionBytes
            | Self::InvalidSectionLength
            | Self::InvalidUtf8
            | Self::InvalidBool(_)
            | Self::InvalidChar(_)
            | Self::InvalidOrdering(_)
            | Self::InvalidEnumTag(_)
            | Self::InvalidOpcode(_)
            | Self::UnknownFormatFlags(_)
            | Self::ZeroNonZeroValue
            | Self::InvalidOutputOffset
            | Self::UnsortedMapKeys
            | Self::SortIndexOutOfBounds
            | Self::InvalidItemComponentTag(_)
            | Self::ItemComponentTooLong
            | Self::InvertedSpan
            | Self::EmptyConstant
            | Self::EmptyInlineInConstant
            | Self::UnsortedConstantObjectKeys
            | Self::MalformedConstant
            | Self::InstructionOffsetUnderflow
            | Self::TrailingInstructionBytes
            | Self::AddressOutOfBounds
            | Self::RegisterRangeOutOfBounds
            | Self::InvalidFunctionEntry
            | Self::FunctionEntryMissingAllocate
            | Self::MissingStructRtti
            | Self::InvalidTupleStructMetadata
            | Self::GlobalSlotOutOfBounds
            | Self::UnsortedStaticObjectKeys
            | Self::RttiKeyMismatch
            | Self::RttiFieldIndexOutOfBounds
            | Self::DuplicateRttiFieldIndex
            | Self::DebugGlobalsExceedUnit
            | Self::DebugInstructionOutOfBounds
            | Self::DebugLabelJumpOutOfBounds
            | Self::InvalidDebugFunctionRev
            | Self::FrameSizeExceedsLimit
            | Self::InvalidCallTarget
            | Self::TupleIndexExceedsLimit
            | Self::StaticStringSlotOutOfBounds
            | Self::StaticBytesSlotOutOfBounds
            | Self::DropSetOutOfBounds
            | Self::InvalidJumpTarget
            | Self::ObjectKeySlotOutOfBounds
            | Self::SequenceMatchExceedsLimit
            | Self::InvalidIterJumpTarget
            | Self::JumpTableOutOfBounds => ErrorCategory::Invalid,
        }
    }
}
