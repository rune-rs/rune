# Functions

Functions group reusable code under a name. A function takes zero or more
arguments, runs its body, and returns a value, so callers only need to know its
name, inputs, and return value.

## The `fn` keyword

Functions are declared with the `fn` keyword. When running a non-script program
with the Rune CLI, execution starts at `pub fn main()`:

```rune
{{#include ../../scripts/book/functions/main_function.rn}}
```

```text
$> cargo run -- run scripts/book/functions/main_function.rn
Hello World
```

Because Rune is dynamically typed, you do not annotate parameter or return
types. A single function can even return different types on different branches:

```rune
{{#include ../../scripts/book/functions/return_value.rn}}
```

```text
$> cargo run -- run scripts/book/functions/return_value.rn
Hello
1
```

Dynamic return types make short scripts concise, though returning unrelated
types from the same function can make larger programs harder to reason about.

## Calling functions from Rust

Rune functions can be compiled and called directly from Rust:

```rust,noplaypen
{{#include ../../examples/examples/minimal.rs}}
```

```text
$> cargo run --example minimal
output: 43
```
