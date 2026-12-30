//! Tests for the common cases which the run loop completes on its own.
//!
//! An instruction which turns out not to be one of them is run again by its
//! regular handler, and the instruction pointer is only stored when the loop
//! is left. Neither may be possible to tell from the outside.

prelude!();

use crate::runtime::{budget, VmOutcome};

use VmErrorKind::*;

/// Covers every instruction the loop completes, with operands it takes and
/// operands it has to turn down.
///
/// Nothing in here may take permits other than for the instructions it is made
/// of, such as formatting a value does, since it is run one permit at a time.
const PROGRAM: &str = r#"
struct Body { x, name }

pub fn main() {
    let body = Body { x: 1.5, name: "a" };
    let total = 0;

    for i in 0..10 {
        if i % 2 == 0 {
            total += i;
        } else {
            total = total - 1;
        }

        body.x += 0.5;
        body.x = body.x * 2.0 / 2.0;
        let name = body.name;
        body.name = name;

        // The register held a string, so the result replaces a heap value.
        let reused = "text";
        reused = total + 1;
        total = reused - 1;
    }

    let n = 0u64;

    for i in 0u64..4u64 {
        n += i;
    }

    let count = 0;

    for _ in 0..3 {
        count += 1;
    }

    [total, (body.x * 2.0) as i64, n as i64, count]
}
"#;

const EXPECTED: [i64; 4] = [15, 13, 6, 3];

fn build(source: &str) -> Vm {
    let context = Context::with_default_modules().expect("Failed to build context");
    let mut sources = crate::tests::sources(source);
    let mut diagnostics = Diagnostics::new();

    crate::tests::vm(&context, &mut sources, &mut diagnostics, false)
        .expect("Source should compile")
}

/// Run the program `permits` instructions at a time, returning how many times
/// it was stopped.
fn run_in_steps(permits: usize) -> (Vec<i64>, usize) {
    let mut vm = build(PROGRAM);
    let mut execution = vm.execute(["main"], ()).expect("Should be callable");
    let mut stops = 0;

    loop {
        let outcome = budget::with(permits, || execution.resume().complete())
            .call()
            .expect("Should not error");

        match outcome {
            VmOutcome::Complete(value) => {
                return (crate::from_value(value).expect("Unexpected output"), stops);
            }
            VmOutcome::Limited => stops += 1,
            VmOutcome::Yielded(..) => panic!("Should not yield"),
        }
    }
}

/// If the instruction pointer was not stored when the budget runs out, an
/// execution which is resumed would repeat or skip instructions.
#[test]
fn stopping_between_any_two_instructions_changes_nothing() {
    let output: Vec<i64> = build(PROGRAM)
        .call(["main"], ())
        .and_then(|value| Ok(crate::from_value(value)?))
        .expect("Should not error");

    assert_eq!(output, EXPECTED);
    assert_eq!(run_in_steps(1).0, EXPECTED);
    assert_eq!(run_in_steps(3).0, EXPECTED);
}

/// An instruction which is handed over to its regular handler would cost two
/// permits if it was charged for again there.
#[test]
fn an_instruction_costs_one_permit() {
    let (_, stops) = run_in_steps(1);

    // The last instruction completes the program rather than being stopped at.
    let instructions = stops + 1;

    assert_eq!(run_in_steps(instructions).1, 0);
    assert_eq!(run_in_steps(instructions - 1).1, 1);
}

/// Errors are only raised by the regular handlers, so an operation which the
/// loop turns down because it fails has to reach one.
#[test]
fn failing_arithmetic_is_still_an_error() {
    assert_vm_error!(
        "struct S { v } let s = S { v: 9223372036854775807 }; for _ in 0..2 { s.v += 1; }",
        Overflow => {}
    );

    assert_vm_error!(
        "let a = 0u64; for _ in 0..2 { a = a - 1u64; }",
        Underflow => {}
    );

    assert_vm_error!(
        "let a = 1; let b = 0; a / b",
        DivideByZero => {}
    );
}

/// The range is advanced before the loop body runs, and the last value cannot
/// be advanced from without overflowing.
#[test]
fn a_range_reaches_the_largest_integer() {
    let out: i64 = rune! {
        let last = 0;

        for i in 9223372036854775805..9223372036854775807 {
            last = i;
        }

        last
    };

    assert_eq!(out, i64::MAX - 1);
}
