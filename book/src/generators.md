# Generators

A generator is a function that can pause its execution with `yield`, keep its
local state, and resume where it left off the next time it is asked for a value.

The most common use for generators is writing an iterator whose state lives in
ordinary local variables. For example, here is a generator that produces
Fibonacci numbers:

```rune
{{#include ../../scripts/book/generators/fib_generator.rn}}
```

```text
$> cargo run -- run scripts/book/generators/fib_generator.rn
0
1
1
2
3
5
8
13
21
34
55
89
144
```

## Advanced generators with `GeneratorState`

Internally, generators support two-way communication. The `next` method hides
some of that detail for simple iteration.

First, `yield` is an expression: the caller can pass a value into `resume`, and
that value becomes the result of `yield` inside the generator:

```rune
{{#include ../../scripts/book/generators/send_values.rn}}
```

```text
$> cargo run -- run scripts/book/generators/send_values.rn
"John"
(1, 2, 3)
```

Why was the first value we sent (`1`) not printed?

Generators do not start running until `resume` is called for the first time.
That initial call runs the code up to the first `yield` (so the argument passed
to it has nowhere to be received). We can see this by printing progress messages:

```rune
{{#include ../../scripts/book/generators/bootup.rn}}
```

```text
$> cargo run -- run scripts/book/generators/bootup.rn
firing off the printer...
waiting for value...
ready to go!
"John"
waiting for value...
(1, 2, 3)
waiting for value...
```

Now we know how to *send* values into a generator. To inspect both yielded
values and the final return value, use `GeneratorState`. This enum has two
variants — `Yielded` and `Complete` — representing every state a generator can
pause in:

```rune
{{#include ../../scripts/book/generators/states.rn}}
```

```text
$> cargo run -- run scripts/book/generators/states.rn
Yielded(1)
"John"
Complete(2)
```

After the first call to resume, we see that the generator produced `Yielded(1)`.
This corresponds to the `yield 1` statement in the generator.

The second value we get is `Complete(2)`.
This corresponds to the *return value* of the generator.

Trying to resume the generator after this will cause the virtual machine to
error.

```rune
{{#include ../../scripts/book/generators/error.rn}}
```

```text
$> cargo run -- run scripts/book/generators/error.rn
Generator { completed: false }
Yielded(1)
Complete("John")
Generator { completed: true }
error: Cannot resume a generator that has completed
   ┌─ scripts/book/generators/error.rn:10:6
   │
10 │ dbg!(printer.resume(()));
   │      ^^^^^^^^^^^^^^^^^^ Cannot resume a generator that has completed

Backtrace:
scripts/book/generators/error.rn:10:6:
dbg!(printer.resume(()));
```
