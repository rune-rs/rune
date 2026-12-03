# Macros

Macros are compile-time functions that transform tokens into Rune code, letting
host libraries add custom syntax or boilerplate-reducing helpers.

Rune supports three kinds of macros:
* Function-like macros that expand to items (functions, type declarations, etc.).
* Function-like macros that expand to expressions (statements, blocks, async
  blocks, etc.).
* Attribute macros attached to a function.

Macros are currently defined in Rust native modules so that their code is
already compiled and ready when a Rune script is compiled.

> Script-defined macros (`macro fn`) are tracked in [issue #27].

Because macros live in Rust, they can use Rune's own parser and token utilities
directly.

[issue #27]: https://github.com/rune-rs/rune/issues/27

## Writing a native macro

Below is the `stringy_math!` macro, which expands to an expression.

It uses Rune's [`quote!` macro], inspired by Rust's [`quote` crate]. Unlike
Rust's `quote!`, Rune's version takes a `MacroContext` so it can record source
spans and resolve tokens cleanly:

```rust,noplaypen
{{#include ../../crates/rune/src/tests/macros/stringy_math.rs}}
```

Register a `#[rune::macro_]` function on a [`Module`] with [`Module::macro_meta`]
(or register a plain closure with [`Module::macro_`]):

```rust,noplaypen
pub fn module() -> Result<rune::Module, rune::ContextError> {
    let mut module = rune::Module::new(["test", "macros"]);
    module.macro_meta(stringy_math)?;
    Ok(module)
}
```

With this module installed, we can now take `stringy_math!` for a spin.

```rune
use ::test::macros::stringy_math;

pub fn main() {
    stringy_math!(add 10 sub 2 div 3 mul 100)
}
```

Running this would return `200`.

[`quote!` macro]: https://docs.rs/rune/latest/rune/macro.quote.html
[`quote` crate]: https://docs.rs/quote/1/quote/
[`Module`]: https://docs.rs/rune/latest/rune/module/struct.Module.html
[`Module::macro_`]: https://docs.rs/rune/latest/rune/module/struct.Module.html#method.macro_
[`Module::macro_meta`]: https://docs.rs/rune/latest/rune/module/struct.Module.html#method.macro_meta
