# Hot reloading

Compiling a [`Unit`] and building a `RuntimeContext` are much more expensive
than calling a compiled function, so you should reuse them between calls and
only recompile when a script's source changes.

A common way to hot-reload scripts from disk is to watch a scripts directory
with the [`notify` crate], which emits events whenever files change. See the
[`hot_reloading` example] and its [`PathReloader`] helper:

```rust
{{#include ../../examples/examples/hot_reloading.rs}}
```

[`notify` crate]: https://docs.rs/notify
[`Unit`]: https://docs.rs/rune/latest/rune/runtime/struct.Unit.html
[`hot_reloading` example]: https://github.com/rune-rs/rune/blob/main/examples/examples/hot_reloading.rs
[`PathReloader`]: https://github.com/rune-rs/rune/blob/main/examples/examples/hot_reloading/path_reloader.rs

