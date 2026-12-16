//! Macro support.

pub mod builtin;

use crate as rune;
use crate::{ContextError, Module};

/// Macro support.
///
/// # Examples
///
/// ```rune
/// println!("{}:{}: Something happened", file!(), line!());
/// ```
#[rune::module(::std::macros)]
pub fn module() -> Result<Module, ContextError> {
    Module::from_meta(self::module__meta)
}
