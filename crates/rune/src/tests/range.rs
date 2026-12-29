prelude!();

use ErrorKind::*;
use VmErrorKind::*;

#[test]
fn unsupported_compile_range() {
    assert_errors! {
        "'a'..=",
        span!(0, 6), Custom { error } => {
            assert_eq!(error.to_string(), "Unsupported range, you probably want `..` instead of `..=`")
        }
    };

    assert_errors! {
        "..=",
        span!(0, 3), Custom { error } => {
            assert_eq!(error.to_string(), "Unsupported range, you probably want `..` instead of `..=`")
        }
    };
}

#[test]
fn unsupported_iter_range() {
    assert_vm_error!(
        "(1.0..).iter()",
        UnsupportedIterRangeFrom { start } => {
            assert_eq!(start, f64::type_info());
        }
    );

    assert_vm_error!(
        "(1.0..2.0).iter()",
        UnsupportedIterRange { start, end } => {
            assert_eq!(start, f64::type_info());
            assert_eq!(end, f64::type_info());
        }
    );

    assert_vm_error!(
        "(1.0..=2.0).iter()",
        UnsupportedIterRangeInclusive { start, end } => {
            assert_eq!(start, f64::type_info());
            assert_eq!(end, f64::type_info());
        }
    );

    assert_vm_error!(
        "for _ in 1.0..{}",
        UnsupportedIterRangeFrom { start } => {
            assert_eq!(start, f64::type_info());
        }
    );
}

/// Stepping past the last value of a `start..` range used to panic in Rust for
/// characters, and for integers when overflow checks are enabled. Without them
/// an integer range started over from its smallest value.
#[test]
fn range_from_reports_an_overflow() {
    assert_vm_error!(r"('\u{10ffff}'..).iter().take(2).collect::<Vec>()", Overflow => {});
    assert_vm_error!("(i64::MAX..).iter().take(2).collect::<Vec>()", Overflow => {});
    assert_vm_error!("(u64::MAX..).iter().take(2).collect::<Vec>()", Overflow => {});
    assert_vm_error!("for _ in i64::MAX.. {}", Overflow => {});
    assert_vm_error!("(i64::MAX..).iter().nth(1)", Overflow => {});
}

/// The last value itself is part of the range.
#[test]
fn range_from_includes_the_last_value() {
    let out: Vec<char> = rune!(('\u{10fffe}'..).iter().take(2).collect::<Vec>());
    assert_eq!(out, ['\u{10fffe}', '\u{10ffff}']);

    let out: Vec<i64> = rune!((9223372036854775806..).iter().take(2).collect::<Vec>());
    assert_eq!(out, [i64::MAX - 1, i64::MAX]);

    let out: Vec<u64> = rune!((u64::MAX..).iter().take(1).collect::<Vec>());
    assert_eq!(out, [u64::MAX]);

    let out: Vec<char> = rune!(('\u{d7ff}'..).iter().take(2).collect::<Vec>());
    assert_eq!(out, ['\u{d7ff}', '\u{e000}']);
}
