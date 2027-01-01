prelude!();

/// A field declared twice used to panic when the struct was constructed.
#[test]
fn duplicate_struct_field_is_an_error() {
    assert_errors! {
        "struct S { a, a, b } pub fn main() { S { a: 1, b: 2 } }",
        span!(14, 15), ErrorKind::DuplicateFieldName { name } => {
            assert_eq!(name.as_ref(), "a");
        }
    };
}

#[test]
fn duplicate_variant_field_is_an_error() {
    assert_errors! {
        "enum E { V { a, a } }",
        span!(16, 17), ErrorKind::DuplicateFieldName { name } => {
            assert_eq!(name.as_ref(), "a");
        }
    };
}
