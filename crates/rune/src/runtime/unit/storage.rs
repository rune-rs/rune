use core::fmt;
#[cfg(feature = "cli")]
use core::mem::size_of;

use crate as rune;
use crate::alloc::prelude::*;
use crate::alloc::{self, Vec};
use crate::runtime::Inst;

use super::codec::{ByteReader, ByteWriter, ErrorMessage, UnitFormatError};

/// Compact native-endian bytecode stream with an instruction-boundary table for
/// diagnostics and validation.
#[derive(Debug, TryClone, Default)]
pub struct Instructions {
    bytes: Vec<u8>,
    offsets: Vec<u32>,
}

impl Instructions {
    /// Current byte offset where the next instruction will be appended.
    #[inline]
    pub(crate) fn offset(&self) -> usize {
        self.bytes.len()
    }

    /// Encode a single instruction in native byte order.
    #[inline]
    pub(crate) fn encode(&mut self, inst: Inst) -> Result<(), EncodeError> {
        let start = self.bytes.len();
        let offset = u32::try_from(start).map_err(|_| EncodeError {
            error: ErrorMessage::InstructionOffsetTooLarge.into(),
        })?;

        if u32::try_from(self.offsets.len()).is_err() {
            return Err(EncodeError {
                error: ErrorMessage::InstructionCountTooLarge.into(),
            });
        }

        self.offsets.try_reserve(1)?;

        let mut writer = ByteWriter::new(&mut self.bytes);

        if let Err(error) = inst.encode_into(&mut writer) {
            self.bytes.truncate(start);
            return Err(EncodeError { error });
        }

        if u32::try_from(self.bytes.len()).is_err() {
            self.bytes.truncate(start);
            return Err(EncodeError {
                error: ErrorMessage::InstructionStreamTooLarge.into(),
            });
        }

        self.offsets.try_push(offset)?;
        Ok(())
    }

    /// Byte length of the instruction stream.
    #[inline]
    pub(crate) fn end(&self) -> usize {
        self.bytes.len()
    }

    /// Number of instructions stored.
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.offsets.len()
    }

    /// Raw native-endian instruction bytes.
    #[inline]
    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Construct from pre-validated native-endian bytes and boundary offsets.
    #[inline]
    pub(crate) fn from_parts(bytes: Vec<u8>, offsets: Vec<u32>) -> Self {
        Self { bytes, offsets }
    }

    /// Return a native-endian cursor positioned at byte offset `ip`.
    #[inline(always)]
    pub(crate) fn cursor_at(&self, ip: usize) -> Option<ByteReader<'_>> {
        if ip < self.bytes.len() {
            self.bytes.get(ip..).map(ByteReader::new)
        } else {
            None
        }
    }

    #[cfg(feature = "cli")]
    #[inline]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
            .len()
            .saturating_add(self.offsets.len().saturating_mul(size_of::<u32>()))
    }

    /// Decode the instruction starting at byte offset `ip` along with its byte
    /// length.
    #[cfg(any(feature = "cli", test))]
    #[inline]
    pub(crate) fn get(&self, ip: usize) -> Result<Option<(Inst, usize)>, BadInstruction> {
        let Some(mut reader) = self.cursor_at(ip) else {
            return Ok(None);
        };

        let start = reader.remaining();
        let inst = Inst::decode_from(&mut reader).map_err(|_| BadInstruction { ip })?;
        let len = start.wrapping_sub(reader.remaining());
        Ok(Some((inst, len)))
    }

    /// Iterate over all `(byte_ip, inst)` pairs in order.
    #[cfg(any(feature = "emit", test))]
    #[inline]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (usize, Inst)> + '_ {
        let mut reader = ByteReader::new(&self.bytes);

        core::iter::from_fn(move || {
            if reader.is_empty() {
                return None;
            }

            let ip = self.bytes.len().checked_sub(reader.remaining())?;
            let inst = Inst::decode_from(&mut reader).ok()?;
            Some((ip, inst))
        })
    }

    /// Return the byte offset of the instruction immediately preceding `ip`.
    #[inline]
    pub(crate) fn before(&self, ip: usize) -> Option<usize> {
        if ip == self.bytes.len() {
            return self.offsets.last().map(|&offset| offset as usize);
        }

        let target = u32::try_from(ip).ok()?;
        let index = self.offsets.binary_search(&target).ok()?;
        let prev = index.checked_sub(1)?;
        self.offsets.get(prev).map(|&offset| offset as usize)
    }

    /// Returns `true` if `offset` points at the start of an instruction.
    #[inline]
    pub(crate) fn is_valid_offset(&self, offset: usize) -> bool {
        u32::try_from(offset).is_ok_and(|target| self.offsets.binary_search(&target).is_ok())
    }

    /// Validate a jump destination byte offset.
    #[inline(always)]
    pub(crate) fn translate(&self, jump: usize) -> Result<usize, BadJump> {
        if jump < self.bytes.len() {
            Ok(jump)
        } else {
            Err(BadJump { jump })
        }
    }
}

/// An error raised when encoding an instruction.
#[derive(Debug)]
pub struct EncodeError {
    error: UnitFormatError,
}

impl From<alloc::Error> for EncodeError {
    #[inline]
    fn from(error: alloc::Error) -> Self {
        Self {
            error: error.into(),
        }
    }
}

impl fmt::Display for EncodeError {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl core::error::Error for EncodeError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        core::error::Error::source(&self.error)
    }
}

/// Error indicating that a bad instruction was located at the given instruction
/// pointer.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct BadInstruction {
    pub(crate) ip: usize,
}

impl fmt::Display for BadInstruction {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bad instruction at byte offset {}", self.ip)
    }
}

impl core::error::Error for BadInstruction {}

/// Error indicating that a bad jump target was encountered.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct BadJump {
    pub(crate) jump: usize,
}

impl fmt::Display for BadJump {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bad jump target {}", self.jump)
    }
}

impl core::error::Error for BadJump {}

#[cfg(all(test, not(miri)))]
mod tests {
    use core::mem::size_of;
    use core::num::NonZeroUsize;

    use crate::alloc::prelude::*;
    use crate::alloc::Vec;
    use crate::runtime::format::{Alignment, Flags, FormatSpec, Type};
    use crate::runtime::inst::{
        InstArithmeticOp, InstBitwiseOp, InstOp, InstRange, InstShiftOp, InstTarget, InstValue,
        Kind, PanicReason,
    };
    use crate::runtime::{Address, Call, Inst, Output};
    use crate::Hash;

    use super::Instructions;

    /// Without this an opcode could encode differently from how the VM decodes
    /// it, or `before()` could fail to map back to the preceding instruction's
    /// byte offset for diagnostics.
    #[test]
    fn every_opcode_round_trips_with_byte_offsets() {
        let spec = FormatSpec::new(
            Flags::default(),
            'λ',
            Alignment::Right,
            NonZeroUsize::new(10),
            Some(0),
            Type::Debug,
        );
        let nan_bits = 0xfff8_0000_0000_0123u64;

        let kinds = [
            Kind::Allocate {
                size: u32::MAX as usize,
            },
            Kind::Not {
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Neg {
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Closure {
                hash: Hash::new(u64::MAX),
                addr: Address::new(7),
                count: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::CallOffset {
                offset: u32::MAX as usize,
                call: Call::Immediate,
                addr: Address::new(7),
                args: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::Call {
                hash: Hash::new(u64::MAX),
                addr: Address::new(7),
                args: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::CallAssociated {
                hash: Hash::new(u64::MAX),
                addr: Address::new(7),
                args: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::LoadInstanceFn {
                addr: Address::new(7),
                hash: Hash::new(u64::MAX),
                out: Output::keep(9),
            },
            Kind::CallFn {
                function: Address::new(7),
                addr: Address::new(7),
                args: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::IndexGet {
                target: Address::new(7),
                index: Address::new(7),
                out: Output::keep(9),
            },
            Kind::TupleIndexSet {
                target: Address::new(7),
                index: u32::MAX as usize,
                value: Address::new(7),
            },
            Kind::TupleIndexGetAt {
                addr: Address::new(7),
                index: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::TupleIndexGetBackAt {
                addr: Address::new(7),
                index: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::ObjectIndexSet {
                target: Address::new(7),
                slot: u32::MAX as usize,
                value: Address::new(7),
            },
            Kind::ObjectIndexGetAt {
                addr: Address::new(7),
                slot: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::IndexSet {
                target: Address::new(7),
                index: Address::new(7),
                value: Address::new(7),
            },
            Kind::Await {
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Select {
                addr: Address::new(7),
                table: u32::MAX as usize,
                value: Output::keep(9),
            },
            Kind::LoadFn {
                hash: Hash::new(u64::MAX),
                out: Output::keep(9),
            },
            Kind::Store {
                value: InstValue::Float(f64::from_bits(nan_bits)),
                out: Output::keep(9),
            },
            Kind::Copy {
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Move {
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Drop {
                set: u32::MAX as usize,
            },
            Kind::Swap {
                a: Address::new(7),
                b: Address::new(7),
            },
            Kind::Return {
                addr: Address::new(7),
            },
            Kind::ReturnUnit,
            Kind::Jump {
                jump: u32::MAX as usize,
            },
            Kind::JumpIf {
                cond: Address::new(7),
                jump: u32::MAX as usize,
            },
            Kind::JumpIfNot {
                cond: Address::new(7),
                jump: u32::MAX as usize,
            },
            Kind::Vec {
                addr: Address::new(7),
                count: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::Tuple1 {
                addr: [Address::new(2); 1],
                out: Output::keep(9),
            },
            Kind::Tuple2 {
                addr: [Address::new(2); 2],
                out: Output::keep(9),
            },
            Kind::Tuple3 {
                addr: [Address::new(2); 3],
                out: Output::keep(9),
            },
            Kind::Tuple4 {
                addr: [Address::new(2); 4],
                out: Output::keep(9),
            },
            Kind::Tuple {
                addr: Address::new(7),
                count: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::Environment {
                addr: Address::new(7),
                count: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::Object {
                addr: Address::new(7),
                slot: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::Range {
                range: InstRange::RangeInclusive {
                    start: Address::new(1),
                    end: Address::new(2),
                },
                out: Output::keep(9),
            },
            Kind::Struct {
                addr: Address::new(7),
                hash: Hash::new(u64::MAX),
                out: Output::keep(9),
            },
            Kind::ConstConstruct {
                addr: Address::new(7),
                hash: Hash::new(u64::MAX),
                count: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::String {
                slot: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::Bytes {
                slot: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::GlobalGet {
                slot: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::GlobalSet {
                slot: u32::MAX as usize,
                value: Address::new(7),
            },
            Kind::StringConcat {
                addr: Address::new(7),
                len: u32::MAX as usize,
                size_hint: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::Format {
                addr: Address::new(7),
                spec,
                out: Output::keep(9),
            },
            Kind::Try {
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::EqChar {
                addr: Address::new(7),
                value: 'λ',
                out: Output::keep(9),
            },
            Kind::EqSigned {
                addr: Address::new(7),
                value: i64::MIN,
                out: Output::keep(9),
            },
            Kind::EqUnsigned {
                addr: Address::new(7),
                value: u64::MAX,
                out: Output::keep(9),
            },
            Kind::EqBool {
                addr: Address::new(7),
                value: true,
                out: Output::keep(9),
            },
            Kind::EqString {
                addr: Address::new(7),
                slot: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::EqBytes {
                addr: Address::new(7),
                slot: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::MatchType {
                hash: Hash::new(u64::MAX),
                variant_hash: Hash::new(u64::MAX),
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::MatchSequence {
                hash: Hash::new(u64::MAX),
                len: u32::MAX as usize,
                exact: true,
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::MatchObject {
                slot: u32::MAX as usize,
                exact: true,
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Yield {
                addr: Address::new(7),
                out: Output::keep(9),
            },
            Kind::YieldUnit {
                out: Output::keep(9),
            },
            Kind::Op {
                op: InstOp::IsNot,
                a: Address::new(7),
                b: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Arithmetic {
                op: InstArithmeticOp::Rem,
                a: Address::new(7),
                b: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Bitwise {
                op: InstBitwiseOp::BitXor,
                a: Address::new(7),
                b: Address::new(7),
                out: Output::keep(9),
            },
            Kind::Shift {
                op: InstShiftOp::Shr,
                a: Address::new(7),
                b: Address::new(7),
                out: Output::keep(9),
            },
            Kind::AssignArithmetic {
                op: InstArithmeticOp::Rem,
                target: InstTarget::Field(Address::new(3), 4),
                rhs: Address::new(7),
            },
            Kind::AssignBitwise {
                op: InstBitwiseOp::BitXor,
                target: InstTarget::Field(Address::new(3), 4),
                rhs: Address::new(7),
            },
            Kind::AssignShift {
                op: InstShiftOp::Shr,
                target: InstTarget::Field(Address::new(3), 4),
                rhs: Address::new(7),
            },
            Kind::IterNext {
                addr: Address::new(7),
                jump: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::IterRangeNext {
                cur: Address::new(7),
                end: Address::new(8),
                jump: u32::MAX as usize,
                out: Output::keep(9),
            },
            Kind::Add {
                a: Address::new(7),
                b: Address::new(8),
                out: Output::keep(9),
            },
            Kind::Sub {
                a: Address::new(7),
                b: Address::new(8),
                out: Output::keep(9),
            },
            Kind::Mul {
                a: Address::new(7),
                b: Address::new(8),
                out: Output::keep(9),
            },
            Kind::Div {
                a: Address::new(7),
                b: Address::new(8),
                out: Output::keep(9),
            },
            Kind::Panic {
                reason: PanicReason::UnmatchedPattern,
            },
        ];

        let mut storage = Instructions::default();
        let mut expected_offsets = Vec::new();

        for kind in kinds {
            let inst = Inst::new(kind);
            let start = storage.offset();
            let predicted = inst.encoded_len();
            expected_offsets.try_push(start).unwrap();
            storage.encode(inst).unwrap();
            assert_eq!(storage.offset() - start, predicted);
        }

        assert_eq!(storage.len(), kinds.len());
        assert_eq!(storage.iter().count(), kinds.len());

        for (index, (kind, &ip)) in kinds.into_iter().zip(expected_offsets.iter()).enumerate() {
            let (decoded, len) = storage.get(ip).unwrap().unwrap();
            assert!(len >= 1);
            assert_eq!(
                rust_alloc::format!("{:?}", decoded.kind),
                rust_alloc::format!("{kind:?}")
            );

            if let Kind::Store {
                value: InstValue::Float(v),
                ..
            } = decoded.kind
            {
                assert_eq!(v.to_bits(), nan_bits);
            }

            assert!(storage.is_valid_offset(ip));
            assert_eq!(storage.translate(ip).unwrap(), ip);

            if index == 0 {
                assert_eq!(storage.before(ip), None);
            } else {
                assert_eq!(storage.before(ip), Some(expected_offsets[index - 1]));
            }
        }

        assert_eq!(
            storage.before(storage.end()),
            expected_offsets.last().copied()
        );
        assert!(storage.get(storage.end()).unwrap().is_none());
        assert!(storage.get(usize::MAX).unwrap().is_none());
        assert!(storage.before(usize::MAX).is_none());
        assert!(storage.translate(storage.end()).is_err());

        let total_bytes = storage.bytes.len() + storage.offsets.len() * size_of::<u32>();
        assert!(total_bytes < kinds.len() * size_of::<Inst>());
    }

    /// Without this, empty-range calls using `Address::INVALID` or discarded
    /// outputs could be mangled or rejected during encoding.
    #[test]
    fn invalid_addresses_and_discard_outputs_round_trip() {
        let mut storage = Instructions::default();
        storage
            .encode(Inst::new(Kind::Call {
                hash: Hash::EMPTY,
                addr: Address::INVALID,
                args: 0,
                out: Output::discard(),
            }))
            .unwrap();

        let (inst, _) = storage.get(0).unwrap().unwrap();
        assert!(matches!(
            inst.kind,
            Kind::Call {
                addr: Address::INVALID,
                args: 0,
                out,
                ..
            } if out.as_addr().is_none()
        ));
    }

    /// Without this, truncated or corrupted bytecode could decode garbage
    /// instructions instead of returning an error.
    #[test]
    fn incomplete_or_unknown_instructions_are_rejected() {
        let mut storage = Instructions::default();
        storage
            .encode(Inst::new(Kind::Allocate { size: 12 }))
            .unwrap();

        for len in 0..storage.bytes.len() {
            let mut short = storage.try_clone().unwrap();
            short.bytes.truncate(len);

            if len == 0 {
                assert!(short.get(0).unwrap().is_none());
            } else {
                assert!(short.get(0).is_err());
            }
        }

        storage.bytes[0] = 255;
        assert!(storage.get(0).is_err());
    }
}
