# Loops

Loops repeat a block of code until a condition changes or the loop exits early.
Rune supports `while` loops, unconditional `loop` expressions, and `for` loops
(which iterate over collections and are shown in the [Vectors](./vectors.md)
chapter).

## `while` loops and `break`

A `while` loop runs its body as long as its condition evaluates to `true`. Any
loop in Rune can exit early with the `break` keyword, which jumps straight to
the code after the loop:

```rune
{{#include ../../scripts/book/loops/while_loop.rn}}
```

```text
$> cargo run -- run scripts/book/loops/while_loop.rn
The value is 50
```

## `loop` expressions

The `loop` keyword repeats unconditionally until exited with `break` or
`return`:

```rune
{{#include ../../scripts/book/loops/loop_forever.rn}}
```

```text
$> cargo run -- run scripts/book/loops/loop_forever.rn
Hello forever!
Hello forever!
Hello forever!
...
```

> Hint: Press `Ctrl+C` to stop this program.

The example above uses `time::sleep`, an asynchronous function, so it does not
flood the terminal. Asynchronous code is covered in a later chapter.

A `loop` is also an expression: pass a value to `break` to return it from the
loop. Without a value, `break` produces the unit value `()`:

```rune
{{#include ../../scripts/book/loops/loop_break.rn}}
```

```text
$> cargo run -- run scripts/book/loops/loop_break.rn
The final count is: 11
```
