use core::mem::size_of;

#[cfg(feature = "byte-code")]
use musli::reader::SliceReader;
#[cfg(feature = "byte-code")]
use musli::storage;
#[cfg(feature = "musli02")]
use musli_core02::{Decode, Encode};
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate as rune;
use crate::alloc::prelude::*;
use crate::alloc::{self, Vec};
use crate::runtime::unit::{BadInstruction, BadJump, EncodeError, UnitEncoder, UnitStorage};
use crate::runtime::Inst;

/// Unit stored as byte code, which is a more compact representation than
/// `ArrayUnit`, but takes more time to execute since it needs to be decoded as
/// it's being executed.
#[derive(Debug, TryClone, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "musli02", derive(Decode, Encode), musli(crate = musli_core02))]
pub struct ByteCodeUnit {
    /// The instructions contained in the source file.
    #[cfg_attr(feature = "musli02", musli(bytes))]
    bytes: Vec<u8>,
    /// Known jump offsets.
    offsets: Vec<usize>,
}

/// Decode the instruction at the start of `bytes`, returning it with its length.
///
/// An instruction which takes up no space is rejected, since a machine executing
/// it would never get past it.
#[inline]
fn decode(bytes: &[u8]) -> Option<(Inst, usize)> {
    let mut reader = SliceReader::new(bytes);
    let inst = storage::decode(&mut reader).ok()?;
    let len = bytes.len().checked_sub(reader.remaining())?;
    (len > 0).then_some((inst, len))
}

/// Iterator for [`ByteCodeUnit`].
pub struct ByteCodeUnitIter<'a> {
    address: &'a [u8],
    len: usize,
}

impl Iterator for ByteCodeUnitIter<'_> {
    type Item = (usize, Inst);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.address.is_empty() {
            return None;
        }

        let ip = self.len.checked_sub(self.address.len())?;
        let (inst, len) = decode(self.address)?;
        self.address = self.address.get(len..)?;
        Some((ip, inst))
    }
}

impl UnitEncoder for ByteCodeUnit {
    #[inline]
    fn offset(&self) -> usize {
        self.bytes.len()
    }

    #[inline]
    fn encode(&mut self, inst: Inst) -> Result<(), EncodeError> {
        storage::to_writer(&mut self.bytes, &inst)?;
        Ok(())
    }

    #[inline]
    fn extend_offsets(&mut self, extra: usize) -> alloc::Result<usize> {
        let base = self.offsets.len();
        self.offsets.try_extend((0..extra).map(|_| 0))?;
        Ok(base)
    }

    #[inline]
    fn mark_offset(&mut self, index: usize) {
        if let Some(o) = self.offsets.get_mut(index) {
            *o = self.bytes.len();
        }
    }

    #[inline]
    fn label_jump(&self, base: usize, _: usize, jump: usize) -> usize {
        base.wrapping_add(jump)
    }
}

impl UnitStorage for ByteCodeUnit {
    type Iter<'this> = ByteCodeUnitIter<'this>;

    #[inline]
    fn end(&self) -> usize {
        self.bytes.len()
    }

    #[inline]
    fn bytes(&self) -> usize {
        self.bytes
            .len()
            .wrapping_add(self.offsets.len().wrapping_mul(size_of::<usize>()))
    }

    #[inline]
    fn iter(&self) -> Self::Iter<'_> {
        ByteCodeUnitIter {
            address: &self.bytes[..],
            len: self.bytes.len(),
        }
    }

    fn get(&self, ip: usize) -> Result<Option<(Inst, usize)>, BadInstruction> {
        let Some(bytes) = self.bytes.get(ip..) else {
            return Ok(None);
        };

        if bytes.is_empty() {
            return Ok(None);
        }

        decode(bytes).map(Some).ok_or(BadInstruction { ip })
    }

    fn before(&self, ip: usize) -> Option<usize> {
        let mut at = 0usize;

        // Instructions differ in length, so they can only be walked forwards.
        loop {
            let (_, len) = self.get(at).ok()??;
            let next = at.checked_add(len).filter(|next| *next > at)?;

            if next >= ip {
                return (next == ip).then_some(at);
            }

            at = next;
        }
    }

    #[inline]
    fn translate(&self, jump: usize) -> Result<usize, BadJump> {
        let Some(&offset) = self.offsets.get(jump) else {
            return Err(BadJump { jump });
        };

        Ok(offset)
    }
}

#[cfg(all(test, not(miri)))]
mod tests {
    use crate::alloc::fmt::TryWrite;
    use crate::alloc::prelude::*;
    use crate::alloc::{String, Vec};
    use crate::runtime::format::{Alignment, Flags, FormatSpec, Type};
    use crate::runtime::unit::{BadInstruction, EncodeError, UnitEncoder, UnitStorage};
    use crate::runtime::{inst, Address, Inst, Output};
    use crate::Hash;

    use super::ByteCodeUnit;

    /// A unit made up of instructions which differ in length, together with
    /// where each of them starts.
    fn unit() -> Result<(ByteCodeUnit, Vec<(usize, Inst)>), EncodeError> {
        let addr = Address::new(1);
        let out = Output::keep(2);

        let spec = FormatSpec::new(
            Flags::default(),
            ' ',
            Alignment::Left,
            None,
            None,
            Type::Debug,
        );

        let kinds = [
            inst::Kind::ReturnUnit,
            inst::Kind::Allocate { size: 3 },
            inst::Kind::Allocate { size: usize::MAX },
            inst::Kind::Closure {
                hash: Hash::new(u64::MAX),
                addr,
                count: 4,
                out,
            },
            inst::Kind::Format { addr, spec, out },
            inst::Kind::Not { addr, out },
            inst::Kind::Return { addr },
        ];

        let mut unit = ByteCodeUnit::default();
        let mut expected = Vec::new();

        for kind in kinds {
            let inst = Inst::new(kind);
            expected.try_push((unit.offset(), inst))?;
            unit.encode(inst)?;
        }

        Ok((unit, expected))
    }

    /// Instructions can't be compared, but what they are written as can.
    fn dump(insts: impl IntoIterator<Item = (usize, Inst)>) -> String {
        let mut out = String::new();

        for (ip, inst) in insts {
            writeln!(out, "{ip}: {inst:?}").unwrap();
        }

        out
    }

    /// Without this a machine adds the wrong length to its instruction pointer.
    /// A length of zero has it execute the same instruction forever.
    #[test]
    fn each_instruction_is_followed_by_the_next() {
        let (unit, expected) = unit().unwrap();

        let mut actual = Vec::new();
        let mut lengths = Vec::new();
        let mut ip = 0;

        while let Some((inst, len)) = unit.get(ip).unwrap() {
            assert_ne!(len, 0);
            actual.try_push((ip, inst)).unwrap();
            lengths.try_push(len).unwrap();
            ip += len;
        }

        assert_eq!(dump(actual), dump(expected));
        assert_eq!(ip, unit.end());

        // The test shows nothing about lengths if they are all the same.
        assert!(lengths.iter().any(|len| *len != lengths[0]), "{lengths:?}");
    }

    /// Without this dumping the instructions of a unit never ends.
    #[test]
    fn the_iterator_visits_each_instruction_once() {
        let (unit, expected) = unit().unwrap();

        let mut iter = unit.iter();
        let actual = iter.by_ref().take(expected.len()).try_collect::<Vec<_>>();

        assert_eq!(dump(actual.unwrap()), dump(expected));
        assert!(iter.next().is_none());
        assert!(iter.next().is_none());
    }

    /// Without this running past the last instruction is reported as a bad
    /// instruction, rather than as an instruction pointer out of bounds.
    #[test]
    fn there_is_no_instruction_at_the_end() {
        let (unit, _) = unit().unwrap();

        assert!(matches!(unit.get(unit.end()), Ok(None)));
        assert!(matches!(unit.get(unit.end() + 1), Ok(None)));
        assert!(matches!(unit.get(usize::MAX), Ok(None)));
        assert!(matches!(ByteCodeUnit::default().get(0), Ok(None)));
        assert!(ByteCodeUnit::default().iter().next().is_none());
    }

    /// Without this the callers in a backtrace are looked up by the instruction
    /// they return to, rather than by the one which made the call.
    #[test]
    fn the_instruction_before_is_the_one_which_ends_there() {
        let (unit, expected) = unit().unwrap();

        let starts = expected.iter().map(|(ip, _)| *ip);
        let ends = starts.clone().skip(1).chain([unit.end()]);
        let pairs = starts.zip(ends).try_collect::<Vec<_>>().unwrap();

        for ip in 0..=unit.end() + 1 {
            let before = pairs.iter().find(|(_, end)| *end == ip);
            assert_eq!(unit.before(ip), before.map(|(start, _)| *start), "{ip}");
        }
    }

    /// Without this a unit which has been cut short might be read beyond its
    /// end, or have an instruction which isn't all there.
    #[test]
    fn a_truncated_instruction_is_bad() {
        let (unit, expected) = unit().unwrap();

        for len in 0..unit.end() {
            let mut unit = unit.try_clone().unwrap();
            unit.bytes.truncate(len);

            let whole = expected.iter().filter(|(ip, _)| *ip < len).count();
            let partial = expected.iter().all(|(ip, _)| *ip != len);
            let whole = whole - usize::from(partial);

            assert_eq!(
                dump(unit.iter().take(expected.len())),
                dump(expected.iter().copied().take(whole)),
                "{len}"
            );

            let (ip, _) = expected[whole];

            if partial {
                assert!(matches!(unit.get(ip), Err(BadInstruction { ip: at }) if at == ip));
                assert_eq!(unit.before(len), None);
            } else {
                assert!(matches!(unit.get(ip), Ok(None)));
            }
        }
    }

    /// Without this damaged bytes might be decoded into an instruction which
    /// doesn't go anywhere, or which extends beyond the end of the unit.
    #[test]
    fn damaged_bytes_never_stand_still() {
        let (unit, _) = unit().unwrap();

        for index in 0..unit.end() {
            for byte in 0..=u8::MAX {
                let mut unit = unit.try_clone().unwrap();
                unit.bytes[index] = byte;

                for ip in 0..unit.end() {
                    if let Ok(found) = unit.get(ip) {
                        let (_, len) = found.unwrap();
                        assert!(len > 0 && ip + len <= unit.end());
                    }

                    _ = unit.before(ip);
                }

                assert!(unit.iter().take(unit.end() + 1).count() <= unit.end());
            }
        }
    }
}
