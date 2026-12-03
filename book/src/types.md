# Built-in types

Every type in Rune is identified by its *item* — a module-qualified path such as
`std::f64` or `String`.

You can check a value's type at runtime with the `is` and `is not` operators:

```rune
{{#include ../../scripts/book/types/types.rn}}
```

```text
$> cargo run -- run scripts/book/types/types.rn
```

If the value does not have that type, the check evaluates to `false`:

```rune
{{#include ../../scripts/book/types/bad_type_check.rn}}
```

```text
$> cargo run -- run scripts/book/types/bad_type_check.rn
error: Panicked: assertion failed: vectors should be strings
  ┌─ scripts/book/types/bad_type_check.rn:1:1
  │
1 │ assert!(["hello", "world"] is String, "vectors should be strings");
  │ ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ Panicked: assertion failed: vectors should be strings

Backtrace:
scripts/book/types/bad_type_check.rn:1:1:
assert!(["hello", "world"] is String, "vectors should be strings");
```

This lets Rune scripts inspect types at runtime and branch on them:

```rune
{{#include ../../scripts/book/types/type_check.rn}}
```

```text
$> cargo run -- run scripts/book/types/type_check.rn
n is a String
n is a vector
n is unknown
```

When you have several types or enum variants to handle, a `match` expression is
usually cleaner than a chain of `if` checks:

```rune
{{#include ../../scripts/book/types/type_check_patterns.rn}}
```

```text
$> cargo run -- run scripts/book/types/type_check_patterns.rn
n is a String
n is a vector
n is unknown
```
