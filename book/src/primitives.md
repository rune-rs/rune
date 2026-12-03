# Primitives and references

Primitive values are stored directly on the stack. In Rust terminology, these
types are `Copy`: assigning a primitive to another variable creates an
independent copy of the value.

Rune's primitive types are:

* The unit `()`.
* Booleans: `true` and `false`.
* Bytes: `b'\xff'`.
* Characters: `'今'` (4-byte Unicode scalar values).
* Integers: `42` (64-bit signed integers, `i64`).
* Floats: `3.1418` (64-bit floating-point numbers, `f64`).
* Static strings: string literals like `"Hello World"`.
* Type hashes.

Because primitives are `Copy`, changing one variable leaves any copy unchanged:

```rune
{{#include ../../scripts/book/primitives/copy.rn}}
```

```text
$> cargo run -- run scripts/book/primitives/copy.rn
2
1
```

Heap-allocated types — such as mutable `String` values, vectors, objects, and
structs — are stored by reference. Assigning one to another variable copies the
reference, so both variables point to the same underlying data:

```rune
{{#include ../../scripts/book/primitives/primitives.rn}}
```

```text
$> cargo run -- run scripts/book/primitives/primitives.rn
Hello World
Hello World
```
