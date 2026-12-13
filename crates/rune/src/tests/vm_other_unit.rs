//! Tests for what a machine is left with when an execution which borrows it ends
//! while a function which belongs to another unit is running.

prelude!();

use core::future::Future;
use core::pin::pin;
use core::task::{Context as TaskContext, Poll, Waker};

use crate::alloc::limit;
use crate::runtime::{budget, Globals, Isolated, RuntimeContext, Unit, VmExecution, VmOutcome};

/// What the machine runs itself.
const OWN: &str = r#"
    static NAME = "own";

    pub fn name() {
        NAME.clone()
    }

    pub fn calls(f, n) {
        f(n) + 1000
    }

    pub async fn awaits(f, n) {
        f(n).await + 1000
    }

    pub fn yields(f, n) {
        yield f(n);
        f(n) + 1000
    }

    pub async fn streams(f, n) {
        yield 1;
        f(n).await + 1000
    }
"#;

/// What the functions which are handed to the machine belong to. It has no
/// `name`, so looking that up here instead fails.
const OTHER: &str = r#"
    static NAME = "other";

    fn fails_inside() {
        panic!("failed in {NAME}")
    }

    fn fails(n) {
        fails_inside() + n
    }

    fn sums(n) {
        let sum = 0;

        for i in 0..n {
            sum += i;
        }

        sum
    }

    async fn waits(n) {
        pending().await;
        n
    }

    pub fn function(name) {
        match name {
            "fails" => fails,
            "sums" => sums,
            "waits" => waits,
        }
    }

    pub fn through(f) {
        move |n| f(n) + 100
    }
"#;

/// A machine, and what it has to be left with.
struct Own {
    vm: Vm,
    context: Arc<RuntimeContext>,
    unit: Arc<Unit>,
    globals: Globals,
}

impl Own {
    fn new(vm: Vm) -> Self {
        Self {
            context: vm.context().clone(),
            unit: vm.unit().clone(),
            globals: vm.globals().clone(),
            vm,
        }
    }

    #[track_caller]
    fn check(&mut self) {
        assert!(self.vm.is_same_context(&self.context), "context");
        assert!(self.vm.is_same_unit(&self.unit), "unit");
        assert!(self.vm.is_same_globals(&self.globals), "globals");

        let name = self.vm.call(["name"], ()).expect("calling `name`");
        assert_eq!(from_value::<String>(name).expect("a string"), "own");
    }
}

/// Run the test with a machine and two others to get functions from, first with
/// a runtime context each and then with one that they share.
fn each(test: impl Fn(&mut Own, [&mut Vm; 2]) -> Result<()>) -> Result<()> {
    let mut module = Module::new();
    module
        .function("pending", core::future::pending::<()>)
        .build()?;

    let mut context = Context::with_default_modules()?;
    context.install(module)?;

    let shared = Arc::try_new(context.runtime()?)?;

    for share in [false, true] {
        let machine = |source| -> Result<Vm> {
            let mut sources = crate::tests::sources(source);
            let unit = crate::prepare(&mut sources)
                .with_context(&context)
                .build()?;
            let unit = Arc::try_new(unit)?;

            let runtime = if share {
                shared.clone()
            } else {
                Arc::try_new(context.runtime()?)?
            };

            let globals = Globals::new(unit.clone())?;
            Ok(Vm::new(runtime, unit).with_globals(globals))
        };

        let mut own = Own::new(machine(OWN)?);
        test(&mut own, [&mut machine(OTHER)?, &mut machine(OTHER)?])?;
        own.check();
    }

    Ok(())
}

fn function(other: &mut Vm, name: &str) -> Result<Value> {
    Ok(other.call(["function"], (name,))?)
}

/// How many calls into another unit are running.
fn depth(vm: &Vm) -> usize {
    let frames = vm.call_frames().iter();
    frames
        .filter(|f| matches!(f.isolated, Isolated::Isolated))
        .count()
}

/// Run the execution until it is interrupted `expected` units deep.
fn run_to_depth(execution: &mut VmExecution<&mut Vm>, expected: usize) -> Result<()> {
    for _ in 0..1000 {
        let outcome = budget::with(1, || execution.resume().complete()).call()?;
        assert!(matches!(outcome, VmOutcome::Limited));

        if depth(execution.vm()) == expected {
            return Ok(());
        }
    }

    panic!("the execution never got {expected} units deep");
}

/// Poll the future once, which has to leave it pending, and drop it.
#[track_caller]
fn poll_once<T>(future: impl Future<Output = T>) {
    let mut cx = TaskContext::from_waker(Waker::noop());
    assert!(matches!(pin!(future).poll(&mut cx), Poll::Pending));
}

/// Without this a call returns into the instructions of the wrong unit, which
/// it did for units sharing a context.
#[test]
fn a_call_returns_to_the_unit_it_was_made_from() -> Result<()> {
    each(|own, [a, b]| {
        let f = function(a, "sums")?;
        let value = own.vm.call(["calls"], (f.clone(), 10i64))?;
        assert_eq!(from_value::<i64>(value)?, 1045);
        own.check();

        let f = b.call(["through"], (f,))?;
        let value = own.vm.call(["calls"], (f, 10i64))?;
        assert_eq!(from_value::<i64>(value)?, 1145);
        Ok(())
    })
}

/// Otherwise one callback which fails breaks every later call.
#[test]
fn an_error_leaves_the_machine_with_its_own_unit() -> Result<()> {
    each(|own, [a, b]| {
        let f = function(a, "fails")?;

        own.vm.call(["calls"], (f.clone(), 1i64)).unwrap_err();
        own.check();

        let mut execution = own.vm.execute(["calls"], (f.clone(), 1i64))?;
        execution.complete().unwrap_err();
        own.check();

        let mut generator = own.vm.execute(["yields"], (f.clone(), 1i64))?;
        generator.resume().complete().err().expect("an error");
        own.check();

        let f = b.call(["through"], (f,))?;
        own.vm.call(["calls"], (f, 1i64)).unwrap_err();
        Ok(())
    })
}

/// The machine is given its own unit back once it has failed, which must not
/// happen before the error has recorded where that was.
#[test]
fn an_error_refers_to_the_unit_it_happened_in() -> Result<()> {
    fn function_at(unit: &Unit, ip: usize) -> Option<String> {
        let debug = unit.debug_info()?;
        let (_, hash) = debug.functions_rev.range(..=ip).next_back()?;
        Some(debug.functions.get(hash)?.path.to_string())
    }

    each(|own, [a, _]| {
        let f = function(a, "fails")?;
        let error = own.vm.call(["calls"], (f, 1i64)).unwrap_err();
        assert!(error.to_string().contains("failed in other"), "{error}");

        let location = error.first_location().expect("a location");
        assert!(Arc::ptr_eq(&location.unit, a.unit()));
        assert_eq!(
            function_at(&location.unit, location.ip).as_deref(),
            Some("fails_inside")
        );
        assert_eq!(location.frames.len(), 2);
        Ok(())
    })
}

#[test]
fn an_interruption_leaves_the_machine_with_its_own_unit() -> Result<()> {
    each(|own, [a, b]| {
        let f = function(a, "sums")?;

        let mut execution = own.vm.execute(["calls"], (f.clone(), 10i64))?;
        run_to_depth(&mut execution, 1)?;
        drop(execution);
        own.check();

        let f = b.call(["through"], (f,))?;
        let mut execution = own.vm.execute(["calls"], (f, 10i64))?;
        run_to_depth(&mut execution, 2)?;
        // Nothing has to drop the execution for the machine to be usable.
        own.check();
        Ok(())
    })
}

/// The unit which was running has to be there again when the execution is
/// resumed, whether it still borrows the machine or not.
#[test]
fn an_interrupted_execution_continues_in_the_other_unit() -> Result<()> {
    fn complete<T>(mut execution: VmExecution<T>) -> Result<i64>
    where
        T: AsRef<Vm> + AsMut<Vm>,
    {
        let unit = execution.vm().unit().clone();

        loop {
            let outcome = budget::with(1, || execution.resume().complete()).call()?;
            assert!(execution.vm().is_same_unit(&unit));

            if !matches!(outcome, VmOutcome::Limited) {
                return Ok(from_value(outcome.into_complete()?)?);
            }
        }
    }

    each(|own, [a, b]| {
        let f = function(a, "sums")?;
        let f = b.call(["through"], (f,))?;

        let execution = own.vm.execute(["calls"], (f.clone(), 10i64))?;
        assert_eq!(complete(execution)?, 1145);
        own.check();

        let mut execution = own.vm.execute(["calls"], (f, 10i64))?;
        run_to_depth(&mut execution, 2)?;
        let execution = execution.into_owned();
        own.check();

        assert_eq!(complete(execution.try_clone()?)?, 1145);
        assert_eq!(complete(execution)?, 1145);
        Ok(())
    })
}

/// A generator which is interrupted reports that as an error, and might be
/// dropped wherever that was.
#[test]
fn a_generator_leaves_the_machine_with_its_own_unit() -> Result<()> {
    each(|own, [a, _]| {
        let f = function(a, "sums")?;

        let mut generator = own
            .vm
            .execute(["yields"], (f.clone(), 10i64))?
            .into_generator();
        let value = generator.next()?.expect("a value");
        assert_eq!(from_value::<i64>(value)?, 45);
        drop(generator);
        own.check();

        for permits in 0..1000 {
            let mut generator = own
                .vm
                .execute(["yields"], (f.clone(), 10i64))?
                .into_generator();

            let result = budget::with(permits, || {
                generator.next()?;
                generator.next()
            })
            .call();

            drop(generator);
            own.check();

            if result.is_ok() {
                return Ok(());
            }
        }

        panic!("the generator never completed");
    })
}

#[test]
fn a_pending_future_leaves_the_machine_with_its_own_unit() -> Result<()> {
    each(|own, [a, _]| {
        let f = function(a, "waits")?;

        poll_once(own.vm.async_call(["awaits"], (f.clone(), 1i64)));
        own.check();

        let mut execution = own.vm.execute(["awaits"], (f.clone(), 1i64))?;
        poll_once(execution.resume());
        drop(execution);
        own.check();

        let mut stream = own.vm.execute(["streams"], (f, 1i64))?.into_stream();
        block_on(stream.next())?;
        poll_once(stream.next());
        drop(stream);
        Ok(())
    })
}

/// What the machine had is put aside when another unit is called, and is lost if
/// running out of memory gets in between.
#[test]
fn running_out_of_memory_leaves_the_machine_with_its_own_unit() -> Result<()> {
    each(|own, [a, b]| {
        let f = function(a, "sums")?;
        let f = b.call(["through"], (f,))?;

        for bytes in 0..100_000 {
            // A new machine has nothing allocated which it could use instead.
            let vm = Vm::new(own.context.clone(), own.unit.clone());
            let mut own = Own::new(vm.with_globals(own.globals.clone()));
            let f = f.clone();
            let result = limit::with(bytes, || own.vm.call(["calls"], (f, 10i64))).call();
            own.check();

            if result.is_ok() {
                return Ok(());
            }
        }

        panic!("the call never completed");
    })
}
