# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog], and this project adheres to
[Semantic Versioning].

[Keep a Changelog]: https://keepachangelog.com/en/1.1.0/
[Semantic Versioning]: https://semver.org/spec/v2.0.0.html

## [Unreleased] - 0.15.0

### Added

#### `Command::status` and `Command::output`

The `process` module has `Command::status`, which runs a command and returns
its exit status, and `Command::output`, which also collects what it wrote to
stdout and stderr.

#### Standard library docs cross-references

The standard library documentation links to the types it mentions (`Option`,
`Result`, `Vec`, `String`, `HashMap`, ...) instead of only naming them.

#### Declarations bundled by cargo crates

The language server runs `cargo metadata` for the cargo project it is opened
in, and compiles the declaration sources each crate names in
`[package.metadata.rune] declarations = ["rune/*.d.rn"]` beside every script it
builds. It does so at startup and when a `Cargo.toml` is saved or changes; a
missing or failing `cargo` is a logged warning.

#### A package's own declaration sources

The `*.d.rn` files of a package are compiled beside its own entry points, not
only beside those of packages depending on it, and one under `src/bin` is no
longer taken for a binary. A language server given no root finds the package of
an open file by the nearest `Rune.toml` above it, rather than the outermost, and
builds it with its declarations instead of replacing the open documents with
what is on disk.

#### Path dependencies in `Rune.toml`

A package may name path dependencies in a `[dependencies]` section of its
`Rune.toml` (`host = { path = "../host" }`). The declaration sources (`*.d.rn`)
of each dependency, and of what it depends on, are compiled beside the package's
entry points by `rune check`, `run`, `test` and `bench` and by the language
server. Any other kind of dependency, a path without a manifest, and dependency
cycles are manifest diagnostics. `Package` has new `dependencies` and
`declarations` fields.

#### Declaration sources (`.d.rn`)

A source whose name ends in `.d.rn` (`Source::is_declaration`) is a declaration
source. It is parsed with the same grammar as any other source but may only hold
declarations: functions without bodies (`fn hello(value: u64) -> u64;`),
structs, enums, inline `mod` blocks, `impl` blocks of signatures, docs and
attributes; `use` is rejected. Unlike an ordinary source it may put types on arguments, return
values and fields. Anything else is reported where it was written, `rune fmt`
lays declarations out, and nothing in a declaration source is compiled into a
unit. A function without a body in an ordinary source is now an error that
says so.

What a declaration source declares is resolved by the compiler the way a
natively installed item is: a script beside it can call its functions
(including those in its `mod` and `impl` blocks) and name its types without
the host being present. A native item of the same name wins over the
declaration. Calling a declared function which the host does not provide at
run time fails at the call with `VmErrorKind::MissingDeclaredFunction`, which
names it, and the unit's `DebugInfo::declared` records which those are.
The variants of a declared enum can be constructed and matched on; constructing
one without the host fails the same way. `rune doc` documents declared items,
`mod` blocks included, with their docs and the types written on them. The
language server answers hover requests (signature and docs of what is under
the cursor), and completion offers declared functions and types and completes a
name typed last on a line, which it previously never did.

#### `rune::highlight`

A public `highlight` function splits source into classified byte spans (keyword,
string, comment, ...) using the lexer in the formatter's mode, so it keeps
whitespace and comments and copes with source that does not compile. It adds
public API (`rune::highlight::{highlight, Class, Token}`), which embedders may
want to be aware of, and `rune-wasm` exports it as `highlight`.

#### `rune::syntax_tree`

A hidden (`#[doc(hidden)]`) `rune::syntax_tree::parse` function parses source
the way the compiler does and returns its syntax tree flattened into nodes with
their depth, kind and span, keeping the tree as far as it got when the source
does not parse. The playground uses it for its "Syntax tree" pane. It adds
public API (`rune::syntax_tree::{parse, Node, SyntaxTree}`), which is not
stable: it exposes the parser's own node kinds, which change with the grammar.

#### `static` items

Scripts can declare `static` items, which are named pieces of mutable state that
live for as long as the program using them rather than for a single call. See
the [Statics] chapter of the book.

```rune
static COUNTER = 0;

fn bump() {
    COUNTER += 1;
    COUNTER
}
```

Where a `const` is inlined at every place it is used, a `static` occupies a
numbered slot which every use reads or writes. Scripts can assign to a static
with `=` and with the compound operators such as `+=`.

An initializer is optional and has to be a constant expression. It is evaluated
lazily, the first time something reads the slot. A static declared without one,
such as `static CONFIG;`, starts out uninitialized, and reading it before
anything has assigned it is a runtime error.

Since a static is not known until runtime it cannot be used where a value is
required at compile time. Referring to one from a `const`, from another static's
initializer, or from a pattern is a compile error.

#### Constants in `impl` blocks

An `impl` block for a type defined in a script can declare constants beside its
functions. They are items under the type, so they are reached as `Foo::X`, or as
`Self::X` inside the impl, and are evaluated at compile time like any other
`const`. Unlike an impl function, an impl constant may be `pub`. See the
[Structs] chapter of the book.

```rune
pub struct Color(r, g, b, a);

impl Color {
    pub const MAX = 255;
    pub const RED = Self(Self::MAX, 0, 0, Self::MAX);
}
```

A constant, in an impl block or at the top level, may be a value of a struct,
tuple struct or enum variant defined in the script, and such a constant can be
used as a pattern. A constant of this kind is stored by type hash and fields,
and is rebuilt out of the unit's type information wherever it is used.

#### Static storage is configured on the virtual machine

The values of statics are not stored in the `Unit`. A unit only records how many
statics there are, which slot each was assigned, and what each initializer is.
The values live in a separate `Globals` storage handed to the machine when it is
constructed:

```rust
let globals = Globals::new(unit.clone())?;
globals.set(["CONFIG"], rune::to_value(config)?)?;

let mut vm = Vm::new(runtime, unit).with_globals(globals.clone());
vm.call(["main"], ())?;

let counter = globals.get(["COUNTER"])?;
```

This means one compiled unit can back any number of independent states, and that
a caller can read and write statics by item without running a script. It also
supports handing scripts access to something the host owns, such as a registry
or a service handle, without threading it through the signature of every
function that needs it. See the `global_registry` example.

Static storage holds `Value`s, so it cannot be shared between threads. Each
thread builds its own `Globals` from the shared `Unit`, and cross-thread state
is handled by the value placed in the slot, for instance a host type whose
interior is an `Arc<Mutex<..>>`. See the `statics_threads` example.

`Build::build_vm` provisions storage automatically, so the shorthand path needs
no extra setup. A `Vm` constructed directly starts without storage, and reading
a static through it reports that none has been configured.

#### Statics can be declared with the build

A static doesn't have to come from the source being compiled. A collection of
`Statics` can be handed to the build, and every static declared in it is added
to the unit as if the source had declared it:

```rust
let mut statics = Statics::new();
statics.insert(["REGISTRY"])?;

let unit = rune::prepare(&mut sources)
    .with_statics(&statics)
    .build()?;
```

This lets a host hand scripts a piece of state it owns without the scripts
having to declare it, in the same way a native module makes a function available
to them. The name is an item, so `["config", "REGISTRY"]` declares the static
inside of the `config` module.

Since there is no source to evaluate, such a static has no initializer. It
starts out uninitialized just like a `static REGISTRY;` in a script does, so the
caller has to assign it before anything reads it. A source which declares an
item of the same name is a compile error. See the `declared_statics` example.

#### Intra-doc links in `rune doc`

A link in documentation, like ``[`Option::map`]`` or `[u64]`, resolves the way
the name would in the module of the documented item: through the items of its
type, the module and the modules above it, the prelude, and the known crates.
`crate::`, `self::`, `super::`, `Self::` and absolute `::std::...` paths work, as
do `[text][path]`, `[text](path)` and `[text]: path` with a path for a
destination. Every kind of item is linkable: types, structs, enums and traits,
variants and associated functions (an anchor on the page of their type),
functions, macros, modules, and constants (the page of what holds them). As in
rustdoc, `x!`, `x()` and prefixes like `struct@` say what kind of item is meant,
and generic parameters like `<T, E>` and a `#fragment` are allowed.

Brackets around text which is not a path, like `[-1, 1]`, are left alone, and a
link which does not resolve is rendered as its text with a warning which names
the link and the item it is in. The summary line of an item now sees the
reference definitions further down its documentation, enums list their
variants, and the documentation of a trait's methods resolves where the trait
is. `rune doc` over the standard library now gives no warnings, down from 1524.

#### Hashing is seeded per virtual machine

The keys behind `Object`, `HashMap`, `HashSet` and `std::ops::hash` belong to the
`Vm` running a script rather than to the process, and are shared with everything
the machine gives rise to: closures, generators, streams, async functions and the
functions a host takes out of it. Every object and map has keys of its own, and
`std::ops::hash` uses none of them, so the hashes a script can see say nothing
about which keys collide in a map.

An `Object` gets its keys when the first entry is inserted into it, and keeps them
from then on. One which a host fills while no machine is running gets random keys
of its own.

By default the keys are random. `Vm::with_seed` makes them reproducible, and
`Vm::without_randomness` uses a fixed seed. Someone who knows the seed can come
up with keys which collide, so only use these with trusted input. Without the
`std` feature there is no randomness to draw on and hashes are predictable, so a
host which has some should pass it to `Vm::with_seed`.

#### New API

- `rune::Statics` and `Build::with_statics`.
- `rune::runtime::Globals` and `rune::runtime::GlobalsError`.
- `Vm::with_globals`, `Vm::globals`, `Vm::globals_mut` and `Vm::is_same_globals`.
- `Vm::with_seed` and `Vm::without_randomness`.
- `VmExecution::unit`.
- `Unit::globals_len` and `Unit::global_slot`.
- `rune::runtime::DebugGlobal`, along with `DebugInfo::globals` and
  `DebugInfo::global`. When debug information is enabled the unit records the
  item path of each static slot, so diagnostics can name the static rather than
  report a slot number.
- `rune::alloc::BTreeMap` implements `Serialize` and `Deserialize` with the
  `serde` feature.

### Changed

- Objects written with up to 16 keys, such as `#{x: 1, y: 2}`, share those keys
  until one is added which was not there. Constructing them and accessing their
  fields is two to three times faster. As long as they share keys they iterate in
  the order of their keys, but the order is still not specified.
- Consuming an `Object` with `into_iter` returns an `alloc::Result` for each entry,
  since a shared key has to be copied. `iter`, `iter_mut`, `keys` and `values` no
  longer return the iterators of a hash map.
- `rune` no longer depends on `anyhow`, and its `anyhow` feature, which was
  enabled by default, is removed. Its errors are built with [`because`] instead.
  This is a breaking change. To adapt:
  - Remove `"anyhow"` from the features you enable on `rune`. If your own code
    uses `anyhow`, depend on it directly. `?` still converts Rune's errors into
    `anyhow::Error`.
  - `rune::support::Error` is now the same type in every build, where it used to
    be `anyhow::Error` with the `std` and `anyhow` features. `{}` prints only what
    was being done, such as `Running` for a `VmError`: print `{:#}` for the whole
    chain of causes, or walk `source()`. Methods of `anyhow::Error` such as
    `downcast_ref` and `chain` are gone.
  - `rune::support::Context` is removed. Import `because::Context` directly;
    `.context("Loading source")` becomes
    `.context(Message::LoadingSource)`, using the new
    `rune::support::Message`.
  - `?` converts only Rune's own errors, `FromUtf8Error`, `std::io::Error`,
    `&'static str` and `String` into `rune::support::Error`, no longer any error
    type, and `From<anyhow::Error>` is removed. Wrap other external errors in
    your own `because` error with a contextual `Message` and a typed `Source`.
    Use `Error::msg` for custom messages.
  - The `::std::error::Error` type which scripts see is `rune::support::Error`,
    so a native function can no longer return an `anyhow::Error` to a script.
    Return a `rune::support::Error`, or an error type of your own which derives
    `Any`.
  - `languageserver::Builder::build` and `LanguageServer::run` return the new
    `rune::languageserver::Error`, and the `find_*` methods of
    `workspace::Manifest` and `workspace::Package` return the new
    `rune::workspace::FindError`. Both are `Send + Sync` errors which convert
    into `rune::support::Error` with `?`.
- `rune doc` lists the methods of a script's types and the variants of its
  enums on their pages. They were missing whenever the documentation had a
  base, which is always the case from the command line.
- `ast::ItemImpl::functions` is replaced by `ast::ItemImpl::items`, a list of
  the new `ast::ImplItem` (a function or a constant) in source order, each with
  the semicolon which followed it. This breaks code which walks the syntax tree
  of an impl block, such as a macro parsing one.
- An expression which a macro evaluates as a constant - the format
  specification of `format!` and `println!`, or one passed to
  `MacroContext::eval` - and which turns out not to be constant is reported as
  having to be a constant expression, against the whole expression, with what
  made it not constant (such as a local variable it names) as a label on the part
  responsible. Only that cause was reported before, so `println!(x + 7)` said
  there was no local `x` even when there was one.
- The minimum supported Rust version (`rust-version`) is raised from 1.95 to
  1.100 for every crate in the workspace, and CI checks it on that toolchain.
- Two instructions were added, `GlobalGet` and `GlobalSet`. These are internal,
  but they show up in disassembly through `--dump-unit --emit-instructions`.
- The serialized representation of `Unit` and `DebugInfo` gained fields for
  static slots. Cached byte code produced by an earlier version will not decode.
- `Options::debug_info` is now read when recording the names of static slots. It
  was previously settable but unused.
- `Function::into_sync` produces a `SyncFunction` which cannot carry static
  storage, since the storage is not thread safe. Reading a static through a
  `SyncFunction` reports that no storage has been configured.
- The `musli` feature of `rune`, `rune-core` and `rune-alloc` is renamed to
  `musli02` and now implements the traits of `musli-core` 0.2 rather than 0.1.
  The version is part of the name so that support for later versions of musli
  can sit beside it. The `byte-code` feature uses musli 0.2 as well.
- The language server answers a formatting request it cannot serve (a document
  which does not parse, or nests deeper than `max-depth`) with an error saying
  where the problem is, rather than with no edits. Formatting a selection keeps
  it at its indentation and leaves the whitespace around it alone, and a
  whole-document edit ends at the end of the document rather than at
  `u32::MAX`.
- The VS Code extension activates on any `.rn` file, not only in a folder with a
  `Rune.toml`, and is the default formatter for Rune.
- The `std` feature of `rune-alloc` seeds its hashers with randomness from the
  operating system, through the `runtime-rng` feature of `ahash`. The seeds were
  constants before, so keys which collide in a script's `HashMap` or `HashSet`
  could be prepared in advance. The iteration order of `rune::alloc::HashMap` and
  `HashSet` was never specified, but now also differs between runs of the same
  program. Builds without `std` are not affected. On
  `wasm32-unknown-unknown` the randomness comes from JavaScript, so a host which
  is not a JavaScript one has to build without `std`.
- The `instructions`, `functions`, `functions_rev`, `hash_to_ident` and
  `declared` fields of `DebugInfo` are `rune::alloc::BTreeMap` rather than
  `HashMap`, and the fields of a type are encoded in order of their name. The
  byte code written for the same source and options is therefore the same from
  one run to the next, with `-O bytecode=true` as well as when a `Unit` is
  serialized by a host. The format itself has not changed.
- The iteration order of `Object` was never specified, but now also differs
  between objects with the same keys and between runs of the same program, and
  with it the order of keys when an object is printed or serialized.
  `Vm::with_seed` makes it reproducible.
- `std::ops::hash` returns different hashes in different virtual machines, also
  within one process. It never promised otherwise, but used to agree.
- `rune::no_std::RawEnv` has grown by a pointer. Hooks which are written in terms
  of the type, such as those of `rune::no_std::static_env!`, only have to be
  rebuilt, but one which assumes its size has to be changed.
- `rune` no longer depends on `once_cell` with its `critical-section` feature, so
  a `no_std` host does not have to provide a critical section for it.
- A struct literal missing several fields reports the first one in declaration
  order, and link errors, completions and the output of `rune ace` are
  consistently ordered.

### Fixed

- An integer between `i64::MAX` and `u64::MAX` is deserialized into a `Value` as
  a `u64`, which includes `json::from_string` and `toml::from_string`. It used to
  become a negative number. Deserializing one which does not fit in a `u64`
  either from a format with 128-bit integers is an error.
- An `i64` and a `u64` can be compared, sorted and used as keys together whatever
  their values are, as in `5 == u64::MAX`. This used to fail when one did not fit
  in the type of the other, and always when sorting and for keys.
- The byte literals `b'\\'` and `b'\''` can be used, like the character
  literals `'\\'` and `'\''`. The lexer skipped the first character of a byte
  literal, so both failed to compile. `b'''` used to be accepted as `b'\''` and
  is now an error.
- `&&` and `||` can be used when the result is ignored, as in `ready && start();`
  or `let _ = a || b;`. This failed to compile with "Expected need to be
  populated".
- `AnyObj::try_borrow_mut` returns `None` for a value which is only available by
  shared reference. It used to give out mutable access to it.
- A script with an object whose keys are not written in alphabetical order, such
  as `#{b: 1, a: 2}`, can be loaded from bytecode. It used to fail with "Static
  object keys must be strictly increasing".
- Cloning a deeply nested `Option`, `Result` or tuple is bounded by the same
  depth limit as comparing and formatting, and fails with an error instead of
  overflowing the stack.
- The cause of a file which cannot be read is reported once. The `source` of
  `FromPathError` returned the I/O or allocation error which its message already
  prints, so `rune check` on a missing file printed it twice. It now returns that
  error's own source; downcasting `source()` no longer yields the I/O error.
- Lines such as `#[test]` and `#[bench]` are kept in documentation examples.
  Every line starting with `#` used to be hidden. Now only `# ` and a lone `#`
  hide a line, as in rustdoc, and `##` stands for a literal `#`.
- `len()` can be called on the iterator returned by the `iter` method of a vector
  or slice, such as `[1, 2, 3].iter().len()`. It used to fail with a missing
  instance function.
- An `ItemBuf` can be deserialized with `serde` from what it serializes to, and
  with it `DebugInfo` and anything else holding one. `Component` is now
  represented like `ComponentRef`, such as `{"Str":"main"}`, instead of being
  tagged with a `type` field, which could be neither written nor read.
- A branch of a `select` may bind a name which its own future uses, as in
  `select { value = f(value) => value }`. The future sees the variable outside
  of the `select`. This failed to compile with a missing variable before.
- A `select` with a `default` branch no longer leaves a scope open. A block
  around one did not end the variables it declared, and an async block or a
  closure around one lost what it captured, both of which failed to compile.
- Ordering, hashing and formatting a value count against a budget. A value
  which holds another value twice at every level could take exponentially long
  to compare with `<` or `cmp`, `sort`, hash with `std::ops::hash` or format
  with `{:?}` without the budget ever running out. They now halt like `==` does.
- `VmExecution::into_owned` continues the execution from where it is. It used to
  start over from the first function in the unit, whichever one was being
  executed.
- A `Vm` has its own context, unit and globals again however an execution which
  borrows it ends. One which failed or was interrupted by the budget inside of a
  function from another unit used to leave the machine with that unit, so that
  every later call looked up its function there. This also means that
  `VmExecution::vm` no longer exposes the other unit in between resumes. Use
  `VmExecution::unit` to get the unit which the instruction pointer refers to.
- A function from another unit which shares its runtime context with the caller
  returns to the caller. The caller used to continue with the instructions of
  the other unit.
- The backtrace of an error which happens in a function from another unit names
  the right lines for its callers. `VmError::stacktrace` has one location for
  each unit, where the callers used to be looked up in the unit of the function
  which failed.
- A unit which formats a value with a specification that leaves out the width or
  the precision, such as `{:?}`, can be decoded from what it is encoded as. The
  `.rnc` file of such a script failed to load, so the script was compiled again
  every time.
- The instructions of a `ByteCodeUnit` can be read back. Each of them was
  reported as being zero bytes long, so a unit using it as its storage executed
  its first instruction forever, and iterating over the instructions never
  ended.
- `rune test` runs the examples in the documentation of constants, both in
  modules and associated with types, which it used to leave out. The `MIN` and
  `MAX` of `u64` documented the bounds of `i64`. A documentation link to a
  constant declared by a script resolves, as one to a native constant does.
- `char::to_digit` with a radix of 0 or 1, and `f64::clamp` with a `min` larger
  than `max` or a limit which is NaN, are errors in the script. They used to
  panic the host.
- Stepping a `start..` range past the largest value of its type is an overflow
  error in the script. It used to panic the host for `char`, and to start over
  from the smallest value for `i64` and `u64` in a release build.

<!--
TODO: The entries above cover statics only. The rest of 0.15.0 is still to be
written up; there are roughly 89 commits since 0.14.0.
-->

[`because`]: https://docs.rs/because
[Statics]: https://rune-rs.github.io/book/statics.html
[Structs]: https://rune-rs.github.io/book/structs.html
