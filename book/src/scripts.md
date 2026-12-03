# Scripts

The simplest way to use Rune is *script mode*. Instead of defining a `main`
function, a script contains top-level statements or a single expression — such as
`value + 40` — that runs from start to finish.

When embedding Rune in Rust, enable script mode with [`Options::script`] and
declare any top-level arguments the script expects with [`Build::with_args`]:

```rust,noplaypen
{{#include ../../examples/examples/scripts.rs}}
```

Behind the scenes, script mode wraps the top-level code in an unnamed function
identified by `Hash::EMPTY`. The arguments registered with [`Build::with_args`]
become the parameters of that function. They are local to the script body, not
global variables, so other functions defined in the file cannot read them
directly.

[`Options::script`]: https://docs.rs/rune/latest/rune/struct.Options.html#method.script
[`Build::with_args`]: https://docs.rs/rune/latest/rune/struct.Build.html#method.with_args
