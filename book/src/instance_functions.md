# Instance functions

Instance functions are methods associated with a specific type. You call them
with dot syntax, `value.foo()`, where `value` is the *instance* and `foo` is the
*instance function*.

Because Rune is dynamically typed, the compiler does not know the concrete type
of `value` ahead of time. Instead, instance functions are looked up by type at
runtime:

```rune
{{#include ../../scripts/book/instance_functions/missing_instance_fn.rn}}
```

```text
$> cargo run -- run scripts/book/instance_functions/missing_instance_fn.rn
error: Missing instance function `0x8cec23d38bca81a9` for `Foo`
   ┌─ scripts/book/instance_functions/missing_instance_fn.rn:10:1
   │
10 │ foo.bar();
   │ ^^^^^^^^^
   │ │
   │ Missing instance function `0x8cec23d38bca81a9` for `Foo`
   │ This corresponds to the `Foo::bar` instance function

Backtrace:
scripts/book/instance_functions/missing_instance_fn.rn:10:1:
foo.bar();
```

> Note: When debug information is available, the error includes the function's
> name alongside its hash.

The hexadecimal value in the error is a *function hash*. Hashes uniquely
identify types and functions inside the virtual machine and are computed
deterministically from an item's path, so the hash for `Foo::new` is always the
same.

In Rust, you can compute a type hash with `Hash::type_hash`:

```rust,noplaypen
{{#include ../../examples/examples/function_hash.rs}}
```

```text
$> cargo run --example function_hash
0xb5dc92ab43cb37d9
0xb5dc92ab43cb37d9
```

The exact implementation of the hash function is currently not defined, but will
be stabilized and documented in a future release.

## Defining instance functions in Rust

Native instance functions are added to a runtime environment using the
[`Module::associated_function`] function. The type is identified as the first
argument of the instance function, and must be a type registered in the module
using [`Module::ty`].

```rust,noplaypen
{{#include ../../examples/examples/custom_instance_fn.rs}}
```

```text
$> cargo run --example custom_instance_fn
output: 11
```

For more examples on how modules can be used you can have a look at the source
for the [`rune-modules`] crate.

[`Module::associated_function`]: https://docs.rs/rune/latest/rune/struct.Module.html#method.associated_function
[`Module::ty`]: https://docs.rs/rune/latest/rune/struct.Module.html#method.ty
[`rune-modules`]: https://github.com/rune-rs/rune/tree/main/crates/rune-modules
