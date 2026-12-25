# Pattern matching

Pattern matching checks a value's type and structure in one step, and can
*destructure* it — pulling inner fields or elements straight into local
variables.

Here is a `match` expression handling several different types and shapes:

```rune
{{#include ../../scripts/book/pattern_matching/big_match.rn}}
```

```text
$> cargo run -- run scripts/book/pattern_matching/big_match.rn
The number one.
Another number: 2.
A vector starting with one and two, followed by 42.
One, but this time as a string.
Something else. Can I go eat now?
```

We will be covering each of these variants in detail in the coming sections.

## Patterns

The shapes you match against are called *patterns*. Here are the most common
kinds:

* A unit: `()`.
* A boolean: `true` or `false`.
* A byte: `b'a'` or `b'\x10'`.
* A character: `'a'` or `'あ'`.
* An integer: `42`.
* A string: `"Steven Universe"`.
* A vector: `[1, _, ..]`, or the empty vector `[]`. Each element is itself a
  pattern.
* A tuple: `("Steven Universe", _, 42)`. Each element is itself a pattern.
* An object: `#{"name": "Steven Universe", "age": _}`, or the empty object
  `#{}`. Each field value is itself a pattern.

Structs can be matched by prefixing the pattern with the struct's name:
* A unit struct: `Foo`.
* A tuple struct: `Foo(1, _)`.
* A named-field struct: `Foo { bar: 1, .. }`.

Enum variants work the same way:
* A unit variant: `Foo::Variant`.
* A tuple variant: `Foo::Variant(1, _)`.
* A named-field variant: `Foo::Variant { bar: 1, .. }`.

Patterns compose freely — for example, `#{"items": ["Sword", "Bow", "Axe"]}`
matches an object whose `"items"` field is that three-element vector.

Collection and struct patterns can end with `..` (a *rest pattern*) to match
even when additional elements or fields are present:

```rune
{{#include ../../scripts/book/pattern_matching/rest_pattern.rn}}
```

```text
$> cargo run -- run scripts/book/pattern_matching/rest_pattern.rn
```

In vector and tuple patterns, including those of tuple structs, the rest pattern
can also come first or in the middle. `[1, .., 6]` matches any vector which
starts with `1` and ends with `6`. It can only be used once per pattern.

## Binding and ignoring

In a pattern, every value can be replaced with a *binding* or an *ignore
pattern*. The ignore pattern is a single underscore `_`, which informs Rune that
it should ignore that value, causing it to match unconditionally regardless of
what it is.

```rune
{{#include ../../scripts/book/pattern_matching/ignore.rn}}
```

```text
$> cargo run -- run scripts/book/pattern_matching/ignore.rn
Second item in vector is 2.
```

In contrast to ignoring, we can also *bind* the value to a variable that is then
in scope of the match arm. This will also match the value unconditionally, but
give us access to it in the match arm.

```rune
{{#include ../../scripts/book/pattern_matching/bind.rn}}
```

```text
$> cargo run -- run scripts/book/pattern_matching/bind.rn
Second item in vector is 2.
```

Here are some more examples:

* `[_, a, b]` ignores the first element of the vector and binds the second and
  third to `a` and `b`.
* `#{"name": name}` binds the `"name"` field of an object to `name`.

```rune
{{#include ../../scripts/book/pattern_matching/fast_cars.rn}}
```

```text
$> cargo run -- run scripts/book/pattern_matching/fast_cars.rn
Pretty fast!
Can't tell 😞
What, where did you get that?
```

## Or-patterns

A single arm can match any of several alternatives by separating them with `|`.
This is called an *or-pattern*, and it matches if any of its alternatives match.

```rune
{{#include ../../scripts/book/pattern_matching/or_pattern.rn}}
```

```text
$> cargo run -- run scripts/book/pattern_matching/or_pattern.rn
2 is small.
5 is medium.
9 is something else.
```

The alternatives bind no variables, since there would be no single value for the
arm body to read a binding back from.
