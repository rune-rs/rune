//! Objects written out in a script share their keys. Nothing may depend on
//! that: they can be changed by anyone who can get to them, and outlive the
//! unit which constructed them.

prelude!();

use crate::alloc;
use crate::runtime::object::MAX_SHARED_KEYS;
use crate::runtime::Object;

const SOURCE: &str = r#"
pub fn make() { #{ b: 2, a: 1, c: "three" } }
pub fn get_a(object) { object.a }
pub fn add_to_a(object) { object.a += 10; object.a = object.a + 1; object.a }
pub fn set_a(object) { object.a = 100; }
pub fn get_d(object) { object.d }
pub fn has_a(object) { object.contains_key("a") }
"#;

fn build(source: &str) -> Vm {
    let context = Context::with_default_modules().expect("Failed to build context");
    let mut sources = crate::tests::sources(source);
    let mut diagnostics = Diagnostics::new();

    crate::tests::vm(&context, &mut sources, &mut diagnostics, false)
        .expect("Source should compile")
}

fn key(key: &str) -> alloc::String {
    alloc::String::try_from(key).expect("Failed to allocate")
}

fn integer(object: &Object, key: &str) -> Option<i64> {
    object.get_value::<_, i64>(key).expect("Wrong type")
}

/// The machine, its unit and its context are all gone by the time the object is
/// used, so it cannot be holding on to anything which they own.
#[test]
fn an_object_outlives_its_unit() {
    let value = {
        let mut vm = build(SOURCE);
        vm.call(["make"], ()).expect("Should not error")
    };

    let mut object = value.downcast::<Object>().expect("Should be an object");
    assert_eq!(integer(&object, "a"), Some(1));
    object.insert_value(key("a"), 5).expect("Failed to insert");
    object.insert_value(key("d"), 4).expect("Failed to insert");
    assert_eq!(integer(&object, "a"), Some(5));
    assert_eq!(integer(&object, "d"), Some(4));
    assert_eq!(object.len(), 4);
}

/// The host adds, replaces and removes keys in between calls to functions which
/// have already remembered where the keys used to be.
#[test]
fn a_host_can_change_an_object_between_calls() {
    let mut vm = build(SOURCE);
    let value = vm.call(["make"], ()).expect("Should not error");
    let mut call = |name: &str| vm.call([name], (value.clone(),));

    let a: i64 = crate::from_value(call("add_to_a").unwrap()).unwrap();
    assert_eq!(a, 12);

    {
        let mut object = value.borrow_mut::<Object>().unwrap();
        *object.get_mut("a").unwrap() = crate::to_value(20i64).unwrap();
    }

    let a: i64 = crate::from_value(call("get_a").unwrap()).unwrap();
    assert_eq!(a, 20);

    value.borrow_mut::<Object>().unwrap().remove("a");
    assert!(call("get_a").is_err());
    let has_a: bool = crate::from_value(call("has_a").unwrap()).unwrap();
    assert!(!has_a);

    {
        let mut object = value.borrow_mut::<Object>().unwrap();
        object.insert_value(key("a"), 30).unwrap();
        object.insert_value(key("d"), 40).unwrap();
    }

    let a: i64 = crate::from_value(call("add_to_a").unwrap()).unwrap();
    assert_eq!(a, 41);
    let d: i64 = crate::from_value(call("get_d").unwrap()).unwrap();
    assert_eq!(d, 40);
}

/// Objects made by the same code share keys, so adding one to the keys rather
/// than to the object would have it turn up in the other.
#[test]
fn changing_one_object_leaves_others_alone() {
    let mut vm = build(SOURCE);
    let one = vm.call(["make"], ()).unwrap();
    let two = vm.call(["make"], ()).unwrap();

    {
        let mut one = one.borrow_mut::<Object>().unwrap();
        one.remove("b");
        one.insert_value(key("d"), 4).unwrap();
    }

    let two = two.borrow_ref::<Object>().unwrap();
    let mut keys = two.keys().map(|k| k.as_str()).collect::<std::vec::Vec<_>>();
    keys.sort();
    assert_eq!(keys, ["a", "b", "c"]);
}

/// A unit remembers positions by its own keys, which says nothing about an
/// object which came from another one.
#[test]
fn an_object_can_be_used_by_another_unit() {
    let object = build("pub fn make() { #{ x: 0, a: 7, z: 0 } }")
        .call(["make"], ())
        .unwrap();

    let mut vm = build(SOURCE);
    let own = vm.call(["make"], ()).unwrap();

    for _ in 0..2 {
        let a: i64 = crate::from_value(vm.call(["get_a"], (own.clone(),)).unwrap()).unwrap();
        assert_eq!(a, 1);
        let a: i64 = crate::from_value(vm.call(["get_a"], (object.clone(),)).unwrap()).unwrap();
        assert_eq!(a, 7);
    }
}

/// A removed key leaves room behind for its value, which must not show.
#[test]
fn a_removed_key_is_gone() {
    let out: (usize, Vec<String>, bool) = rune! {
        let object = #{ c: 3, a: 1, b: 2 };
        object.remove("b");
        let keys = object.keys().collect::<Vec>();
        keys.sort();
        let other = #{ a: 1 };
        other.c = 3;
        (object.len(), keys, object == other)
    };

    assert_eq!(out.0, 2);
    assert_eq!(out.1, ["a", "c"]);
    assert!(out.2);
}

/// Objects with many keys are maps from the start, and have to behave the same.
#[test]
fn an_object_with_many_keys_works_like_any_other() {
    let count = MAX_SHARED_KEYS + 1;
    let fields = (0..count)
        .rev()
        .map(|n| std::format!("k{n}: {n}"))
        .collect::<std::vec::Vec<_>>();

    let source = std::format!(
        "pub fn main() {{ let o = #{{ {} }}; o.k3 += 10; o.k4 = 0; o.new = 1; o }}",
        fields.join(", ")
    );

    let value = build(&source).call(["main"], ()).unwrap();
    let object = value.borrow_ref::<Object>().unwrap();
    assert_eq!(object.len(), count + 1);
    assert_eq!(integer(&object, "k3"), Some(13));
    assert_eq!(integer(&object, "k4"), Some(0));
    assert_eq!(integer(&object, "k16"), Some(16));
    assert_eq!(integer(&object, "new"), Some(1));
}

/// The run loop writes to fields on its own, and must not do so through a
/// reference the host only gave out for reading.
#[test]
fn an_object_lent_by_shared_reference_cannot_be_written_to() {
    let mut vm = build(SOURCE);
    let value = vm.call(["make"], ()).unwrap();
    vm.call(["add_to_a"], (value.clone(),)).unwrap();

    let object = value.downcast::<Object>().unwrap();
    let a: i64 = crate::from_value(vm.call(["get_a"], (&object,)).unwrap()).unwrap();
    assert_eq!(a, 12);
    assert!(vm.call(["add_to_a"], (&object,)).is_err());
    assert!(vm.call(["set_a"], (&object,)).is_err());
    assert_eq!(integer(&object, "a"), Some(12));
}
