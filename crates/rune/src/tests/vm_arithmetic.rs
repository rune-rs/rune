prelude!();

use VmErrorKind::*;

macro_rules! op_tests {
    ($ty:ty, ! $lhs:literal = $out:expr) => {
        op_tests!(@unary $ty, !, $lhs, $out);
    };

    ($ty:ty, - $lhs:literal = $out:expr) => {
        op_tests!(@unary $ty, -, $lhs, $out);
    };

    ($ty:ty, $lhs:literal $op:tt $rhs:literal = $out:expr) => {
        op_tests!(@binary $ty, $lhs, $op, $rhs, $out);
    };

    (@binary $ty:ty, $lhs:literal, $op:tt, $rhs:literal, $out:expr) => {
        let out: $ty = rune!(let a = $lhs; let b = $rhs; a $op b);
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = {lhs}; let b = {rhs}; a {op}= b; a"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"struct Foo {{ padding, field }}; let a = Foo{{ padding: 0, field: {lhs} }}; let b = {rhs}; a.field {op}= b; a.field"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"enum Enum {{ Foo {{ padding, field }} }}; let a = Enum::Foo {{ padding: 0, field: {lhs} }}; let b = {rhs}; a.field {op}= b; a.field"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = #{{ padding: 0, field: {lhs} }}; let b = {rhs}; a.field {op}= b; a.field"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = (0, {lhs}); let b = {rhs}; a.1 {op}= b; a.1"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"struct Foo(padding, a); let a = Foo(0, {lhs}); let b = {rhs}; a.1 {op}= b; a.1"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"enum Enum {{ Foo(padding, a) }}; let a = Enum::Foo(0, {lhs}); let b = {rhs}; a.1 {op}= b; a.1"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = Ok({lhs}); let b = {rhs}; a.0 {op}= b; a.0"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = Some({lhs}); let b = {rhs}; a.0 {op}= b; a.0"#,
            lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);
    };

    (@unary $ty:ty, $op:tt, $lhs:literal, $out:expr) => {
        let out: $ty = rune!(let a = $lhs; $op a);
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = {lhs}; {op} a"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"struct Foo {{ padding, field }}; let a = Foo{{ padding: 0, field: {lhs} }}; {op} a.field"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"enum Enum {{ Foo {{ padding, field }} }}; let a = Enum::Foo {{ padding: 0, field: {lhs} }}; {op} a.field"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = #{{ padding: 0, field: {lhs} }}; {op} a.field"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = (0, {lhs}); {op} a.1"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"struct Foo(padding, a); let a = Foo(0, {lhs}); {op} a.1"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"enum Enum {{ Foo(padding, a) }}; let a = Enum::Foo(0, {lhs}); {op} a.1"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = Ok({lhs}); {op} a.0"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);

        let out: $ty = eval(&format!(
            r#"let a = Some({lhs}); {op} a.0"#,
            lhs = stringify!($lhs), op = stringify!($op),
        ));
        assert_eq!(out, $out);
    };
}

macro_rules! error_test {
    ($lhs:literal $op:tt $rhs:literal = $error:ident) => {
        assert_vm_error!(
            &format!(
                r#"let a = {lhs}; let b = {rhs}; a {op} b;"#,
                lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
            ),
            $error => {}
        );

        assert_vm_error!(
            &format!(
                r#"let a = {lhs}; let b = {rhs}; a {op}= b;"#,
                lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
            ),
            $error => {}
        );

        assert_vm_error!(
            &format!(
                r#"let a = #{{ padding: 0, field: {lhs} }}; let b = {rhs}; a.field {op}= b;"#,
                lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
            ),
            $error => {}
        );

        assert_vm_error!(
            &format!(
                r#"let a = (0, {lhs}); let b = {rhs}; a.1 {op}= b;"#,
                lhs = stringify!($lhs), rhs = stringify!($rhs), op = stringify!($op),
            ),
            $error => {}
        );
    }
}

macro_rules! unary_error_test {
    ($op:tt $lhs:literal = $error:ident) => {
        assert_vm_error!(
            &format!(
                r#"let a = {lhs}; {op} a;"#,
                lhs = stringify!($lhs), op = stringify!($op),
            ),
            $error => {}
        );

        assert_vm_error!(
            &format!(
                r#"let a = #{{ padding: 0, field: {lhs} }}; {op} a.field;"#,
                lhs = stringify!($lhs), op = stringify!($op),
            ),
            $error => {}
        );

        assert_vm_error!(
            &format!(
                r#"let a = (0, {lhs}); {op} a.1;"#,
                lhs = stringify!($lhs), op = stringify!($op),
            ),
            $error => {}
        );
    }
}

#[test]
fn i64() {
    op_tests!(i64, 10 + 2 = 12);
    op_tests!(i64, 10 - 2 = 8);
    op_tests!(i64, 10 * 2 = 20);
    op_tests!(i64, 10 / 2 = 5);
    op_tests!(i64, 10 % 3 = 1);
    op_tests!(i64, 0b1100 & 0b0110 = 0b1100 & 0b0110);
    op_tests!(i64, 0b1100 ^ 0b0110 = 0b1100 ^ 0b0110);
    op_tests!(i64, 0b1100 | 0b0110 = 0b1100 | 0b0110);
    op_tests!(i64, 0b1100 << 2 = 0b1100 << 2);
    op_tests!(i64, 0b1100 >> 2 = 0b1100 >> 2);
    op_tests!(i64, !0b10100i64 = !0b10100i64);
    op_tests!(i64, -10i64 = -10i64);

    error_test!(9223372036854775807i64 + 2 = Overflow);
    error_test!(-9223372036854775808i64 - 2 = Underflow);
    error_test!(9223372036854775807i64 * 2 = Overflow);
    error_test!(10 / 0 = DivideByZero);
    error_test!(10 % 0 = DivideByZero);
    error_test!(0b1 << 64 = Overflow);
    error_test!(0b1 >> 64 = Underflow);

    // The one division which fails without a divisor of zero. It was reported
    // as a division by zero, which is the only reason division usually fails.
    error_test!(-9223372036854775808i64 / -1 = Overflow);
    error_test!(-9223372036854775808i64 % -1 = Overflow);

    unary_error_test!(--9223372036854775808i64 = Overflow);
}

#[test]
fn u64() {
    op_tests!(u64, 0b1100 & 0b0110 = 0b1100 & 0b0110);
    op_tests!(u64, 0b1100 ^ 0b0110 = 0b1100 ^ 0b0110);
    op_tests!(u64, 0b1100 | 0b0110 = 0b1100 | 0b0110);
    op_tests!(u64, 0b1100 << 2 = 0b1100 << 2);
    op_tests!(u64, 0b1100 >> 2 = 0b1100 >> 2);
    op_tests!(u64, !0b10100u64 = !0b10100u64);

    error_test!(0b1 << 64 = Overflow);
    error_test!(0b1 >> 64 = Underflow);
}

#[test]
fn u8() {
    op_tests!(u8, 0b1100u8 & 0b0110u8 = 0b1100u8 & 0b0110u8);
    op_tests!(u8, 0b1100u8 ^ 0b0110u8 = 0b1100u8 ^ 0b0110u8);
    op_tests!(u8, 0b1100u8 | 0b0110u8 = 0b1100u8 | 0b0110u8);
    op_tests!(u8, 0b1100u8 << 2 = 0b1100u8 << 2);
    op_tests!(u8, 0b1100u8 >> 2 = 0b1100u8 >> 2);
    op_tests!(u64, !0b10100u8 = !0b10100u64);
}

#[test]
fn i8() {
    op_tests!(i8, 0b1100i8 & 0b0110i8 = 0b1100i8 & 0b0110i8);
    op_tests!(i8, 0b1100i8 ^ 0b0110i8 = 0b1100i8 ^ 0b0110i8);
    op_tests!(i8, 0b1100i8 | 0b0110i8 = 0b1100i8 | 0b0110i8);
    op_tests!(i8, 0b1100i8 << 2 = 0b1100i8 << 2);
    op_tests!(i8, 0b1100i8 >> 2 = 0b1100i8 >> 2);
    op_tests!(i64, !0b10100i8 = !0b10100i64);
}

/// Overflowing `pow` and `abs` is an error, the way overflowing any other
/// arithmetic is.
///
/// They were the two which wrapped instead, silently: `2.pow(64)` was `0` and
/// `i64::MIN.abs()` was `i64::MIN`, while `*` and unary `-` next to them
/// reported an overflow for the same numbers. Wrapping is still reachable, by
/// asking for it.
#[test]
fn pow_and_abs_report_an_overflow() {
    assert_vm_error!("let a = 2; a.pow(64);", Overflow => {});
    assert_vm_error!("let a = 2u64; a.pow(64);", Overflow => {});
    assert_vm_error!("let a = -9223372036854775808i64; a.abs();", Overflow => {});

    // What still holds.
    let out: i64 = eval("2.pow(10)");
    assert_eq!(out, 1024);

    let out: i64 = eval("(-10).abs()");
    assert_eq!(out, 10);

    // And what the wrapping and checked forms answer instead.
    let out: i64 = eval("2.wrapping_pow(64)");
    assert_eq!(out, 0);

    let out: i64 = eval("(-9223372036854775808i64).wrapping_abs()");
    assert_eq!(out, i64::MIN);

    let out: Option<i64> = eval("2.checked_pow(64)");
    assert_eq!(out, None);

    let out: Option<i64> = eval("(-9223372036854775808i64).checked_abs()");
    assert_eq!(out, None);
}

/// `char::to_digit` in Rust panics for a radix outside of `2..=36`. A script
/// which passes one gets an error instead of taking the host down with it.
#[test]
fn to_digit_reports_an_invalid_radix() {
    assert_vm_error!("'1'.to_digit(0)", Panic { .. } => {});
    assert_vm_error!("'1'.to_digit(1)", Panic { .. } => {});
    assert_vm_error!("'1'.to_digit(37)", Panic { .. } => {});

    let out: Option<u32> = eval("'1'.to_digit(2)");
    assert_eq!(out, Some(1));

    let out: Option<u32> = eval("'z'.to_digit(36)");
    assert_eq!(out, Some(35));
}

/// `f64::clamp` in Rust panics if `min > max` or if either is NaN.
#[test]
fn clamp_reports_invalid_limits() {
    assert_vm_error!("1.0.clamp(3.0, 2.0)", Panic { .. } => {});
    assert_vm_error!("1.0.clamp(f64::NAN, 2.0)", Panic { .. } => {});
    assert_vm_error!("1.0.clamp(0.0, f64::NAN)", Panic { .. } => {});

    let out: f64 = eval("1.0.clamp(2.0, 2.0)");
    assert_eq!(out, 2.0);

    let out: f64 = eval("f64::NAN.clamp(0.0, 1.0)");
    assert!(out.is_nan());
}
