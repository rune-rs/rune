use std::collections::BTreeSet;

/// Every module here is documented from its context metadata, which is what
/// `rune doc` and the language server show. Without this, a type or function
/// added to one without docs would show up there as a bare name, and nothing
/// would say so until someone went looking. The standard library is checked
/// by `rune`'s own tests, so its items are left out here.
#[test]
fn every_item_a_script_can_name_in_the_enabled_modules_is_documented() {
    let context = crate::with_config(true).expect("building the context");

    let undocumented = context
        .iter_undocumented()
        .filter(|item| item.as_crate() != Some("std"))
        .map(|item| item.to_string())
        .collect::<BTreeSet<_>>();

    assert!(
        undocumented.is_empty(),
        "items without documentation:\n{}",
        undocumented.into_iter().collect::<Vec<_>>().join("\n")
    );
}
