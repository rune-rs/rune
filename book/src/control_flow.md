# Control Flow

Control flow expressions decide which branches of code run and when a function
exits. This section covers `return` and `if`.

## `return` expression

The `return` expression exits the current function early and yields a value. If
used without a value, the function returns the *unit* value `()` (an empty value
indicating nothing meaningful is returned).

If the last expression in a function has no trailing semicolon, it is an
*implicit return* and becomes the function's return value automatically:

```rune
{{#include ../../scripts/book/control_flow/numbers_game.rn}}
```

```text
$> cargo run -- run scripts/book/control_flow/numbers_game.rn
less than one
something else
```

## `if` expressions

An `if` expression checks a boolean condition and runs its block when that
condition is `true`:

```rune
{{#include ../../scripts/book/control_flow/conditional.rn}}
```

```text
$> cargo run -- run scripts/book/control_flow/conditional.rn
The number is smaller than 5
```

Optionally, we can add another branch under `else`, which will execute in case
the condition is false.

```rune
{{#include ../../scripts/book/control_flow/conditional_else.rn}}
```

```text
$> cargo run -- run scripts/book/control_flow/conditional_else.rn
the number is smaller than 5
```

We can also add an arbitrary number of `else if` branches, which allow us to
specify many different conditions.

```rune
{{#include ../../scripts/book/control_flow/conditional_else_ifs.rn}}
```

```text
$> cargo run -- run scripts/book/control_flow/conditional_else_ifs.rn
the number is smaller than 5
```

When you have several conditions to check against the same value, a `match`
expression is often clearer than a long chain of `else if` branches. Pattern
matching is covered in detail later in this chapter, but here is a preview:

```rune
{{#include ../../scripts/book/control_flow/first_match.rn}}
```

```text
$> cargo run -- run scripts/book/control_flow/first_match.rn
the number is smaller than 5
```
