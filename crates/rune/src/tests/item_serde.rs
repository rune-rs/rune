prelude!();

use crate::item::{Component, ComponentRef};
use crate::runtime::unit::UnitLimits;
use crate::Unit;

/// An item which cannot be read back makes everything holding one, such as the
/// debug information of a unit, write-only.
#[test]
fn an_item_round_trips_through_serde() -> Result<()> {
    let mut item = ItemBuf::with_crate("native")?;
    item.push("main")?;
    item.push(ComponentRef::Id(7))?;

    let json = serde_json::to_string(&item)?;
    assert_eq!(json, r#"[{"Crate":"native"},{"Str":"main"},{"Id":7}]"#);

    let read = serde_json::from_str::<ItemBuf>(&json)?;
    assert_eq!(read, item);
    Ok(())
}

/// An item is written as references to its components and read back as owned
/// ones, so the two have to agree on how a component looks.
#[test]
fn owned_and_borrowed_components_serialize_alike() -> Result<()> {
    let components = [
        ComponentRef::Crate("native"),
        ComponentRef::Str("main"),
        ComponentRef::Id(7),
    ];

    for borrowed in components {
        let owned = match borrowed {
            ComponentRef::Crate(s) => Component::Crate(s.try_into()?),
            ComponentRef::Str(s) => Component::Str(s.try_into()?),
            ComponentRef::Id(n) => Component::Id(n),
        };

        let expected = serde_json::to_string(&borrowed)?;
        let actual = serde_json::to_string(&owned)?;
        assert_eq!(actual, expected);

        let read = serde_json::from_str::<Component>(&actual)?;
        assert_eq!(read, owned);
    }

    Ok(())
}

/// Debug information holds the paths of functions and statics, which have to
/// survive being cached alongside a unit.
#[test]
fn debug_info_round_trips_through_unit_format() -> Result<()> {
    let context = Context::with_default_modules()?;

    let mut sources = crate::sources! {
        entry => {
            static COUNTER = 0;

            mod inner {
                pub fn call(value) {
                    let closure = |a| a + value;
                    closure(1)
                }
            }

            pub fn main() {
                COUNTER = inner::call(COUNTER);
            }
        }
    };

    let mut options = Options::default();
    options.debug_info(true);

    let unit = prepare(&mut sources)
        .with_context(&context)
        .with_options(&options)
        .build()?;

    let debug_info = unit
        .debug_info()
        .expect("Unit should have debug information");
    assert!(!debug_info.functions.is_empty());
    assert!(!debug_info.globals.is_empty());

    let limits = UnitLimits::default();
    let bytes = unit.encode(&limits)?;
    let decoded = Unit::decode(&bytes, &limits)?;
    let read = decoded
        .debug_info()
        .expect("Decoded unit should have debug information");

    for (hash, signature) in &debug_info.functions {
        let other = read.functions.get(hash).expect("Function should be kept");
        assert_eq!(other.path, signature.path);
    }

    assert_eq!(decoded.encode(&limits)?, bytes);
    Ok(())
}
