# Objects

Objects are anonymous key-value maps with string keys, written with `#{ ... }`:

```rune
{{#include ../../scripts/book/objects/objects.rn}}
```

```text
$> cargo run -- run scripts/book/objects/objects.rn
"bar"
42
key did not exist
("first", "bar")
("second", 42)
```

Because an object's keys are decided at runtime, objects work naturally for
unstructured data such as JSON:

```rune
{{#include ../../scripts/book/objects/json.rn}}
```

```text
$> cargo run -- run scripts/book/objects/json.rn
9c4bdaf194410d8b2f5d7f9f52eb3e64709d3414
06419f2580e7a18838f483321055fc06c0d75c4c
cba225dad143779a0a9543cfb05cde9710083af5
15133745237c014ff8bae53d8ff8f3c137c732c7
39ac97ab4ebe26118e807eb91c7656ab95b1fcac
3f6310eeeaca22d0373cc11d8b34d346bd12a364
```

## Using objects from Rust

Objects are represented in Rust by the [`Object`] struct, which maps string keys
to dynamic [`Value`]s:

```rust,noplaypen
{{#include ../../examples/examples/object.rs}}
```

```text
$> cargo run --example object
42
Some("World")
```

[`Object`]: https://docs.rs/rune/latest/rune/runtime/struct.Object.html
[`Value`]: https://docs.rs/rune/latest/rune/runtime/struct.Value.html
