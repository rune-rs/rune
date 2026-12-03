# Streams

Streams are the asynchronous counterpart to [Generators](./generators.md).

They expose the same `next` and `resume` methods, except that each call must be
`.await`ed and the stream body can use asynchronous functions with `.await`:

```rune
{{#include ../../scripts/book/streams/basic_stream.rn}}
```

```text
$> cargo run -- run scripts/book/streams/basic_stream.rn
200 OK
200 OK
```
