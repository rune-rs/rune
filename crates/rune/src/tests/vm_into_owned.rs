//! Tests for turning an execution which borrows its machine into one which owns
//! it, wherever the execution has gotten to.

prelude!();

use crate::runtime::{budget, VmExecution, VmOutcome};

const SOURCE: &str = r#"
    pub fn first() {
        1
    }

    pub fn second() {
        2
    }

    pub fn yields(a) {
        let b = yield a + 1;
        let c = yield a + b;
        a + b + c
    }

    fn inner(n) {
        let sum = 0;

        for i in 0..n {
            sum += i;
        }

        sum
    }

    fn middle(n) {
        inner(n) + 100
    }

    pub fn nested(n) {
        middle(n) + 1000
    }

    pub fn function() {
        inner
    }

    pub fn calls(f, n) {
        f(n) + 1000
    }
"#;

fn machine(source: &str) -> Result<Vm> {
    let context = Context::with_default_modules()?;
    let mut sources = crate::tests::sources(source);
    let mut diagnostics = Diagnostics::new();
    Ok(crate::tests::vm(
        &context,
        &mut sources,
        &mut diagnostics,
        false,
    )?)
}

/// Run the execution until it has been interrupted in a state which `stop`
/// accepts.
fn run_until(
    execution: &mut VmExecution<&mut Vm>,
    stop: impl Fn(&VmExecution<&mut Vm>) -> bool,
) -> Result<()> {
    for _ in 0..1000 {
        let outcome = budget::with(1, || execution.resume().complete()).call()?;
        assert!(matches!(outcome, VmOutcome::Limited));

        if stop(execution) {
            return Ok(());
        }
    }

    panic!("the execution never got to the expected state");
}

#[test]
fn runs_the_function_it_was_given() -> Result<()> {
    let mut vm = machine(SOURCE)?;

    for (name, expected) in [("first", 1), ("second", 2)] {
        let mut execution = vm.execute([name], ())?.into_owned();
        assert_eq!(from_value::<i64>(execution.complete()?)?, expected);
    }

    Ok(())
}

#[test]
fn continues_after_a_yield() -> Result<()> {
    let mut vm = machine(SOURCE)?;
    let mut execution = vm.execute(["yields"], (10i64,))?;

    let VmOutcome::Yielded(value) = execution.resume().complete()? else {
        panic!("expected a yield");
    };

    assert_eq!(from_value::<i64>(value)?, 11);

    let mut execution = execution.into_owned();

    // Using the machine again must not disturb the execution taken out of it.
    assert_eq!(from_value::<i64>(vm.call(["second"], ())?)?, 2);

    let value = crate::to_value(20i64)?;

    let VmOutcome::Yielded(value) = execution.resume().with_value(value).complete()? else {
        panic!("expected a yield");
    };

    assert_eq!(from_value::<i64>(value)?, 30);

    let value = crate::to_value(30i64)?;
    let value = execution.resume().with_value(value).complete()?;
    assert_eq!(from_value::<i64>(value.into_complete()?)?, 60);
    Ok(())
}

#[test]
fn returns_through_nested_call_frames() -> Result<()> {
    let mut vm = machine(SOURCE)?;
    let mut execution = vm.execute(["nested"], (10i64,))?;
    run_until(&mut execution, |e| e.vm().call_frames().len() == 2)?;

    let last_ip = execution.vm().last_ip();
    let mut execution = execution.into_owned();
    assert_eq!(execution.vm().last_ip(), last_ip);
    assert_eq!(execution.vm().call_frames().len(), 2);

    assert!(vm.call_frames().is_empty());
    assert_eq!(from_value::<i64>(vm.call(["second"], ())?)?, 2);

    assert_eq!(from_value::<i64>(execution.complete()?)?, 1145);
    Ok(())
}

/// An execution which is interrupted while a function which belongs to another
/// unit runs has to take that unit with it, and leave the machine with its own.
#[test]
fn leaves_the_machine_with_its_own_unit() -> Result<()> {
    let mut other = machine(SOURCE)?;
    let function = other.call(["function"], ())?;

    let mut vm = machine(SOURCE)?;
    let context = vm.context().clone();
    let unit = vm.unit().clone();
    let globals = vm.globals().clone();

    let mut execution = vm.execute(["calls"], (function, 10i64))?;
    run_until(&mut execution, |e| !e.vm().call_frames().is_empty())?;

    let mut execution = execution.into_owned();
    assert!(execution.vm().is_same_unit(&unit));
    assert!(Arc::ptr_eq(execution.unit(), other.unit()));

    assert!(vm.is_same(&context, &unit));
    assert!(vm.is_same_globals(&globals));
    assert_eq!(from_value::<i64>(vm.call(["second"], ())?)?, 2);

    assert_eq!(from_value::<i64>(execution.complete()?)?, 1045);
    assert!(execution.vm().is_same(&context, &unit));
    assert!(Arc::ptr_eq(execution.unit(), &unit));
    Ok(())
}
