//! Hashing types.

use crate as rune;
use crate::runtime::Hasher;
use crate::{ContextError, Module};

/// Hashing types.
///
/// # Examples
///
/// ```rune
/// use std::ops::hash;
///
/// assert_eq!(hash("Hello"), hash("Hello"));
/// ```
#[rune::module(::std::hash)]
pub fn module() -> Result<Module, ContextError> {
    #[allow(unused_mut)]
    let mut module = Module::from_meta(self::module__meta)?;
    module.ty::<Hasher>()?;
    Ok(module)
}
