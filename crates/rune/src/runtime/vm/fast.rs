//! Instructions which the run loop can complete on its own.
//!
//! Each function runs the instruction which `inst` starts with, and which is
//! located at `ip`, against the current call frame. It returns the position to
//! continue from, or `None` if it is not one of the common cases covered here.
//! Returning `None` promises that nothing has been changed, since the
//! instruction is then run from the start by its regular handler. That is also
//! how errors are raised, so there is one place which does.

use crate::runtime::inst::{body, InstBody};
use crate::runtime::unit::codec::ByteReader;
use crate::runtime::{AnySequence, Inline, InstArithmeticOp, InstTarget, Repr, Rtti, RttiKind};
use crate::runtime::{Value, Worklist};
use crate::sync::Arc;

use super::ops::{eval_arithmetic_f64, eval_arithmetic_i64, eval_arithmetic_u64};
use super::{read_operands, FieldCache};

#[cfg_attr(not(debug_assertions), inline(always))]
fn get(frame: &[Value], addr: u32) -> Option<&Repr> {
    Some(frame.get(addr as usize)?.as_ref())
}

/// Get a register which holds an inline value, which is one that can be
/// overwritten without having to take apart what was there.
///
/// This also turns down discarded outputs, since they are out of bounds.
#[cfg_attr(not(debug_assertions), inline(always))]
fn get_inline_mut(frame: &mut [Value], addr: u32) -> Option<&mut Inline> {
    match frame.get_mut(addr as usize)?.as_mut() {
        Repr::Inline(inline) => Some(inline),
        _ => None,
    }
}

/// Resolve a field of a struct through the field cache.
#[cfg_attr(not(debug_assertions), inline(always))]
fn field<'a>(
    frame: &'a [Value],
    cache: &FieldCache,
    target: u32,
    slot: usize,
) -> Option<(&'a AnySequence<Arc<Rtti>, Value>, usize)> {
    let Repr::Dynamic(data) = get(frame, target)? else {
        return None;
    };

    let rtti = data.rtti();

    if !matches!(rtti.kind, RttiKind::Struct) {
        return None;
    }

    let index = cache.get(Arc::as_ptr(rtti) as usize, slot)?;
    Some((data, index))
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn arithmetic(
    op: InstArithmeticOp,
    inst: &[u8],
    ip: usize,
    frame: &mut [Value],
) -> Option<usize> {
    let ([lhs, rhs, out], next) = read_operands(inst, ip)?;

    let value = match (get(frame, lhs)?, get(frame, rhs)?) {
        (Repr::Inline(Inline::Float(lhs)), Repr::Inline(Inline::Float(rhs))) => {
            Inline::Float(eval_arithmetic_f64(op, *lhs, *rhs))
        }
        (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(Inline::Signed(rhs))) => {
            Inline::Signed(eval_arithmetic_i64(op, *lhs, *rhs)?)
        }
        (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(Inline::Unsigned(rhs))) => {
            Inline::Unsigned(eval_arithmetic_u64(op, *lhs, *rhs)?)
        }
        _ => return None,
    };

    *get_inline_mut(frame, out)? = value;
    Some(next)
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn assign_arithmetic(
    inst: &[u8],
    ip: usize,
    frame: &mut [Value],
    cache: &FieldCache,
) -> Option<usize> {
    let operands = inst.get(1..)?;
    let mut reader = ByteReader::new(operands);
    let body = body::AssignArithmetic::decode_body(&mut reader).ok()?;
    let len = operands.len().checked_sub(reader.remaining())?;
    let next = ip.wrapping_add(1).wrapping_add(len);

    let Repr::Inline(rhs) = *get(frame, body.rhs.as_u32())? else {
        return None;
    };

    assign(body.op, body.target, rhs, frame, cache)?;
    Some(next)
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn assign(
    op: InstArithmeticOp,
    target: InstTarget,
    rhs: Inline,
    frame: &mut [Value],
    cache: &FieldCache,
) -> Option<()> {
    match target {
        InstTarget::Address(addr) => {
            let lhs = get_inline_mut(frame, addr.as_u32())?;

            *lhs = match (*lhs, rhs) {
                (Inline::Float(lhs), Inline::Float(rhs)) => {
                    Inline::Float(eval_arithmetic_f64(op, lhs, rhs))
                }
                (Inline::Signed(lhs), Inline::Signed(rhs)) => {
                    Inline::Signed(eval_arithmetic_i64(op, lhs, rhs)?)
                }
                (Inline::Unsigned(lhs), Inline::Unsigned(rhs)) => {
                    Inline::Unsigned(eval_arithmetic_u64(op, lhs, rhs)?)
                }
                _ => return None,
            };
        }
        InstTarget::Field(addr, slot) => {
            let (data, index) = field(frame, cache, addr.as_u32(), slot)?;

            if !data.try_assign_arithmetic_at(index, op, rhs).ok()? {
                return None;
            }
        }
        InstTarget::TupleField(..) => return None,
    }

    Some(())
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn field_get(
    inst: &[u8],
    ip: usize,
    frame: &mut [Value],
    cache: &FieldCache,
) -> Option<usize> {
    let ([target, slot, out], next) = read_operands(inst, ip)?;
    let (data, index) = field(frame, cache, target, slot as usize)?;

    // The field is borrowed rather than cloned, since a clone is something which
    // has to be dropped again.
    let Repr::Inline(value) = *(*data.get_ref(index).ok()??).as_ref() else {
        return None;
    };

    *get_inline_mut(frame, out)? = value;
    Some(next)
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn field_set(
    inst: &[u8],
    ip: usize,
    frame: &[Value],
    cache: &FieldCache,
    worklist: &mut Worklist,
) -> Option<usize> {
    let ([target, slot, value], next) = read_operands(inst, ip)?;

    let Repr::Inline(value) = *get(frame, value)? else {
        return None;
    };

    let (data, index) = field(frame, cache, target, slot as usize)?;

    if !data.set_at(index, Value::from(value), worklist).ok()? {
        return None;
    }

    Some(next)
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn iter_range_next(
    inst: &[u8],
    code_len: usize,
    ip: usize,
    frame: &mut [Value],
) -> Option<usize> {
    let ([cur, end, jump, out], next) = read_operands(inst, ip)?;

    let (value, following) = match (get(frame, cur)?, get(frame, end)?) {
        (Repr::Inline(Inline::Signed(c)), Repr::Inline(Inline::Signed(e))) => {
            if c >= e {
                return jump_to(code_len, jump);
            }

            (Inline::Signed(*c), Inline::Signed(c.checked_add(1)?))
        }
        (Repr::Inline(Inline::Unsigned(c)), Repr::Inline(Inline::Unsigned(e))) => {
            if c >= e {
                return jump_to(code_len, jump);
            }

            (Inline::Unsigned(*c), Inline::Unsigned(c.checked_add(1)?))
        }
        _ => return None,
    };

    // The output is checked before the range is advanced, since turning the
    // instruction down after that would skip a value.
    get_inline_mut(frame, out)?;
    *get_inline_mut(frame, cur)? = following;
    *get_inline_mut(frame, out)? = value;
    Some(next)
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn jump(inst: &[u8], code_len: usize, ip: usize) -> Option<usize> {
    let ([jump], _) = read_operands(inst, ip)?;
    jump_to(code_len, jump)
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn jump_if(
    expected: bool,
    inst: &[u8],
    code_len: usize,
    ip: usize,
    frame: &[Value],
) -> Option<usize> {
    let ([cond, jump], next) = read_operands(inst, ip)?;

    let Repr::Inline(Inline::Bool(cond)) = *get(frame, cond)? else {
        return None;
    };

    if cond == expected {
        jump_to(code_len, jump)
    } else {
        Some(next)
    }
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn jump_to(code_len: usize, jump: u32) -> Option<usize> {
    let jump = jump as usize;
    (jump < code_len).then_some(jump)
}
