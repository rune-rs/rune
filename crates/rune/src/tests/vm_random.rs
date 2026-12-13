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

/// Objects made in different ways, all with the same keys.
const OBJECTS: &str = r#"
    fn object() {
        let object = #{};

        for n in 0..64 {
            object.insert(`${n}`, n);
        }

        object
    }

    fn order(object) {
        object.keys().collect::<Vec>()
    }

    pub fn one() {
        order(object())
    }

    pub fn several() {
        let assigned = #{};

        for n in 0..64 {
            assigned[`${n}`] = n;
        }

        [
            order(object()),
            order(object()),
            order(assigned),
            order((0..64).iter().map(|n| (`${n}`, n)).collect::<Object>()),
        ]
    }

    pub fn after_empty() {
        for _ in 0..8 {
            let empty = #{};
            empty.get("a");
            empty.remove("a");
            empty.clone();
            empty.clear();
            Object::with_capacity(8);
        }

        one()
    }

    pub fn two() {
        let a = object();
        let b = object();
        (order(a), order(b))
    }

    pub fn two_dropped() {
        let a = order(object());
        let b = order(object());
        (a, b)
    }

    pub fn literals() {
        let orders = [];

        for _ in 0..16 {
            orders.push(order(#{a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8}));
        }

        orders
    }

    pub fn cleared() {
        let object = Object::with_capacity(64);
        let orders = [];

        for _ in 0..2 {
            for n in 0..64 {
                object.insert(`${n}`, n);
            }

            orders.push(order(object));
            object.clear();
        }

        orders
    }

    pub fn check(object) {
        for n in 0..64 {
            if object.get(`${n}`) != Some(n) {
                return false;
            }
        }

        for n in 64..1024 {
            object.insert(`${n}`, n);
        }

        let copy = object.clone();

        for n in 0..1024 {
            if copy.remove(`${n}`) != Some(n) {
                return false;
            }
        }

        object.len() == 1024 && copy.is_empty()
    }
"#;

fn call<T>(vm: &mut Vm, name: &str) -> Result<T>
where
    T: FromValue,
{
    Ok(from_value(vm.call([name], ())?)?)
}

/// The order of the keys in an object, as the host sees it.
fn order(object: &Object) -> Vec<String> {
    object.keys().map(|key| key.as_str().into()).collect()
}

/// Construct an object in the host with the same keys as the ones which are made
/// by [`OBJECTS`].
fn host_object() -> Result<Object> {
    let mut object = Object::new();

    for n in 0..64i64 {
        object.insert_value(alloc::String::try_from(n.to_string())?, n)?;
    }

    Ok(object)
}

fn assert_all_differ<T>(values: &[T])
where
    T: PartialEq + core::fmt::Debug,
{
    for (n, a) in values.iter().enumerate() {
        assert!(!values.iter().skip(n + 1).any(|b| a == b), "{values:?}");
    }
}

/// Printing or serializing an object shows its order, so a seed has to decide
/// that too for what a script does to be reproducible.
#[test]
fn a_seed_decides_the_order_of_objects() -> Result<()> {
    let vm = machine(OBJECTS)?;

    for name in ["several", "literals"] {
        let a: Vec<Vec<String>> = call(&mut another(&vm).with_seed(42), name)?;
        let b: Vec<Vec<String>> = call(&mut another(&vm).with_seed(42), name)?;
        assert_eq!(a, b);
    }

    assert_all_differ(&[
        call::<Vec<String>>(&mut another(&vm).with_seed(1), "one")?,
        call(&mut another(&vm).with_seed(2), "one")?,
        call(&mut another(&vm).without_randomness(), "one")?,
        call(&mut another(&vm), "one")?,
        call(&mut another(&vm), "one")?,
    ]);

    Ok(())
}

/// Like for maps, filling an object by iterating over another takes quadratic
/// time if the two place their keys the same way.
#[test]
fn two_objects_in_one_machine_are_ordered_differently() -> Result<()> {
    let vm = machine(OBJECTS)?;

    for vm in [another(&vm), another(&vm).with_seed(42)] {
        let mut vm = vm;
        assert_all_differ(&call::<Vec<Vec<String>>>(&mut vm, "several")?);

        // There are few enough orders of a small object that two of them can be
        // the same.
        let literals: Vec<Vec<String>> = call(&mut vm, "literals")?;
        assert!(literals.iter().any(|order| *order != literals[0]));
    }

    Ok(())
}

/// When a value is dropped is easily changed by something unrelated, and so is
/// whether an object which is never filled is constructed. If either used up
/// keys, it would change the order of every object after it.
#[test]
fn dropping_and_constructing_empty_objects_uses_no_keys() -> Result<()> {
    let vm = machine(OBJECTS)?;

    let seeded = |name| call::<Vec<String>>(&mut another(&vm).with_seed(42), name);
    assert_eq!(seeded("one")?, seeded("after_empty")?);

    let seeded = |name| call::<(Vec<String>, Vec<String>)>(&mut another(&vm).with_seed(42), name);
    assert_eq!(seeded("two")?, seeded("two_dropped")?);
    Ok(())
}

/// An object which is used over and over does not use up keys every time.
#[test]
fn clearing_an_object_keeps_its_keys() -> Result<()> {
    let orders: Vec<Vec<String>> = call(&mut machine(OBJECTS)?, "cleared")?;
    assert_eq!(orders[0], orders[1]);
    Ok(())
}

/// A host makes objects with no machine running, where there is no state to draw
/// on. They are the ones most likely to hold untrusted keys, so they can not
/// share theirs either, and have to work in any machine they are passed to.
#[cfg(feature = "serde")]
#[test]
fn objects_made_by_the_host_have_keys_of_their_own() -> Result<()> {
    let vm = machine(OBJECTS)?;

    let json = serde_json::to_string(&Value::try_from(host_object()?)?)?;
    let deserialized = || Ok(from_value::<Object>(serde_json::from_str::<Value>(&json)?)?);

    let constant = rune::to_const_value(Value::try_from(host_object()?)?)?;
    let from_constant = || Ok(from_value::<Object>(constant.to_value()?)?);

    let made: [&dyn Fn() -> Result<Object>; 3] = [&host_object, &deserialized, &from_constant];
    let mut orders = Vec::new();

    for make in made {
        for _ in 0..2 {
            let object = make()?;
            orders.push(order(&object));

            let copy = object.try_clone()?;
            assert_eq!(order(&copy), order(&object));

            for object in [object, copy] {
                assert_eq!(object.get_value::<_, i64>("63")?, Some(63));
                let found = another(&vm).with_seed(1).call(["check"], (object,))?;
                assert!(from_value::<bool>(found)?);
            }
        }
    }

    assert_all_differ(&orders);
    Ok(())
}

/// An object which the host fills on behalf of a machine belongs to it, like one
/// which a native function makes.
#[test]
fn an_object_filled_within_a_machine_uses_its_seed() -> Result<()> {
    let vm = machine(OBJECTS)?;

    let a = another(&vm).with_seed(42).with(host_object)?;
    let b = another(&vm).with_seed(42).with(host_object)?;

    assert_eq!(order(&a), order(&b));
    Ok(())
}

/// The entries of an object are placed by the keys it has, so it has to keep
/// those wherever it goes.
#[test]
fn an_object_moved_to_another_machine_finds_its_entries() -> Result<()> {
    let vm = machine(
        r#"
        static OBJECT;

        pub fn set() {
            let object = #{};

            for n in 0..64 {
                object.insert(`${n}`, n);
            }

            OBJECT = object;
            object
        }

        pub fn get() {
            OBJECT
        }
        "#,
    )?;

    let globals = crate::runtime::Globals::new(vm.unit().clone())?;
    let checker = machine(OBJECTS)?;

    let mut a = another(&vm).with_globals(globals.clone()).with_seed(1);
    let returned = a.call(["set"], ())?;
    let mut b = another(&vm).with_globals(globals).with_seed(2);
    let stored = b.call(["get"], ())?;

    let copy = Value::try_from(returned.borrow_ref::<Object>()?.try_clone()?)?;

    for object in [copy, stored] {
        let found = another(&checker).with_seed(3).call(["check"], (object,))?;
        assert!(from_value::<bool>(found)?);
    }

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
