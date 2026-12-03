# Enums

Rune supports *enumerations* (`enum`), which define a type with a fixed set of
*variants*, each optionally carrying its own data.

Enums are useful for modeling a closed set of states or choices, especially when
paired with `match`.

## The `Option` enum

Rune includes Rust's `Option` enum to represent a value that may be present
(`Option::Some`) or absent (`Option::None`):

```rune
{{#include ../../scripts/book/enums/count_numbers.rn}}
```

```text
$> cargo run -- run scripts/book/enums/count_numbers.rn
First count!
Count: 0
Count: 1
Count: 2
Count: 3
Count: 4
Count: 5
Count: 6
Count: 7
Count: 8
Count: 9
Second count!
Count: 0
Count: 1
```

Using `Option` makes optional parameters and fallback defaults explicit. The
[Try operator](./try_operator.md) chapter shows how `?` makes working with
`Option` and `Result` concise.
