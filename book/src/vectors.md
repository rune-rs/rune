# Vectors

A vector is a growable list of values. Because Rune is dynamically typed, a
single vector can hold values of any type:

```rune
{{#include ../../scripts/book/vectors/vectors.rn}}
```

```text
$> cargo run -- run scripts/book/vectors/vectors.rn
Hello
42
Hello
42
```

As you can see, you can iterate over a vector because it implements the iterator
protocol. It is also possible to create and use an iterator manually using
`Vec::iter`, giving you more control over it.

```rune
{{#include ../../scripts/book/vectors/vectors_rev.rn}}
```

```text
$> cargo run -- run scripts/book/vectors/vectors_rev.rn
42
Hello
```

## Using vectors from Rust

Vectors are represented externally as the standard [`Vec`].

```rust
{{#include ../../examples/examples/vector.rs}}
```

```text
$> cargo run --example vector
[10]
```

If you have a vector which has values of non-uniform types, you can use 
[`VecTuple`] to deal with them.

```rust
{{#include ../../examples/examples/vec_tuple.rs}}
```

```text
$> cargo run --example vec_tuple
(2, "Hello World")
```

[`Vec`]: https://doc.rust-lang.org/std/vec/struct.Vec.html
[`VecTuple`]: https://docs.rs/rune/latest/rune/runtime/struct.VecTuple.html
