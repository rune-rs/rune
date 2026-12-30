use because::Context as _;

use crate::alloc::Vec;
use crate::runtime::inst::{InstRange, InstTarget, Kind};
use crate::runtime::{Address, Inst, Output};
use crate::Hash;

use super::codec::{ByteReader, ErrorMessage, MemoryBudget, UnitFormatError, UnitLimits};
use super::{Unit, UnitFn};

#[inline]
fn ensure(ok: bool, message: ErrorMessage) -> Result<(), UnitFormatError> {
    if ok {
        Ok(())
    } else {
        Err(message.into())
    }
}

#[inline]
fn validate_address(addr: Address, max_items: usize) -> Result<(), UnitFormatError> {
    ensure(
        addr != Address::INVALID && addr.offset() < max_items,
        ErrorMessage::AddressOutOfBounds,
    )
}

#[inline]
fn validate_output(out: Output, max_items: usize) -> Result<(), UnitFormatError> {
    if let Some(addr) = out.as_addr() {
        validate_address(addr, max_items)?;
    }

    Ok(())
}

#[inline]
fn validate_range(addr: Address, count: usize, max_items: usize) -> Result<(), UnitFormatError> {
    if count == 0 {
        return Ok(());
    }

    validate_address(addr, max_items)?;
    ensure(
        addr.offset()
            .checked_add(count)
            .is_some_and(|end| end <= max_items),
        ErrorMessage::RegisterRangeOutOfBounds,
    )
}

#[inline]
fn validate_target(
    target: InstTarget,
    max_items: usize,
    static_strings: usize,
) -> Result<(), UnitFormatError> {
    match target {
        InstTarget::Address(addr) => validate_address(addr, max_items),
        InstTarget::Field(addr, slot) => {
            validate_address(addr, max_items)?;
            ensure(
                slot < static_strings,
                ErrorMessage::StaticStringSlotOutOfBounds,
            )
        }
        InstTarget::TupleField(addr, index) => {
            validate_address(addr, max_items)?;
            ensure(index <= max_items, ErrorMessage::TupleIndexExceedsLimit)
        }
    }
}

#[inline]
fn validate_inst_range(range: InstRange, max_items: usize) -> Result<(), UnitFormatError> {
    match range {
        InstRange::RangeFull => Ok(()),
        InstRange::RangeFrom { start } => validate_address(start, max_items),
        InstRange::RangeTo { end } | InstRange::RangeToInclusive { end } => {
            validate_address(end, max_items)
        }
        InstRange::Range { start, end } | InstRange::RangeInclusive { start, end } => {
            validate_address(start, max_items)?;
            validate_address(end, max_items)
        }
    }
}

impl Unit {
    /// Validate bytecode boundaries, table indexes, RTTI layout, and optional
    /// debug references against `limits` while charging temporary buffers to
    /// `budget`.
    pub(super) fn validate(
        &self,
        limits: &UnitLimits,
        budget: &mut MemoryBudget,
        include_debug: bool,
    ) -> Result<(), UnitFormatError> {
        let max_items = limits.max_items;
        let logic = &self.logic;
        let end = logic.storage.end();
        let strings = logic.static_strings.len();
        let bytes = logic.static_bytes.len();
        let object_keys = logic.static_object_keys.len();
        let drop_sets = logic.drop_sets.len();
        let globals = logic.globals.len();

        for function in logic.functions.values() {
            match function {
                UnitFn::Offset {
                    offset,
                    args,
                    captures,
                    ..
                } => {
                    ensure(
                        *offset < end
                            && logic.storage.is_valid_offset(*offset)
                            && *args <= max_items
                            && captures.is_none_or(|n| n <= max_items),
                        ErrorMessage::InvalidFunctionEntry,
                    )?;

                    let mut reader = logic
                        .storage
                        .cursor_at(*offset)
                        .context(ErrorMessage::InvalidFunctionEntry)?;
                    let inst = Inst::decode_from(&mut reader)?;
                    ensure(
                        matches!(inst.kind, Kind::Allocate { .. }),
                        ErrorMessage::FunctionEntryMissingAllocate,
                    )?;
                }
                UnitFn::EmptyStruct { hash } => {
                    ensure(
                        logic.rtti.contains_key(hash),
                        ErrorMessage::MissingStructRtti,
                    )?;
                }
                UnitFn::TupleStruct { hash, args } => {
                    ensure(
                        *args <= max_items && logic.rtti.contains_key(hash),
                        ErrorMessage::InvalidTupleStructMetadata,
                    )?;
                }
            }
        }

        for slot in logic.globals_rev.values() {
            ensure(*slot < globals, ErrorMessage::GlobalSlotOutOfBounds)?;
        }

        for keys in &logic.static_object_keys {
            ensure(
                !keys.windows(2).any(|pair| matches!(pair, [a, b] if a >= b)),
                ErrorMessage::UnsortedStaticObjectKeys,
            )?;
        }

        for set in &logic.drop_sets {
            for addr in set.iter() {
                validate_address(*addr, max_items)?;
            }
        }

        for table in &logic.jump_tables {
            for &jump in table.iter() {
                ensure(
                    jump < end && logic.storage.is_valid_offset(jump),
                    ErrorMessage::InvalidJumpTarget,
                )?;
            }
        }

        // Reuse a single bitmap across all RTTI entries so only its peak growth
        // is charged to the budget.
        let mut seen_fields = Vec::<bool>::new();

        for (hash, rtti) in &logic.rtti {
            let expected_hash = if rtti.variant_hash == Hash::EMPTY {
                rtti.hash
            } else {
                rtti.variant_hash
            };
            ensure(*hash == expected_hash, ErrorMessage::RttiKeyMismatch)?;

            let field_count = rtti.fields.len();

            if field_count > seen_fields.capacity() {
                let extra = field_count.saturating_sub(seen_fields.capacity());
                budget.charge_array::<bool>(extra)?;
                seen_fields.try_reserve(extra)?;
            }

            seen_fields.clear();
            seen_fields.try_resize(field_count, false)?;

            for index in rtti.fields.values() {
                let slot = seen_fields
                    .get_mut(*index)
                    .context(ErrorMessage::RttiFieldIndexOutOfBounds)?;
                ensure(!*slot, ErrorMessage::DuplicateRttiFieldIndex)?;
                *slot = true;
            }
        }

        if include_debug {
            if let Some(debug) = &self.debug {
                ensure(
                    debug.globals.len() <= globals,
                    ErrorMessage::DebugGlobalsExceedUnit,
                )?;

                for (ip, inst) in &debug.instructions {
                    ensure(
                        *ip < end && logic.storage.is_valid_offset(*ip),
                        ErrorMessage::DebugInstructionOutOfBounds,
                    )?;

                    for label in &inst.labels {
                        ensure(
                            label.jump().is_none_or(|jump| {
                                jump == end || logic.storage.is_valid_offset(jump)
                            }),
                            ErrorMessage::DebugLabelJumpOutOfBounds,
                        )?;
                    }
                }

                for (ip, hash) in &debug.functions_rev {
                    ensure(
                        *ip < end
                            && logic.storage.is_valid_offset(*ip)
                            && debug.functions.contains_key(hash),
                        ErrorMessage::InvalidDebugFunctionRev,
                    )?;
                }
            }
        }

        let mut reader = ByteReader::new(logic.storage.as_bytes());

        while !reader.is_empty() {
            let inst = Inst::decode_from(&mut reader)?;

            match inst.kind {
                Kind::Allocate { size } => {
                    ensure(size <= max_items, ErrorMessage::FrameSizeExceedsLimit)?;
                }
                Kind::Not { addr, out }
                | Kind::Neg { addr, out }
                | Kind::LoadInstanceFn { addr, out, .. }
                | Kind::Await { addr, out }
                | Kind::Copy { addr, out }
                | Kind::Move { addr, out }
                | Kind::Format { addr, out, .. }
                | Kind::Try { addr, out }
                | Kind::EqChar { addr, out, .. }
                | Kind::EqSigned { addr, out, .. }
                | Kind::EqUnsigned { addr, out, .. }
                | Kind::EqBool { addr, out, .. }
                | Kind::MatchType { addr, out, .. }
                | Kind::Yield { addr, out } => {
                    validate_address(addr, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::Closure {
                    addr, count, out, ..
                }
                | Kind::Call {
                    addr,
                    args: count,
                    out,
                    ..
                }
                | Kind::CallAssociated {
                    addr,
                    args: count,
                    out,
                    ..
                }
                | Kind::Vec {
                    addr, count, out, ..
                }
                | Kind::Tuple { addr, count, out }
                | Kind::Environment { addr, count, out }
                | Kind::ConstConstruct {
                    addr, count, out, ..
                }
                | Kind::StringConcat {
                    addr,
                    len: count,
                    out,
                    ..
                } => {
                    validate_range(addr, count, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::Select { addr, table, value } => {
                    let branches = logic
                        .jump_tables
                        .get(table)
                        .context(ErrorMessage::JumpTableOutOfBounds)?;
                    validate_range(addr, branches.len(), max_items)?;
                    validate_output(value, max_items)?;
                }
                Kind::CallOffset {
                    offset,
                    addr,
                    args,
                    out,
                    ..
                } => {
                    validate_range(addr, args, max_items)?;
                    ensure(
                        offset < end && logic.storage.is_valid_offset(offset),
                        ErrorMessage::InvalidCallTarget,
                    )?;
                    validate_output(out, max_items)?;
                }
                Kind::CallFn {
                    function,
                    addr,
                    args,
                    out,
                } => {
                    validate_range(addr, args, max_items)?;
                    validate_address(function, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::IndexGet { target, index, out } => {
                    validate_address(target, max_items)?;
                    validate_address(index, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::TupleIndexSet {
                    target,
                    index,
                    value,
                } => {
                    validate_address(target, max_items)?;
                    ensure(index <= max_items, ErrorMessage::TupleIndexExceedsLimit)?;
                    validate_address(value, max_items)?;
                }
                Kind::TupleIndexGetAt { addr, index, out }
                | Kind::TupleIndexGetBackAt { addr, index, out } => {
                    validate_address(addr, max_items)?;
                    ensure(index <= max_items, ErrorMessage::TupleIndexExceedsLimit)?;
                    validate_output(out, max_items)?;
                }
                Kind::ObjectIndexSet {
                    target,
                    slot,
                    value,
                } => {
                    validate_address(target, max_items)?;
                    ensure(slot < strings, ErrorMessage::StaticStringSlotOutOfBounds)?;
                    validate_address(value, max_items)?;
                }
                Kind::ObjectIndexGetAt { addr, slot, out } | Kind::EqString { addr, slot, out } => {
                    validate_address(addr, max_items)?;
                    ensure(slot < strings, ErrorMessage::StaticStringSlotOutOfBounds)?;
                    validate_output(out, max_items)?;
                }
                Kind::IndexSet {
                    target,
                    index,
                    value,
                } => {
                    validate_address(target, max_items)?;
                    validate_address(index, max_items)?;
                    validate_address(value, max_items)?;
                }
                Kind::LoadFn { out, .. } | Kind::Store { out, .. } | Kind::YieldUnit { out } => {
                    validate_output(out, max_items)?;
                }
                Kind::Drop { set } => {
                    ensure(set < drop_sets, ErrorMessage::DropSetOutOfBounds)?;
                }
                Kind::Swap { a, b } => {
                    validate_address(a, max_items)?;
                    validate_address(b, max_items)?;
                }
                Kind::Return { addr } => {
                    validate_address(addr, max_items)?;
                }
                Kind::ReturnUnit | Kind::Panic { .. } => {}
                Kind::Jump { jump } => {
                    ensure(
                        jump < end && logic.storage.is_valid_offset(jump),
                        ErrorMessage::InvalidJumpTarget,
                    )?;
                }
                Kind::JumpIf { cond, jump } | Kind::JumpIfNot { cond, jump } => {
                    validate_address(cond, max_items)?;
                    ensure(
                        jump < end && logic.storage.is_valid_offset(jump),
                        ErrorMessage::InvalidJumpTarget,
                    )?;
                }
                Kind::Tuple1 { addr, out } => {
                    for entry in addr {
                        validate_address(entry, max_items)?;
                    }
                    validate_output(out, max_items)?;
                }
                Kind::Tuple2 { addr, out } => {
                    for entry in addr {
                        validate_address(entry, max_items)?;
                    }
                    validate_output(out, max_items)?;
                }
                Kind::Tuple3 { addr, out } => {
                    for entry in addr {
                        validate_address(entry, max_items)?;
                    }
                    validate_output(out, max_items)?;
                }
                Kind::Tuple4 { addr, out } => {
                    for entry in addr {
                        validate_address(entry, max_items)?;
                    }
                    validate_output(out, max_items)?;
                }
                Kind::Object { addr, slot, out } => {
                    let keys = logic
                        .static_object_keys
                        .get(slot)
                        .context(ErrorMessage::ObjectKeySlotOutOfBounds)?;
                    validate_output(out, max_items)?;
                    validate_range(addr, keys.len(), max_items)?;
                }
                Kind::Range { range, out } => {
                    validate_inst_range(range, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::Struct { addr, hash, out } => {
                    let rtti = logic
                        .rtti
                        .get(&hash)
                        .context(ErrorMessage::MissingStructRtti)?;
                    validate_output(out, max_items)?;
                    validate_range(addr, rtti.fields.len(), max_items)?;
                }
                Kind::String { slot, out } => {
                    ensure(slot < strings, ErrorMessage::StaticStringSlotOutOfBounds)?;
                    validate_output(out, max_items)?;
                }
                Kind::Bytes { slot, out } => {
                    ensure(slot < bytes, ErrorMessage::StaticBytesSlotOutOfBounds)?;
                    validate_output(out, max_items)?;
                }
                Kind::EqBytes { addr, slot, out } => {
                    validate_address(addr, max_items)?;
                    ensure(slot < bytes, ErrorMessage::StaticBytesSlotOutOfBounds)?;
                    validate_output(out, max_items)?;
                }
                Kind::GlobalGet { slot, out } => {
                    ensure(slot < globals, ErrorMessage::GlobalSlotOutOfBounds)?;
                    validate_output(out, max_items)?;
                }
                Kind::GlobalSet { slot, value } => {
                    ensure(slot < globals, ErrorMessage::GlobalSlotOutOfBounds)?;
                    validate_address(value, max_items)?;
                }
                Kind::MatchSequence { addr, len, out, .. } => {
                    ensure(len <= max_items, ErrorMessage::SequenceMatchExceedsLimit)?;
                    validate_address(addr, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::MatchObject {
                    addr, slot, out, ..
                } => {
                    ensure(slot < object_keys, ErrorMessage::ObjectKeySlotOutOfBounds)?;
                    validate_address(addr, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::Op { a, b, out, .. }
                | Kind::Arithmetic { a, b, out, .. }
                | Kind::Add { a, b, out }
                | Kind::Sub { a, b, out }
                | Kind::Mul { a, b, out }
                | Kind::Div { a, b, out }
                | Kind::Bitwise { a, b, out, .. }
                | Kind::Shift { a, b, out, .. } => {
                    validate_address(a, max_items)?;
                    validate_address(b, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::AssignArithmetic { target, rhs, .. }
                | Kind::AssignBitwise { target, rhs, .. }
                | Kind::AssignShift { target, rhs, .. } => {
                    validate_target(target, max_items, strings)?;
                    validate_address(rhs, max_items)?;
                }
                Kind::IterNext { addr, jump, out } => {
                    validate_address(addr, max_items)?;
                    ensure(
                        jump < end && logic.storage.is_valid_offset(jump),
                        ErrorMessage::InvalidIterJumpTarget,
                    )?;
                    validate_output(out, max_items)?;
                }
                Kind::IterRangeNext {
                    cur,
                    end: range_end,
                    jump,
                    out,
                } => {
                    validate_address(cur, max_items)?;
                    validate_address(range_end, max_items)?;
                    ensure(
                        jump < end && logic.storage.is_valid_offset(jump),
                        ErrorMessage::InvalidIterJumpTarget,
                    )?;
                    validate_output(out, max_items)?;
                }
            }
        }

        Ok(())
    }
}
