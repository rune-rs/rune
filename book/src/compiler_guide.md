# Compiler guide

This guide gives an overview of Rune's compiler architecture for contributors
and readers curious about how scripts become VM instructions.

> Note: Compiler internals evolve over time, so check the linked source files
> for the latest structure.

Compiling a Rune program involves the following stages:

* Queue the initial source files added through [`Sources::insert`].
* **Indexing and macro expansion**, which processes tasks in the [`Worker`]
  queue until it is empty, including loading source files into the [`AST`],
  indexing their items, and expanding deferred wildcard imports (which must
  happen after indexing because macros can expand into imports).
* **Compilation**, which processes a queue of items to be compiled and assembled
  into VM instructions.

## Indexing

Indexing walks the [`AST`] with the [`Indexer`] and constructs [components] of
an item path for each definition:
* Named functions add their identifier (for example, `fn foo` adds `foo`).
* Closures, blocks, and nested items add an anonymous id component such as `$0`,
  numbered per enclosing scope. These are anonymous and cannot be named directly
  from Rune code.

## Compilation

The compilation stage processes the [`AST`] of each queued function and emits a
sequence of VM instructions through the [assembler].

During compilation, the [`Query`] system looks up metadata for referenced items,
and any local item queried for is automatically queued to be built.

Consider the following unit:

```rune
{{#include ../../scripts/book/compiler_guide/dead_code.rn}}
```

Let's dump all dynamic functions in it:

```text
$> cargo run -- run scripts/book/compiler_guide/dead_code.rn --dump-functions --warnings
# dynamic functions
0x0 = {root}()
0x481411c4bd0a5f6 = foo()
---
== 2 (59.8µs)
```

As you can see, the code for `main::$0::bar` was *never generated*. This is
because it's a local function that is never called. And therefore never queried
for. So it's never queued to be built in the compilation stage.

## State during compilation

Each item in the AST is relatively isolated while they are being compiled. This
is one of the benefits of compiling for a stack-based virtual machine - the
compilation stage is relatively simple and *most* reasoning about what
instructions to emit can be made locally.

> Note that this quickly changes if you want to perform most forms of
> optimizations. But it's definitely true for naive (and therefore fast!) code
> generation.

While compiling, the [`Compiler`] tracks the following state:

* The current source file and ID, along with storage for macro-generated
  identifiers and literals. Values are resolved from the AST through [`Resolve`]
  (for example, the [`Resolve` implementation of `LitStr`]).
* Local variables through [`Scopes`]. Each block introduces a new scope, and
  each named variable maps to a slot relative to the current [call
  frame](./call_frames.md).
* Enclosing loops through [`Loops`], a stack tracking each active loop's exit
  label and the locals to clean up on [`break`].

Once a closure is queried for, it is queued to be built by the query system. The
closure body is compiled into the unit under its own item path (such as
`main::$0::$0`), and evaluating the closure expression loads a handle to that
function.

We can see this call by dumping all the dynamic functions in the following
script:

```rune
{{#include ../../scripts/book/compiler_guide/closures.rn}}
```

```text
$> cargo run -- run scripts/book/compiler_guide/closures.rn --emit-instructions --dump-functions
# instructions
fn main() (0x1c69d5964e831fc1):
  0000 = load-fn hash=0xbef6d5f6276cd45e // closure `3`
  0001 = copy offset=0 // var `callable`
  0002 = call-fn args=0
  0003 = pop
  0004 = pop
  0005 = return-unit

fn main::$0::$0() (0xbef6d5f6276cd45e):
  0006 = push value=42
  0007 = return address=top, clean=0
# dynamic functions
0xbef6d5f6276cd45e = main::$0::$0()
0x1c69d5964e831fc1 = main()
```

A function pointer is pushed onto the stack with `load-fn`, copied, and called
with zero arguments.

[assembler]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/compile/v2/assemble.rs
[`AST`]: https://github.com/rune-rs/rune/tree/main/crates/rune/src/ast
[`break`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/compile/v2/breaks.rs
[`Compiler`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/compile/v2/mod.rs
[`Indexer`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/indexing/indexer.rs
[`Loops`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/compile/v2/breaks.rs
[`Query`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/query/query.rs
[`Resolve` implementation of `LitStr`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/ast/lit_str.rs
[`Resolve`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/parse/resolve.rs
[`Scopes`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/compile/v2/scopes.rs
[`Sources::insert`]: https://docs.rs/rune/latest/rune/struct.Sources.html#method.insert
[`Worker`]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/worker/mod.rs
[components]: https://github.com/rune-rs/rune/blob/main/crates/rune/src/item.rs
