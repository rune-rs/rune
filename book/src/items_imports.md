# Items and imports

Every function, type, constant, and module in Rune has a unique path called an
*item*. Rune checks at compile time that every item your script refers to
actually exists.

Here are two examples of items from the standard library:

* `std::result::Result` (a type)
* `std::iter::once` (a function)

Both live inside modules under `std`. Common items like `Result` are part of the
*prelude* — the set of items automatically brought into scope for every script —
so you can use them without importing them. Other items, like `once`, must be
imported first with a `use` statement:

```rune
{{#include ../../scripts/book/items_imports/example_import.rn}}
```

```text
$> cargo run -- run scripts/book/items_imports/example_import.rn
Some(0)
None
```

Trying to use an item which doesn't exist results in a compile error:

```rune
{{#include ../../scripts/book/items_imports/missing_item.rn.fail}}
```

```text
$> cargo run -- run scripts/book/items_imports/missing_item.rn.fail
error: Missing item Foo::new
  ┌─ scripts/book/items_imports/missing_item.rn.fail:2:15
  │
2 │     let foo = Foo::new();
  │               ^^^^^^^^ Missing item Foo::new

Error: Failed to build rune sources (see diagnostics for details)
```

Every item used in a Rune program must be known at compile time. This is one of
the compile-time guarantees every Rune script must satisfy, and a key difference
from dynamic languages like Lua or Python where missing names only fail at
runtime.

## Modules

You can organize Rune code into modules using the `mod` keyword. A module can be
defined inline inside the current file, or loaded from a separate file matching
the module's name.

The following is an example of an *inline* module:

```rune
{{#include ../../scripts/book/items_imports/inline_modules.rn}}
```

```text
$> cargo run -- run scripts/book/items_imports/inline_modules.rn
3
```

And this is the equivalent modules loaded from the filesystem. These are three
separate files:

```rune
{{#include ../../scripts/book/items_imports/modules.rn}}
```

```rune
// file: ./foo/mod.rn
{{#include ../../scripts/book/items_imports/foo/mod.rn}}
```

```rune
// file: ./bar.rn
{{#include ../../scripts/book/items_imports/bar.rn}}
```

```text
$> cargo run -- run scripts/book/items_imports/modules.rn
3
```

## Disambiguating imports

Normally you refer to an item through its local name, such as `foo::number`
above. When you need to refer to a module outside the current one, or when two
names could be ambiguous, Rune supports the same path keywords as Rust:
* `self` — resolves items starting from the *current* module.
* `crate` — resolves items starting from the root of the current project.
* `super` — resolves items starting from the *parent* of the current module.

```rune
{{#include ../../scripts/book/items_imports/item_keywords.rn}}
```

```text
$> cargo run -- run scripts/book/items_imports/item_keywords.rn
7
```

## Visibility

Every item you refer to must be *visible* from where you use it. Rune's
visibility rules work as follows:

* An item can have inherited (empty) or a specified visibility like `pub` or
  `pub(crate)`.
* For an item to be visible, all of its parent items have to be visible.
* Items with inherited visibility are equivalent to `pub(self)`, making the item
  only visible in the module in which they are defined.

The available visibility modifiers are:
* `pub` - the item is visible from anywhere.
* `pub(crate)` - the item is visible in the same crate.
* `pub(super)` - the item is visible in the parent item only.
* `pub(self)` - the item is only visible to other items in the same module.
* `pub(in path)` - the item is only visible in the specified path. This is *not
  supported yet*.

> Note that Rune doesn't have support for crates yet, meaning `pub(crate)` and
> `pub` are currently effectively equivalent.
