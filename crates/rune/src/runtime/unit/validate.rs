use crate::alloc::Vec;
use crate::runtime::inst::{InstRange, InstTarget, Kind};
use crate::runtime::{Address, Inst, Output};
use crate::Hash;

use super::codec::{ByteReader, MemoryBudget, UnitFormatError, UnitLimits};
use super::{Unit, UnitFn};

#[inline]
fn ensure(ok: bool, reason: &'static str) -> Result<(), UnitFormatError> {
    if ok {
        Ok(())
    } else {
        Err(UnitFormatError::invalid(reason))
    }
}

#[inline]
fn validate_address(addr: Address, max_items: usize) -> Result<(), UnitFormatError> {
    ensure(
        addr != Address::INVALID && addr.offset() < max_items,
        "register address out of bounds",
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
        "register range out of bounds",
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
            ensure(slot < static_strings, "static string slot out of bounds")
        }
        InstTarget::TupleField(addr, index) => {
            validate_address(addr, max_items)?;
            ensure(index <= max_items, "tuple field index exceeds limit")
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
                        "invalid function entry metadata",
                    )?;

                    let mut reader = logic
                        .storage
                        .cursor_at(*offset)
                        .ok_or_else(|| UnitFormatError::invalid("function offset out of bounds"))?;
                    let inst = Inst::decode_from(&mut reader)?;
                    ensure(
                        matches!(inst.kind, Kind::Allocate { .. }),
                        "function entry must start with Allocate",
                    )?;
                }
                UnitFn::EmptyStruct { hash } => {
                    ensure(
                        logic.rtti.contains_key(hash),
                        "empty struct constructor missing RTTI",
                    )?;
                }
                UnitFn::TupleStruct { hash, args } => {
                    ensure(
                        *args <= max_items && logic.rtti.contains_key(hash),
                        "invalid tuple struct constructor metadata",
                    )?;
                }
            }
        }

        for slot in logic.globals_rev.values() {
            ensure(*slot < globals, "global slot out of bounds")?;
        }

        for keys in &logic.static_object_keys {
            ensure(
                !keys.windows(2).any(|pair| matches!(pair, [a, b] if a >= b)),
                "static object keys must be strictly increasing",
            )?;
        }

        for set in &logic.drop_sets {
            for addr in set.iter() {
                validate_address(*addr, max_items)?;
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
            ensure(*hash == expected_hash, "RTTI map key mismatch")?;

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
                    .ok_or_else(|| UnitFormatError::invalid("RTTI field index out of bounds"))?;
                ensure(!*slot, "duplicate RTTI field index")?;
                *slot = true;
            }
        }

        if include_debug {
            if let Some(debug) = &self.debug {
                ensure(
                    debug.globals.len() <= globals,
                    "debug global count exceeds unit globals",
                )?;

                for (ip, inst) in &debug.instructions {
                    ensure(
                        *ip < end && logic.storage.is_valid_offset(*ip),
                        "debug instruction offset out of bounds",
                    )?;

                    for label in &inst.labels {
                        ensure(
                            label.jump().is_none_or(|jump| {
                                jump == end || logic.storage.is_valid_offset(jump)
                            }),
                            "debug label jump out of bounds",
                        )?;
                    }
                }

                for (ip, hash) in &debug.functions_rev {
                    ensure(
                        *ip < end
                            && logic.storage.is_valid_offset(*ip)
                            && debug.functions.contains_key(hash),
                        "invalid reverse debug function entry",
                    )?;
                }
            }
        }

        let mut reader = ByteReader::new(logic.storage.as_bytes());

        while !reader.is_empty() {
            let inst = Inst::decode_from(&mut reader)?;

            match inst.kind {
                Kind::Allocate { size } => {
                    ensure(size <= max_items, "frame size exceeds limit")?;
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
                | Kind::Select {
                    addr,
                    len: count,
                    value: out,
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
                        "call offset target invalid",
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
                    ensure(index <= max_items, "tuple index exceeds limit")?;
                    validate_address(value, max_items)?;
                }
                Kind::TupleIndexGetAt { addr, index, out }
                | Kind::TupleIndexGetBackAt { addr, index, out } => {
                    validate_address(addr, max_items)?;
                    ensure(index <= max_items, "tuple index exceeds limit")?;
                    validate_output(out, max_items)?;
                }
                Kind::ObjectIndexSet {
                    target,
                    slot,
                    value,
                } => {
                    validate_address(target, max_items)?;
                    ensure(slot < strings, "static string slot out of bounds")?;
                    validate_address(value, max_items)?;
                }
                Kind::ObjectIndexGetAt { addr, slot, out } | Kind::EqString { addr, slot, out } => {
                    validate_address(addr, max_items)?;
                    ensure(slot < strings, "static string slot out of bounds")?;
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
                    ensure(set < drop_sets, "drop set index out of bounds")?;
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
                        "jump target invalid",
                    )?;
                }
                Kind::JumpIf { cond, jump } | Kind::JumpIfNot { cond, jump } => {
                    validate_address(cond, max_items)?;
                    ensure(
                        jump < end && logic.storage.is_valid_offset(jump),
                        "jump target invalid",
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
                        .ok_or_else(|| UnitFormatError::invalid("object key slot out of bounds"))?;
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
                        .ok_or_else(|| UnitFormatError::invalid("struct RTTI missing"))?;
                    validate_output(out, max_items)?;
                    validate_range(addr, rtti.fields.len(), max_items)?;
                }
                Kind::String { slot, out } => {
                    ensure(slot < strings, "static string slot out of bounds")?;
                    validate_output(out, max_items)?;
                }
                Kind::Bytes { slot, out } => {
                    ensure(slot < bytes, "static bytes slot out of bounds")?;
                    validate_output(out, max_items)?;
                }
                Kind::EqBytes { addr, slot, out } => {
                    validate_address(addr, max_items)?;
                    ensure(slot < bytes, "static bytes slot out of bounds")?;
                    validate_output(out, max_items)?;
                }
                Kind::GlobalGet { slot, out } => {
                    ensure(slot < globals, "global slot out of bounds")?;
                    validate_output(out, max_items)?;
                }
                Kind::GlobalSet { slot, value } => {
                    ensure(slot < globals, "global slot out of bounds")?;
                    validate_address(value, max_items)?;
                }
                Kind::MatchSequence { addr, len, out, .. } => {
                    ensure(len <= max_items, "sequence match length exceeds limit")?;
                    validate_address(addr, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::MatchObject {
                    addr, slot, out, ..
                } => {
                    ensure(slot < object_keys, "object key slot out of bounds")?;
                    validate_address(addr, max_items)?;
                    validate_output(out, max_items)?;
                }
                Kind::Op { a, b, out, .. }
                | Kind::Arithmetic { a, b, out, .. }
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
                        "iterator jump target invalid",
                    )?;
                    validate_output(out, max_items)?;
                }
            }
        }

        Ok(())
    }
}
