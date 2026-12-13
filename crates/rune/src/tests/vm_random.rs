//! Tests for how the hashing done by scripts is seeded.
//!
//! The keys belong to a virtual machine: every machine it gives rise to has to
//! share them, or a hash made in one part of a script does not match the same
//! hash made in another.

prelude!();

use std::sync::LazyLock;

use crate::runtime::{EnvProtocolCaller, ProtocolCaller, SyncFunction, Unit};

/// What a machine does which depends on how it is seeded: the hash of a value,
/// and the order of the same keys in two maps and a set.
const OBSERVE: &str = r#"
    use std::collections::{HashMap, HashSet};
    use std::ops::hash;

    fn map() {
        let m = HashMap::new();

        for n in 0..64 {
            m.insert(n, n);
        }

        m
    }

    pub fn keys() {
        map().keys().collect::<Vec>()
    }

    pub fn hashed() {
        hash("value")
    }

    pub fn observe() {
        (hashed(), keys(), keys(), (0..64).iter().collect::<HashSet>().iter().collect::<Vec>())
    }
"#;

type Observed = (u64, Vec<i64>, Vec<i64>, Vec<i64>);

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

/// Another machine which runs the same thing.
fn another(vm: &Vm) -> Vm {
    Vm::new(vm.context().clone(), vm.unit().clone())
}

fn observe(vm: &mut Vm) -> Result<Observed> {
    Ok(from_value(vm.call(["observe"], ())?)?)
}

fn keys(vm: &mut Vm) -> Result<Vec<i64>> {
    Ok(from_value(vm.call(["keys"], ())?)?)
}

fn hashed(vm: &mut Vm) -> Result<u64> {
    Ok(from_value(vm.call(["hashed"], ())?)?)
}

/// This is what a seed is for.
#[test]
fn the_same_seed_gives_the_same_result() -> Result<()> {
    let vm = machine(OBSERVE)?;

    let a = observe(&mut another(&vm).with_seed(42))?;
    let b = observe(&mut another(&vm).with_seed(42))?;
    assert_eq!(a, b);

    let a = observe(&mut another(&vm).without_randomness())?;
    let b = observe(&mut another(&vm).without_randomness())?;
    assert_eq!(a, b);
    Ok(())
}

#[test]
fn different_seeds_give_different_results() -> Result<()> {
    let vm = machine(OBSERVE)?;

    let observed = [
        observe(&mut another(&vm).with_seed(1))?,
        observe(&mut another(&vm).with_seed(2))?,
        observe(&mut another(&vm).without_randomness())?,
        observe(&mut another(&vm))?,
        observe(&mut another(&vm))?,
    ];

    for (n, a) in observed.iter().enumerate() {
        for b in observed.iter().skip(n + 1) {
            assert_ne!(a.0, b.0);
            assert_ne!(a.1, b.1);
        }
    }

    Ok(())
}

/// A map which is filled by iterating over another takes quadratic time if the
/// two place their keys the same way, which they do if they share keys.
#[test]
fn two_maps_in_one_machine_are_ordered_differently() -> Result<()> {
    let vm = machine(OBSERVE)?;

    for vm in [another(&vm), another(&vm).with_seed(42)] {
        let mut vm = vm;
        let (_, a, b, c) = observe(&mut vm)?;
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(b, c);
    }

    Ok(())
}

/// If using a machine again started its state over, every map it constructs
/// would be keyed like the one constructed at the same point the last time.
#[test]
fn using_a_machine_again_does_not_repeat_keys() -> Result<()> {
    let mut vm = machine(OBSERVE)?.with_seed(42);

    let hash = hashed(&mut vm)?;
    let a = keys(&mut vm)?;

    vm.clear();
    *vm.unit_mut() = vm.unit().clone();
    *vm.context_mut() = vm.context().clone();

    assert_ne!(a, keys(&mut vm)?);
    assert_eq!(hash, hashed(&mut vm)?);
    Ok(())
}

/// An owned execution takes the stack out of the machine it came from, but the
/// machine can be used again, so they have to draw from the same state.
#[test]
fn an_owned_execution_shares_the_state() -> Result<()> {
    let mut vm = machine(
        r#"
        pub fn main() {
            let set = (0..64).iter().collect::<std::collections::HashSet>();
            (std::ops::hash("value"), set.iter().collect::<Vec>())
        }
        "#,
    )?
    .with_seed(42);

    let mut a = vm.execute(["main"], ())?.into_owned();
    let mut b = vm.execute(["main"], ())?.into_owned();

    let a: (u64, Vec<i64>) = from_value(a.complete()?)?;
    let b: (u64, Vec<i64>) = from_value(b.complete()?)?;

    assert_eq!(a.0, b.0);
    assert_ne!(a.1, b.1);
    Ok(())
}

/// Each of these runs in a machine of its own, or is a call which a native
/// function makes back into the script.
#[test]
fn a_hash_agrees_wherever_it_is_made() -> Result<()> {
    let mut vm = machine(
        r#"
        use std::ops::hash;

        fn function(value) {
            hash(value)
        }

        fn generator(value) {
            yield hash(value);
        }

        async fn stream(value) {
            yield hash(value);
        }

        async fn future(value) {
            hash(value)
        }

        pub async fn main() {
            let value = "value";
            let closure = || hash(value);
            let nested = || [value].iter().map(hash).next().unwrap();
            let block = async { hash(value) };
            let generator_fn = generator;
            let stream_fn = stream;
            let future_fn = future;

            let selected = select {
                hash = future(value) => hash,
            };

            [
                hash(value),
                function(value),
                closure(),
                Some(value).map(hash).unwrap(),
                Some(value).map(|value| hash(value)).unwrap(),
                Some(value).map(|_| nested()).unwrap(),
                generator(value).next().unwrap(),
                Some(value).map(generator).unwrap().next().unwrap(),
                stream(value).next().await.unwrap(),
                Some(value).map(stream).unwrap().next().await.unwrap(),
                future(value).await,
                Some(value).map(future).unwrap().await,
                generator_fn(value).next().unwrap(),
                stream_fn(value).next().await.unwrap(),
                future_fn(value).await,
                block.await,
                selected,
            ]
        }
        "#,
    )?;

    let value = block_on(vm.async_call(["main"], ()))?;
    let hashes: Vec<u64> = from_value(value)?;

    assert_eq!(hashes.len(), 17);
    assert!(hashes.iter().all(|h| *h == hashes[0]), "{hashes:?}");
    Ok(())
}

/// A protocol function which the unit provides is called in a machine of its
/// own, which only has the environment to go by.
///
/// The protocol is named after the method, since a script has no way to
/// implement one of the real ones.
#[test]
fn a_hash_agrees_in_a_protocol_function() -> Result<()> {
    static PROTOCOL: LazyLock<Protocol> = LazyLock::new(|| {
        let mut protocol = Protocol::GET;
        protocol.name = "hash_it";
        protocol.hash = Hash::ident("hash_it");
        protocol
    });

    let mut vm = machine(
        r#"
        struct Type;

        impl Type {
            fn hash_it(self) {
                std::ops::hash("value")
            }
        }

        pub fn instance() {
            Type
        }

        pub fn hashed() {
            std::ops::hash("value")
        }
        "#,
    )?;

    let instance = vm.call(["instance"], ())?;
    let value = vm.with(|| EnvProtocolCaller.call_protocol_fn(&PROTOCOL, instance, &mut ()))?;

    assert_eq!(from_value::<u64>(value)?, hashed(&mut vm)?);
    Ok(())
}

/// A function which has been taken out of a machine is called by the host with
/// no machine running, so it has to bring the state along.
#[test]
fn a_function_called_by_the_host_agrees_with_its_machine() -> Result<()> {
    let mut vm = machine(
        r#"
        use std::ops::hash;

        pub fn hashed() {
            hash(42)
        }

        pub fn closure() {
            let value = 42;
            || hash(value)
        }
        "#,
    )?;

    let native = vm.lookup_function(rune::item!(::std::ops::hash))?;
    let function = vm.lookup_function(["hashed"])?;
    let closure: Function = from_value(vm.call(["closure"], ())?)?;
    let sync: SyncFunction = from_value(vm.call(["closure"], ())?)?;

    let expected = hashed(&mut vm)?;

    assert_eq!(native.call::<u64>((42,))?, expected);
    assert_eq!(function.call::<u64>(())?, expected);
    assert_eq!(closure.call::<u64>(())?, expected);
    assert_eq!(sync.call::<u64>(())?, expected);

    let expected_in_another = hashed(&mut another(&vm).with_seed(42))?;
    let mut other = another(&vm).with_seed(42);

    // While a machine is running its state is the one which is used, whoever
    // the function belongs to.
    assert_eq!(hashed(&mut other)?, expected_in_another);
    let hash = other.with(|| native.call::<u64>((42,)))?;
    assert_eq!(hash, expected_in_another);
    let hash = other.with(|| closure.call::<u64>(()))?;
    assert_eq!(hash, expected_in_another);

    // And the one it was called in has not been left behind.
    assert_eq!(native.call::<u64>((42,))?, expected);
    Ok(())
}

/// The entries of a map are placed by the keys it was constructed with, so it
/// has to keep those wherever it goes.
#[test]
fn a_map_moved_to_another_machine_finds_its_entries() -> Result<()> {
    let vm = machine(
        r#"
        use std::collections::HashMap;

        pub fn build() {
            let m = HashMap::new();

            for n in 0..64 {
                m.insert(n, n * 2);
            }

            m
        }

        pub fn check(m) {
            for n in 0..64 {
                if m.get(n) != Some(n * 2) {
                    return false;
                }
            }

            for n in 64..1024 {
                m.insert(n, n * 2);
            }

            let copy = m.clone();

            for n in 0..1024 {
                if copy.remove(n) != Some(n * 2) {
                    return false;
                }
            }

            m.len() == 1024 && copy.is_empty()
        }
        "#,
    )?;

    let map = another(&vm).with_seed(1).call(["build"], ())?;
    let found = another(&vm).with_seed(2).call(["check"], (map,))?;
    assert!(from_value::<bool>(found)?);
    Ok(())
}

/// Setting up the state is the first thing a machine allocates, and running out
/// of memory there has to be an error like it is anywhere else.
#[test]
fn failing_to_set_up_the_state_is_an_error() -> Result<()> {
    let mut vm = Vm::without_runtime(Arc::try_new(Unit::default())?)?;
    let result = alloc::limit::with(0, || vm.random().source().map(|_| ())).call();
    assert!(result.is_err());

    vm = vm.with_seed(42);
    assert!(vm.random().source().is_ok());
    Ok(())
}
