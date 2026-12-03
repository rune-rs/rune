# Traits

Traits in Rune define a collection of associated items. Once a type implements a
trait, every associated method that trait defines is available on the type.

Traits let you attach shared behavior — such as iterator combinators — to a
type in one step.

## Limits

Rune does not allow a type to define two associated items with the same name.
Attempting to do so is a build-time error. Unlike Rust, Rune cannot allow two
traits to define overlapping method names on the same type:

```rune
struct Foo {
    /* .. */
}

impl Iterator for Foo {
    fn next(self) {
        /* .. */
    }
}

impl OtherIterator for Foo {
    fn next(self) {
        /* .. */
    }
}

let foo = Foo {
    /* .. */
};

// Which implementation of `next` should we call?
while let Some(value) = foo.next() {

}
```

Because Rune has no static type parameters, it cannot disambiguate between two
overlapping methods by checking which trait is in scope or through a
trait-qualified call.

## Implementation

Under the hood, traits build on *protocols* — internal hooks the virtual machine
uses to call operations on a value. Protocols live in their own namespace and
cannot be invoked directly from script code, so a user cannot accidentally
trigger trait behavior just by choosing a matching method name.

For example, to implement `::std::iter::Iterator`, a type implements the `NEXT`
protocol and registers the trait with `Module::implement_trait`. The trait
handler then generates the standard iterator methods on top of `NEXT`:

```rust
let mut m = Module::with_item(["module"]);
m.ty::<Iter>()?;
m.function_meta(Iter::next__meta)?;
m.function_meta(Iter::size_hint__meta)?;
m.implement_trait::<Iter>(rune::item!(::std::iter::Iterator))?;

#[derive(Any)]
#[rune(item = "module")]
struct Iter {
    /* .. */
}

impl Iter {
    #[rune::function(keep, protocol = NEXT)]
    fn next(&self) -> Option<bool> {
        Some(true)
    }

    #[rune::function(keep, protocol = SIZE_HINT)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (1, None)
    }
}
```

Note that this allows the `Iter` type above to specialize its `SIZE_HINT`
implementation. If the `SIZE_HINT` protocol was not defined, a default
implementation would be provided by the trait.

Because `Iter` implements `::std::iter::Iterator`, it automatically receives the
iterator-associated functions such as `next` and combinators like `filter`:

```rune
let it = /* construct Iter */;

for value in it.filter(|v| v != true) {
    dbg!(value);
}
```

## Defining a trait

Defining a custom trait is a low-level module operation. You register a handler
that populates the trait's methods whenever the trait is implemented on a type.
Here is a simplified sketch of the `Iterator` trait:

```rust
let mut m = Module::with_crate("std", ["iter"]);

let mut t = m.define_trait(["Iterator"])?;

t.handler(|cx| {
    let next = cx.find(&Protocol::NEXT)?;

    let size_hint = cx.find_or_define(&Protocol::SIZE_HINT, |_: Value| (0usize, None::<usize>))?;

    /* more methods */
    Ok(())
})?;
```

Calling `find` requires that `NEXT` is implemented. We can also see that the
implementation for `SIZE_HINT` will fall back to a default implementation if
it's not implemented. The appropriate protocol is also populated if it's
missing. All the relevant associated functions are also provided, such as
`value.next()` and `value.size_hint()`.
