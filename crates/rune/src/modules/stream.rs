//! Asynchronous streams.

use crate as rune;
use crate::runtime::Stream;
use crate::{ContextError, Module};

/// Asynchronous streams.
///
/// # Examples
///
/// ```rune
/// let f = async |n| {
///     yield n;
/// };
///
/// let stream = f(10);
/// assert_eq!(stream.next().await, Some(10));
/// assert_eq!(stream.next().await, None);
/// ```
#[rune::module(::std::stream)]
pub fn module() -> Result<Module, ContextError> {
    let mut m = Module::from_meta(self::module__meta)?;
    m.ty::<Stream>()?;
    m.function_meta(Stream::next_shared__meta)?;
    m.function_meta(Stream::resume_shared__meta)?;
    m.function_meta(Stream::debug__meta)?;
    m.function_meta(Stream::clone__meta)?;
    m.implement_trait::<Stream>(rune::item!(::std::clone::Clone))?;
    Ok(m)
}
