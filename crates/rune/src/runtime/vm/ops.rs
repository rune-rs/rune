use crate::runtime::{InstArithmeticOp, InstBitwiseOp, InstShiftOp, Protocol, VmErrorKind};

/// The error a division or a remainder which could not be performed raises.
#[cold]
fn divide_error(rhs: i128) -> VmErrorKind {
    if rhs == 0 {
        VmErrorKind::DivideByZero
    } else {
        VmErrorKind::Overflow
    }
}

#[cold]
pub(super) fn arithmetic_error(op: InstArithmeticOp, rhs: i128) -> VmErrorKind {
    match op {
        InstArithmeticOp::Add | InstArithmeticOp::Mul => VmErrorKind::Overflow,
        InstArithmeticOp::Sub => VmErrorKind::Underflow,
        InstArithmeticOp::Div | InstArithmeticOp::Rem => divide_error(rhs),
    }
}

#[inline(always)]
pub(super) fn arithmetic_protocol(op: InstArithmeticOp) -> Protocol {
    match op {
        InstArithmeticOp::Add => Protocol::ADD,
        InstArithmeticOp::Sub => Protocol::SUB,
        InstArithmeticOp::Mul => Protocol::MUL,
        InstArithmeticOp::Div => Protocol::DIV,
        InstArithmeticOp::Rem => Protocol::REM,
    }
}

#[inline(always)]
pub(super) fn assign_arithmetic_protocol(op: InstArithmeticOp) -> Protocol {
    match op {
        InstArithmeticOp::Add => Protocol::ADD_ASSIGN,
        InstArithmeticOp::Sub => Protocol::SUB_ASSIGN,
        InstArithmeticOp::Mul => Protocol::MUL_ASSIGN,
        InstArithmeticOp::Div => Protocol::DIV_ASSIGN,
        InstArithmeticOp::Rem => Protocol::REM_ASSIGN,
    }
}

#[inline(always)]
pub(super) fn eval_arithmetic_f64(op: InstArithmeticOp, lhs: f64, rhs: f64) -> f64 {
    match op {
        InstArithmeticOp::Add => lhs + rhs,
        InstArithmeticOp::Sub => lhs - rhs,
        InstArithmeticOp::Mul => lhs * rhs,
        InstArithmeticOp::Div => lhs / rhs,
        InstArithmeticOp::Rem => lhs % rhs,
    }
}

#[inline(always)]
pub(super) fn eval_arithmetic_i64(op: InstArithmeticOp, lhs: i64, rhs: i64) -> Option<i64> {
    match op {
        InstArithmeticOp::Add => lhs.checked_add(rhs),
        InstArithmeticOp::Sub => lhs.checked_sub(rhs),
        InstArithmeticOp::Mul => lhs.checked_mul(rhs),
        InstArithmeticOp::Div => lhs.checked_div(rhs),
        InstArithmeticOp::Rem => lhs.checked_rem(rhs),
    }
}

#[inline(always)]
pub(super) fn eval_arithmetic_u64(op: InstArithmeticOp, lhs: u64, rhs: u64) -> Option<u64> {
    match op {
        InstArithmeticOp::Add => lhs.checked_add(rhs),
        InstArithmeticOp::Sub => lhs.checked_sub(rhs),
        InstArithmeticOp::Mul => lhs.checked_mul(rhs),
        InstArithmeticOp::Div => lhs.checked_div(rhs),
        InstArithmeticOp::Rem => lhs.checked_rem(rhs),
    }
}

#[inline(always)]
pub(super) fn bitwise_protocol(op: InstBitwiseOp) -> Protocol {
    match op {
        InstBitwiseOp::BitAnd => Protocol::BIT_AND,
        InstBitwiseOp::BitXor => Protocol::BIT_XOR,
        InstBitwiseOp::BitOr => Protocol::BIT_OR,
    }
}

#[inline(always)]
pub(super) fn assign_bitwise_protocol(op: InstBitwiseOp) -> Protocol {
    match op {
        InstBitwiseOp::BitAnd => Protocol::BIT_AND_ASSIGN,
        InstBitwiseOp::BitXor => Protocol::BIT_XOR_ASSIGN,
        InstBitwiseOp::BitOr => Protocol::BIT_OR_ASSIGN,
    }
}

#[inline(always)]
pub(super) fn eval_bitwise_i64(op: InstBitwiseOp, lhs: i64, rhs: i64) -> i64 {
    match op {
        InstBitwiseOp::BitAnd => lhs & rhs,
        InstBitwiseOp::BitXor => lhs ^ rhs,
        InstBitwiseOp::BitOr => lhs | rhs,
    }
}

#[inline(always)]
pub(super) fn eval_bitwise_u64(op: InstBitwiseOp, lhs: u64, rhs: u64) -> u64 {
    match op {
        InstBitwiseOp::BitAnd => lhs & rhs,
        InstBitwiseOp::BitXor => lhs ^ rhs,
        InstBitwiseOp::BitOr => lhs | rhs,
    }
}

#[inline(always)]
pub(super) fn eval_bitwise_bool(op: InstBitwiseOp, lhs: bool, rhs: bool) -> bool {
    match op {
        InstBitwiseOp::BitAnd => lhs & rhs,
        InstBitwiseOp::BitXor => lhs ^ rhs,
        InstBitwiseOp::BitOr => lhs | rhs,
    }
}

#[cold]
pub(super) fn shift_error(op: InstShiftOp) -> VmErrorKind {
    match op {
        InstShiftOp::Shl => VmErrorKind::Overflow,
        InstShiftOp::Shr => VmErrorKind::Underflow,
    }
}

#[inline(always)]
pub(super) fn shift_protocol(op: InstShiftOp) -> Protocol {
    match op {
        InstShiftOp::Shl => Protocol::SHL,
        InstShiftOp::Shr => Protocol::SHR,
    }
}

#[inline(always)]
pub(super) fn assign_shift_protocol(op: InstShiftOp) -> Protocol {
    match op {
        InstShiftOp::Shl => Protocol::SHL_ASSIGN,
        InstShiftOp::Shr => Protocol::SHR_ASSIGN,
    }
}

#[inline(always)]
pub(super) fn eval_shift_i64(op: InstShiftOp, lhs: i64, rhs: u32) -> Option<i64> {
    match op {
        InstShiftOp::Shl => lhs.checked_shl(rhs),
        InstShiftOp::Shr => lhs.checked_shr(rhs),
    }
}

#[inline(always)]
pub(super) fn eval_shift_u64(op: InstShiftOp, lhs: u64, rhs: u32) -> Option<u64> {
    match op {
        InstShiftOp::Shl => lhs.checked_shl(rhs),
        InstShiftOp::Shr => lhs.checked_shr(rhs),
    }
}
