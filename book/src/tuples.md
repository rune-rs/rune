# Tuples

Tuples are fixed-size sequences of values. Like vectors, a tuple can hold values
of any type, but its length cannot change after creation:

```rune
{{#include ../../scripts/book/tuples/tuple_masquerade.rn}}
```

```text
$> cargo run -- run scripts/book/tuples/tuple_masquerade.rn
("Now", "You", "See", "Me")
("Now", "You", "Don't", "!")
```

The following is a simple example of a function returning a tuple:

```rune
{{#include ../../scripts/book/tuples/basic_tuples.rn}}
```

```text
$> cargo run -- run scripts/book/tuples/basic_tuples.rn
(1, "test")
```

Tuples can also be pattern matched:

```rune
{{#include ../../scripts/book/tuples/tuple_patterns.rn}}
```

```text
$> cargo run -- run scripts/book/tuples/tuple_patterns.rn
"the first part was a number:"
1
```

## Using tuples from Rust

Tuples are represented externally as [primitive tuple types].

```rust,noplaypen
{{#include ../../examples/examples/tuple.rs}}
```

```text
$> cargo run --example tuple
(2, 4)
```

[primitive tuple types]: https://doc.rust-lang.org/std/primitive.tuple.html
