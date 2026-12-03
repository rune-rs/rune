# Introduction

Welcome to *The Rune Programming Language*, a guide to writing and embedding
Rune.

Rune is an open-source, embeddable dynamic programming language for Rust. It
lets you add user-editable scripting to a Rust application without recompiling
the host program. Scripts compile to compact bytecode and run on a stack-based
virtual machine inside your application.

Rune uses Rust-like syntax and borrows many of Rust's core concepts — structs,
enums, pattern matching, closures, modules, and `async`/`await` — while leaving
out static type annotations and borrow checking. Because types are checked at
runtime rather than compile time, you trade some of Rust's compile-time
guarantees for fast compilation and *duck typing* (where values are accepted as
long as they support the operations you use on them), often leading to shorter
scripts. [Python], [Rhai], and [Lua] are the main inspirations for this design.

You can try snippets directly in the [online playground], or clone
[the GitHub repository] to run and modify the book's examples locally.

[Python]: https://python.org
[Rhai]: https://github.com/jonathandturner/rhai
[Lua]: http://www.lua.org/
[online playground]: https://rune-rs.github.io/play/
[the GitHub repository]: https://github.com/rune-rs/rune/

Let's start by running your first Rune script.
