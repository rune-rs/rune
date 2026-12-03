# Try operator

The try operator (`?`) unwraps a successful value or returns early from the
enclosing function when a value represents failure or absence:

* On `Option`, `?` returns `None` early, or unwraps `Some(value)` to `value`.
* On `Result`, `?` returns `Err(error)` early, or unwraps `Ok(value)` to
  `value`.

Here is an example using `?` with `Option`:

```rune
{{#include ../../scripts/book/try_operator/basic_try.rn}}
```

```text
$> cargo run -- run scripts/book/try_operator/basic_try.rn
Result: 2, 1
```
