# Asynchronous programming

Rune has built-in support for Rust-style asynchronous programming (`async`,
`.await`, and `select`). This chapter introduces how async code works in Rune.

## What is asynchronous programming?

Asynchronous code lets a program make progress on multiple waiting tasks
concurrently — for example, sending two HTTP requests at the same time instead
of waiting for the first to finish before starting the second:

```rune
{{#include ../../scripts/book/async/async_http.rn}}
```

```text
$> cargo run -- run scripts/book/async/async_http.rn
200 OK
200 OK
```

In the above code we send two requests *concurrently*. They are both processed
at the same time and we collect the result.

## `select` blocks

A `select` block waits on several *futures* (values representing asynchronous
work that will finish later) at the same time and runs the branch for whichever
completes first.

For example, here is an HTTP request paired with a timeout:

```rune
{{#include ../../scripts/book/async/async_http_timeout.rn}}
```

```text
$> cargo run -- run scripts/book/async/async_http_timeout.rn
200 OK
Request timed out!
```

Notice, though, that this takes three seconds: while each request races its own
timeout concurrently, the `request` function itself runs one request at a time.

To run both requests concurrently, we need `async` functions and `.await`.

## `async` functions

An `async` function behaves like a regular function except that calling it
returns a `Future` instead of running immediately to completion.

To get the result of a `Future`, call `.await` on it. `.await` is only allowed
inside `async` functions, `async` closures, and `async` blocks:

```rune
{{#include ../../scripts/book/async/async_http_concurrent.rn}}
```

```text
$> cargo run -- run scripts/book/async/async_http_concurrent.rn
Result: 200 OK
Request timed out!
```

## `async` closures

Closures can be prefixed with the `async` keyword, meaning calling them will
produce a future.

```rune
{{#include ../../scripts/book/async/async_closure.rn}}
```

```text
$> cargo run -- run scripts/book/async/async_closure.rn
Status: 200 OK
```

## `async` blocks

Blocks can be marked with `async` to produce on-the-fly futures. These blocks
can capture variables the same way as closures do, but take no arguments.

```rune
{{#include ../../scripts/book/async/async_blocks.rn}}
```

```text
$> cargo run -- run scripts/book/async/async_blocks.rn
Status: 200 OK
```
