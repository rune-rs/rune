# Getting Started

By convention, Rune source files use the `.rn` extension. Throughout this book,
we run examples with `rune-cli`, the command-line tool included in the
repository.

Here is `"Hello World"` in Rune:

```rune
{{#include ../../scripts/book/getting_started/hello_world.rn}}
```

Run it from a clone of the Rune repository with:

```text
$> cargo run --bin rune -- run scripts/book/getting_started/hello_world.rn
Hello World
```

Notice that this script runs top-level code directly without a `main` function.
We will look at both standalone scripts and full programs with a `main` function
in the next chapter.

## Inspecting values with `dbg!`

When learning Rune or troubleshooting a script, the `dbg!` macro prints a
readable description of any value you pass to it:

```rune
{{#include ../../scripts/book/getting_started/dbg.rn}}
```

```text
$> cargo run --bin rune -- run scripts/book/getting_started/dbg.rn
[1, 2, 3]
'今'
dynamic function (at: 0x1a)
native function (0x1bd03b8ee40)
dynamic function (at: 0x17)
```

In `rune-cli`, `dbg!`, `print!`, and `println!` write to standard output. When
Rune is embedded inside another application, the host decides which output
functions are installed and where they write — for example, to a log file or an
in-app console instead of stdout.

Now that you can run Rune scripts, let's walk through the core concepts of the
language.
