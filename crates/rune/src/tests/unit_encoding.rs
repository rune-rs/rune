//! Tests that what a unit is encoded as depends only on what it was compiled
//! from.
//!
//! Hashers are seeded once per process, so two maps built the same way iterate
//! the same way for as long as the process lives. Encoding a unit twice and
//! comparing the two can therefore pass with a hash map in it, which is why the
//! order of each map is looked at as well.

prelude!();

#[cfg(feature = "byte-code")]
use crate::runtime::DebugInfo;
use crate::Unit;

/// The fields are declared out of order, and there are enough of them that a
/// hash map has next to no chance of iterating over them in order.
const SOURCE: &str = r#"
struct Wide { m, c, k, a, p, e, o, b, n, d, l, f, j, g, i, h }

enum Shape {
    Circle { z, y, x, w, v, u, t, s, r, q },
    Empty,
}

const LIMITS = #{ upper: 10, lower: 1, middle: 5 };

fn area(shape) {
    match shape {
        Shape::Circle { z, y, .. } => z * y,
        _ => LIMITS.lower,
    }
}

fn first(wide) { wide.a }
fn second(wide) { wide.b }
fn third(wide) { if wide.c > 1 { first(wide) } else { second(wide) } }

pub fn main(wide) {
    let total = 0;

    for n in 0..LIMITS.upper {
        total += third(wide) + n;
    }

    total += [3, 2, 1].iter().map(|n| n + 1).filter(|n| n > 2).rev().count();
    host::one(total) + host::two(total) + area(Shape::Empty)
}
"#;

/// Enough functions that a hash map would not iterate over them in order.
const DECLARATIONS: &str = r#"
mod host {
    fn one(n);
    fn two(n);
    fn three(n);
    fn four(n);
    fn five(n);
    fn six(n);
    fn seven(n);
    fn eight(n);
}
"#;

#[cfg(all(feature = "serde", feature = "byte-code"))]
const WIDE: &str = r#""fields":{"a":3,"b":7,"c":1,"d":9,"e":5,"f":11,"g":13,"h":15,"i":14,"j":12,"k":2,"l":10,"m":0,"n":8,"o":6,"p":4}"#;

#[cfg(all(feature = "serde", feature = "byte-code"))]
const CIRCLE: &str = r#""fields":{"q":9,"r":8,"s":7,"t":6,"u":5,"v":4,"w":3,"x":2,"y":1,"z":0}"#;

fn compile() -> Result<Unit> {
    let context = Context::with_default_modules()?;
    let mut sources = Sources::new();
    sources.insert(Source::new("main.rn", SOURCE)?)?;
    sources.insert(Source::new("host.d.rn", DECLARATIONS)?)?;

    let mut options = Options::default();
    options.debug_info(true);

    Ok(prepare(&mut sources)
        .with_context(&context)
        .with_options(&options)
        .build()?)
}

/// Without this a cached `.rnc` file differs each time it is written, and can
/// not be compared, or found by its checksum.
#[test]
#[cfg(all(feature = "serde", feature = "byte-code"))]
fn the_same_source_is_encoded_the_same_way() -> Result<()> {
    let first = compile()?;
    let second = compile()?;

    assert_eq!(
        musli::storage::to_vec(&first)?,
        musli::storage::to_vec(&second)?
    );
    assert_eq!(
        serde_json::to_string(&first)?,
        serde_json::to_string(&second)?
    );

    Ok(())
}

/// Without this the fields of a type are encoded in the order of a hash map,
/// which is a different one in each process.
#[test]
#[cfg(all(feature = "serde", feature = "byte-code"))]
fn fields_are_encoded_in_order_of_their_name() -> Result<()> {
    let unit = compile()?;

    let json = serde_json::to_string(&unit)?;
    assert!(json.contains(WIDE), "{json}");
    assert!(json.contains(CIRCLE), "{json}");

    // Each name is followed by its index, so it is enough to look at where the
    // names ended up in the bytes.
    let bytes = musli::storage::to_vec(&unit)?;

    let wide = (b'a'..=b'p').zip([3, 7, 1, 9, 5, 11, 13, 15, 14, 12, 2, 10, 0, 8, 6, 4]);
    let wide = wide
        .flat_map(|(name, index)| [1, name, index])
        .collect::<Vec<u8>>();

    assert!(
        bytes.windows(wide.len()).any(|window| window == wide),
        "{bytes:?}"
    );

    Ok(())
}

/// Without this the maps in the debug information are encoded in an order which
/// is a different one in each process.
#[test]
fn debug_information_is_in_order() -> Result<()> {
    let unit = compile()?;
    let debug = unit.debug_info().context(Message::MissingDebugInfo)?;

    // With fewer entries a hash map could be in order by chance.
    assert!(debug.instructions.len() >= 5);
    assert!(debug.functions.len() >= 5);
    assert!(debug.functions_rev.len() >= 5);
    assert!(debug.hash_to_ident.len() >= 5);
    assert!(debug.declared.len() >= 5);

    assert!(debug.instructions.keys().is_sorted());
    assert!(debug.functions.keys().is_sorted());
    assert!(debug.functions_rev.keys().is_sorted());
    assert!(debug.hash_to_ident.keys().is_sorted());
    assert!(debug.declared.keys().is_sorted());
    Ok(())
}

/// Without this the debug information of a unit read from a `.rnc` file is not
/// what was written to it.
#[test]
#[cfg(feature = "byte-code")]
fn debug_information_survives_being_encoded() -> Result<()> {
    let unit = compile()?;
    let debug = unit.debug_info().context(Message::MissingDebugInfo)?;

    let bytes = musli::storage::to_vec(debug)?;
    let from_bytes = musli::storage::from_slice::<DebugInfo>(&bytes)?;

    assert_eq!(format!("{debug:?}"), format!("{from_bytes:?}"));
    Ok(())
}

/// Without this a `.rnc` file can't be read back if the script formats anything
/// with a specification which leaves out the width or the precision.
#[test]
#[cfg(feature = "byte-code")]
fn a_format_specification_survives_being_encoded() -> Result<()> {
    let context = Context::with_default_modules()?;

    let mut sources = sources! {
        entry => {
            pub fn main() {
                format!("{:?}|{:>5}|{:.2}|{:+08.3}", "a", 1, 1.5, 2.5)
            }
        }
    };

    let unit = prepare(&mut sources).with_context(&context).build()?;
    let bytes = musli::storage::to_vec(&unit)?;
    let unit = Arc::try_new(musli::storage::from_slice::<Unit>(&bytes)?)?;

    let mut vm = Vm::new(Arc::try_new(context.runtime()?)?, unit);
    let output: String = from_value(vm.call(["main"], ())?)?;
    assert_eq!(output, "\"a\"|    1|1.50|+002.500");
    Ok(())
}

/// An ordered map is written as the same thing as a hash map, so using one
/// rather than the other does not change the format of a unit.
#[test]
#[cfg(all(feature = "serde", feature = "byte-code"))]
fn an_ordered_map_is_encoded_like_a_hash_map() -> Result<()> {
    let mut hashed = alloc::HashMap::new();

    for n in 0..100usize {
        hashed.try_insert(n, Hash::new(n as u64))?;
    }

    let bytes = musli::storage::to_vec(&hashed)?;
    let json = serde_json::to_string(&hashed)?;

    let from_bytes = musli::storage::from_slice::<alloc::BTreeMap<usize, Hash>>(&bytes)?;
    let from_json = serde_json::from_str::<alloc::BTreeMap<usize, Hash>>(&json)?;

    assert_eq!(from_bytes, from_json);
    assert_eq!(from_bytes.len(), 100);
    assert!(from_bytes
        .iter()
        .all(|(n, hash)| hashed.get(n) == Some(hash)));

    // With a single entry there is only one order.
    hashed.retain(|n, _| *n == 42);
    let ordered = from_bytes
        .into_iter()
        .filter(|(n, _)| *n == 42)
        .try_collect::<alloc::BTreeMap<_, _>>()?;

    assert_eq!(
        musli::storage::to_vec(&hashed)?,
        musli::storage::to_vec(&ordered)?
    );
    assert_eq!(
        serde_json::to_string(&hashed)?,
        serde_json::to_string(&ordered)?
    );
    Ok(())
}
