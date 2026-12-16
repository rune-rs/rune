//! The native `fs` module for the [Rune Language].
//!
//! [Rune Language]: https://rune-rs.github.io
//!
//! ## Usage
//!
//! Add the following to your `Cargo.toml`:
//!
//! ```toml
//! rune-modules = { version = "0.15.0", features = ["fs"] }
//! ```
//!
//! Install it into your context:
//!
//! ```rust
//! let mut context = rune::Context::with_default_modules()?;
//! context.install(rune_modules::fs::module(true)?)?;
//! # Ok::<_, rune::support::Error>(())
//! ```
//!
//! Use it in Rune:
//!
//! ```rust,ignore
//! fn main() {
//!     let file = fs::read_to_string("file.txt").await?;
//!     println(`{file}`);
//! }
//! ```

use rune::{ContextError, Module};
use std::io;
use tokio::fs;

/// Asynchronous filesystem operations.
///
/// # Examples
///
/// ```rune,no_run
/// let contents = fs::read_to_string("file.txt").await?;
/// println!("{contents}");
/// ```
#[rune::module(::fs)]
pub fn module(_stdio: bool) -> Result<Module, ContextError> {
    let mut module = Module::from_meta(self::module__meta)?;
    module.function_meta(read_to_string)?;
    Ok(module)
}

/// Read the entire contents of a file into a string.
///
/// # Examples
///
/// ```rune,no_run
/// let contents = fs::read_to_string("file.txt").await?;
/// ```
#[rune::function]
async fn read_to_string(path: String) -> io::Result<String> {
    fs::read_to_string(&path).await
}
