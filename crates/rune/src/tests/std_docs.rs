prelude!();

use std::collections::BTreeSet;
use std::string::ToString;

/// The standard library is documented from its context metadata, which is
/// what `rune doc` and the language server show. Without this, a type or
/// function added to it without docs would show up there as a bare name, and
/// nothing would say so until someone went looking.
#[test]
fn every_item_a_script_can_name_in_the_standard_library_is_documented() -> Result<()> {
    let context = Context::with_default_modules()?;

    let undocumented = context
        .iter_undocumented()
        .map(|item| item.to_string())
        .collect::<BTreeSet<_>>();

    assert!(
        undocumented.is_empty(),
        "items without documentation:\n{}",
        undocumented.into_iter().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}

#[derive(Any)]
#[rune(item = ::demo)]
struct Thing;

impl Thing {
    fn eq(&self, _: &Thing) -> bool {
        true
    }
}

/// Without this, a walk which saw nothing would pass the test above. It also
/// pins what is left out: a protocol function has no prose of its own, and a
/// deprecated function is on its way out.
#[test]
fn only_items_a_script_names_without_docs_are_reported() -> Result<()> {
    let mut m = Module::with_crate("demo")?;
    m.item_mut().docs(["A module."])?;
    m.ty::<Thing>()?.docs(["A thing."])?;
    m.associated_function(&Protocol::PARTIAL_EQ, Thing::eq)?;
    m.function("bare", || ()).build()?;
    m.function("documented", || ())
        .build()?
        .docs(["Documented."])?;
    m.function("old", || ())
        .build()?
        .deprecated("Use `documented`.")?;

    let mut context = Context::new();
    context.install(m)?;

    let undocumented = context
        .iter_undocumented()
        .map(|item| item.to_string())
        .collect::<Vec<_>>();

    assert_eq!(undocumented, ["::demo::bare"]);
    Ok(())
}
