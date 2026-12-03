# Variables and memory

Variables in Rune are defined using the `let` keyword. In contrast to Rust, all
variables in Rune are mutable and can be changed at any time.

```rune
{{#include ../../scripts/book/variables/variables.rn}}
```

```text
$> cargo run -- run scripts/book/variables/variables.rn
The value of x is: 5
The value of x is: 6
```

Rune is a memory-safe language. Regardless of what a script does, Rune upholds
the same memory safety guarantees as safe Rust. It achieves this through
*reference counting*: tracking how many variables point to a value and freeing
it when the last reference is gone.

[Unless a value is `Copy`](./primitives.md) (such as a number or boolean), it is
reference counted and has *shared ownership*. Assigning it to another variable
points both variables at *the same instance*, so modifying one is visible
through the other. If you know Rust, you can think of every non-primitive value
as behaving like `Rc<RefCell<T>>`.

> Under the hood, Rune uses its own [`Shared<T>`] container, which is similar to
> `Rc<RefCell<T>>` with extra support for moving values out at runtime.

We can see how this works by sharing and mutating one object across two
variables:

```rune
{{#include ../../scripts/book/variables/shared_ownership.rn}}
```

```text
$> cargo run -- run scripts/book/variables/shared_ownership.rn
1
2
```

This can cause issues if we call an external function which expects to take
ownership of its arguments. We say that functions like these *move* their
argument, and if we try to use a variable which has been moved an error will be
raised in the virtual machine.

> Note: Below we use the `drop` function, which is a built-in function that will
> take its argument and free it.

```rune
{{#include ../../scripts/book/variables/take_argument.rn}}
```

```text
$> cargo run -- run scripts/book/variables/take_argument.rn
field: 1
error: Cannot read, the value has been moved
  ┌─ scripts/book/variables/take_argument.rn:6:27
  │
6 │     println!("field: {}", object.field);
  │                           ^^^^^^^^^^^^ Cannot read, the value has been moved

Backtrace:
scripts/book/variables/take_argument.rn:6:27:
    println!("field: {}", object.field);
```

If you need to, you can test if a variable is still accessible for reading with
`is_readable`, and for writing with `is_writable`. These are both imported in
the prelude. An object which is writable is also *movable*, and can be provided
to functions which need to move the value, like `drop`.

```rune
{{#include ../../scripts/book/variables/is_readable.rn}}
```

```text
$> cargo run -- run scripts/book/variables/is_readable.rn
field: 1
object is no longer readable 😢
```

[`Shared<T>`]: https://docs.rs/rune/latest/rune/runtime/struct.Shared.html
