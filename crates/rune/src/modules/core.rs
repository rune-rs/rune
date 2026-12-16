//! Core types and methods in Rune.

use crate as rune;
use crate::alloc::prelude::*;
use crate::compile;
use crate::macros::{quote, FormatArgs, MacroContext, TokenStream};
use crate::runtime::{Value, VmError};
use crate::{docstring, ContextError, Module};

/// Core types and methods in Rune.
///
/// These are types and methods for which Rune as a language would not work without.
#[rune::module(::std)]
pub fn module() -> Result<Module, ContextError> {
    let mut module = Module::from_meta(self::module__meta)?.with_unique("std");

    module.ty::<bool>()?.docs(docstring! {
        /// The primitive boolean type.
        ///
        /// # Examples
        ///
        /// ```rune
        /// let a = true;
        /// assert!(a is bool);
        /// assert_eq!(!a, false);
        /// ```
    })?;
    module.ty::<char>()?.docs(docstring! {
        /// The primitive character type.
        ///
        /// # Examples
        ///
        /// ```rune
        /// let c = 'a';
        /// assert!(c is char);
        /// assert!(c.is_alphabetic());
        /// ```
    })?;
    module.ty::<u64>()?.docs(docstring! {
        /// The unsigned integer type.
        ///
        /// # Examples
        ///
        /// ```rune
        /// let n = 10u64;
        /// assert!(n is u64);
        /// assert_eq!(n + 5u64, 15u64);
        /// ```
    })?;
    module.ty::<i64>()?.docs(docstring! {
        /// The signed integer type.
        ///
        /// # Examples
        ///
        /// ```rune
        /// let n = -10;
        /// assert!(n is i64);
        /// assert_eq!(n.abs(), 10);
        /// ```
    })?;
    module.ty::<f64>()?.docs(docstring! {
        /// The primitive float type.
        ///
        /// # Examples
        ///
        /// ```rune
        /// let n = 1.5;
        /// assert!(n is f64);
        /// assert_eq!(n * 2.0, 3.0);
        /// ```
    })?;

    module.function_meta(panic)?;
    module.function_meta(is_readable)?;
    module.function_meta(is_writable)?;

    module.macro_meta(stringify_macro)?;
    module.macro_meta(panic_macro)?;
    Ok(module)
}

/// Cause a vm panic with the given `message`.
///
/// A panic in Rune causes the current execution to unwind and terminate. The
/// panic will not be propagated into Rust, but will instead be signatted
/// through a `VmError`.
///
/// If you want to format a message, consider using the [panic!] macro.
///
/// # Examples
///
/// ```rune,should_panic
/// panic("something went wrong");
/// ```
#[rune::function]
fn panic(message: &str) -> Result<(), VmError> {
    Err(VmError::panic(message.try_to_owned()?))
}

/// Test if the given `value` is readable.
///
/// A value is readable if can be acquired for shared access, such as producing
/// an immutable reference.
///
/// A value that is moved is no longer considered readable.
///
/// # Examples
///
/// ```rune
/// let value = Some(42);
/// assert!(is_readable(value));
/// let value2 = value.map(|v| v + 1);
/// drop(value);
/// assert!(!is_readable(value));
/// assert_eq!(value2, Some(43));
/// ```
#[rune::function]
fn is_readable(value: Value) -> bool {
    value.is_readable()
}

/// Test if the given `value` is writable.
///
/// A value is writable if can be acquired for exclusive access, such as
/// producing a mutable reference or taking ownership.
///
/// # Examples
///
/// ```rune
/// let value = Some(42);
/// assert!(is_writable(value));
/// let value2 = value.map(|v| v + 1);
/// drop(value);
/// assert!(!is_writable(value));
/// assert_eq!(value2, Some(43));
/// ```
#[rune::function]
fn is_writable(value: Value) -> bool {
    value.is_writable()
}

/// Stringify the given argument, causing it to expand to its underlying token
/// stream.
///
/// This can be used by macros to convert a stream of tokens into a readable
/// string.
///
/// # Examples
///
/// ```rune
/// let s = stringify!(a + b);
/// assert_eq!(s, "a + b");
/// ```
#[rune::macro_(path = stringify)]
pub(crate) fn stringify_macro(
    cx: &mut MacroContext<'_, '_, '_>,
    stream: &TokenStream,
) -> compile::Result<TokenStream> {
    let lit = cx.stringify(stream)?.try_to_string()?;
    let lit = cx.lit(lit)?;
    Ok(quote!(#lit).into_token_stream(cx)?)
}

/// Cause a vm panic with a formatted message.
///
/// A panic in Rune causes the current execution to unwind and terminate. The
/// panic will not be propagated into Rust, but will instead be signatted
/// through a `VmError`.
///
/// # Examples
///
/// ```rune,should_panic
/// let value = 42;
/// panic!("unexpected value: {value}");
/// ```
#[rune::macro_(path = panic)]
pub(crate) fn panic_macro(
    cx: &mut MacroContext<'_, '_, '_>,
    stream: &TokenStream,
) -> compile::Result<TokenStream> {
    let args = FormatArgs::parse(cx, stream)?;
    let expanded = args.expand(cx)?;
    Ok(quote!(::std::panic(#expanded)).into_token_stream(cx)?)
}
