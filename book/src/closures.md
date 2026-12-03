# Closures

In addition to named functions, Rune supports function pointers and *closures* —
anonymous functions that can capture variables from their surrounding scope.

## Function pointers

Any named function can be passed around as a value by referencing its name
without calling it:

```rune
{{#include ../../scripts/book/closures/function_pointers.rn}}
```

```text
$> cargo run -- run scripts/book/closures/function_pointers.rn
Result: 3
Result: -1
```

## Closures

Closures are anonymous functions that capture variables from the scope where
they are defined, letting you use those variables whenever the closure is called:

```rune
{{#include ../../scripts/book/closures/basic_closure.rn}}
```

```text
$> cargo run -- run scripts/book/closures/basic_closure.rn
Result: 4
Result: 3
```

> Hint: Closures which do not capture their environment are *identical* in
> representation to a function.

## Calling Rune functions from Rust

Rune's virtual machine can also return function pointers and closures to Rust
through the `Function` type, so host code can store and invoke callbacks written
in Rune:

```rust,noplaypen
{{#include ../../examples/examples/rune_function.rs}}
```

```text
$> cargo run --example rune_function
4
8
```

Note that these functions by necessity have to capture their entire context and
can take up quite a bit of space if you keep them around while cycling many
contexts or units.

Values used in a closure can also be moved into it using the `move` keyword,
guaranteeing that no one else can use it afterwards. An attempt to do so will
cause a compile error.

```rune
{{#include ../../scripts/book/closures/closure_move.rn.fail}}
```

```text
$> cargo run -- run scripts/book/closures/closure_move.rn.fail
error: Variable moved
  ┌─ scripts/book/closures/closure_move.rn.fail:8:26
  │
7 │     println!("Result: {}", work(move |a, b| n + a + b));
  │                                 --------------------- Moved here
8 │     assert!(!is_readable(n));
  │                          ^ Variable moved

Error: Failed to build rune sources (see diagnostics for details)
```

> Note: Moving applies to all captured variables, including primitives that
> could otherwise be copied (like integers), because Rune does not know their
> types at compile time. If you still need a copy outside the closure, assign it
> to a separate variable first.
