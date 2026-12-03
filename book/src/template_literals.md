# Template literals

Template literals are strings wrapped in backticks, such as `` `Hello ${name}` ``,
that interpolate variables and expressions directly into text.

> Template literals are [borrowed from ECMAScript].

```rune
{{#include ../../scripts/book/template_literals/basic_template.rn}}
```

```text
$> cargo run -- run scripts/book/template_literals/basic_template.rn
"I am 30 years old!"
```

The VM builds template strings directly using each interpolated value's *display
protocol* (a hook that tells the VM how to format a type as text).

[borrowed from ECMAScript]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Template_literals

## The `DISPLAY_FMT` protocol

External Rust types can opt into template string formatting by implementing the
`DISPLAY_FMT` protocol — a method with the signature
`fn(&self, f: &mut Formatter) -> fmt::Result`:

```rust,noplaypen
use rune::{ContextError, Module};
use rune::runtime::{Protocol, Formatter};
use std::fmt::Write as _;
use std::fmt;

#[derive(Debug)]
pub struct StatusCode {
    inner: u32,
}

impl StatusCode {
    #[rune::function(protocol = DISPLAY_FMT)]
    fn display_fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "{}", self.inner)
    }
}

pub fn module() -> Result<Module, ContextError> {
    let mut module = Module::new(["http"]);
    module.function_meta(StatusCode::display_fmt)?;
    Ok(module)
}
```

Types that do not implement `DISPLAY_FMT` produce a runtime error when used in a
template literal:

```rune
{{#include ../../scripts/book/template_literals/not_a_template.rn}}
```

```text
$> cargo run -- run scripts/book/template_literals/not_a_template.rn
error: Missing protocol function `DISPLAY_FMT` for `::std::vec::Vec`
  ┌─ scripts/book/template_literals/not_a_template.rn:1:1
  │  
1 │ ╭ let vec = [1, 2, 3];
2 │ │ dbg!(`${vec}`);
  │ ╰───────────^ Missing protocol function `DISPLAY_FMT` for `::std::vec::Vec`

Backtrace:
```
