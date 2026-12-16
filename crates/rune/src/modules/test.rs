//! Testing and benchmarking.

use crate as rune;
use crate::alloc::{self, try_format, Vec};
use crate::compile;
use crate::macros::{quote, FormatArgs, MacroContext, TokenStream};
use crate::runtime::Function;
use crate::{docstring, Any, ContextError, Module};

/// Testing and benchmarking.
///
/// # Examples
///
/// ```rune
/// let value = 42;
///
/// assert!(value > 0);
/// assert_eq!(value, 42);
/// assert_ne!(value, 10);
/// ```
#[rune::module(::std::test)]
pub fn module() -> Result<Module, ContextError> {
    let mut m = Module::from_meta(self::module__meta)?.with_unique("std::test");

    m.macro_meta(assert)?;
    m.macro_meta(assert_eq)?;
    m.macro_meta(assert_ne)?;

    m.ty::<Bencher>()?.docs(docstring! {
        /// A type to perform benchmarks.
        ///
        /// This is the type of the argument to any function which is annotated with `#[bench]`
        ///
        /// # Examples
        ///
        /// ```rune,no_run
        /// mod benches {
        ///     #[bench]
        ///     fn addition(b) {
        ///         b.iter(|| 1 + 2);
        ///     }
        /// }
        /// ```
    })?;

    m.function_meta(Bencher::iter)?;
    Ok(m)
}

/// A helper type to capture benchmarks.
#[derive(Default, Any)]
#[rune(module = crate, item = ::std::test)]
pub struct Bencher {
    fns: Vec<Function>,
}

impl Bencher {
    /// Coerce bencher into its underlying functions.
    pub fn into_functions(self) -> Vec<Function> {
        self.fns
    }

    /// Run a benchmark using the given closure.
    ///
    /// # Examples
    ///
    /// ```rune,no_run
    /// mod benches {
    ///     #[bench]
    ///     fn addition(b) {
    ///         let values = [1, 2, 3];
    ///         b.iter(|| values.iter().sum::<i64>());
    ///     }
    /// }
    /// ```
    #[rune::function]
    fn iter(&mut self, f: Function) -> alloc::Result<()> {
        self.fns.try_push(f)
    }
}

/// Assert that the expression provided as an argument is true, or cause a vm
/// panic.
///
/// The second argument can optionally be used to format a panic message.
///
/// This is useful when writing test cases.
///
/// # Examples
///
/// ```rune
/// let value = 42;
///
/// assert!(value == 42, "Value was not what was expected, instead it was {}", value);
/// ```
#[rune::macro_]
pub(crate) fn assert(
    cx: &mut MacroContext<'_, '_, '_>,
    stream: &TokenStream,
) -> compile::Result<TokenStream> {
    use crate as rune;

    let mut it = cx.exprs(stream)?.into_iter().peekable();

    let Some(expr) = it.next() else {
        return Err(compile::Error::msg(
            cx.input_span(),
            "expected an expression to assert",
        ));
    };

    let message = if it.peek().is_some() {
        Some(FormatArgs::from_exprs(cx, it)?)
    } else {
        None
    };

    let output = if let Some(message) = &message {
        let expanded = message.expand(cx)?;

        quote!(if !(#expr) {
            ::std::panic("assertion failed: " + (#expanded));
        })
    } else {
        let message = try_format!("assertion failed: {}", cx.stringify(&expr)?);
        let message = cx.lit(&message)?;

        quote!(if !(#expr) {
            ::std::panic(#message);
        })
    };

    Ok(output.into_token_stream(cx)?)
}

/// Assert that the two arguments provided are equal, or cause a vm panic.
///
/// The third argument can optionally be used to format a panic message.
///
/// # Examples
///
/// ```rune
/// let value = 42;
///
/// assert_eq!(value, 42, "Value was not 42, instead it was {}", value);
/// ```
#[rune::macro_]
pub(crate) fn assert_eq(
    cx: &mut MacroContext<'_, '_, '_>,
    stream: &TokenStream,
) -> compile::Result<TokenStream> {
    use crate as rune;

    let mut it = cx.exprs(stream)?.into_iter().peekable();

    let (Some(left), Some(right)) = (it.next(), it.next()) else {
        return Err(compile::Error::msg(
            cx.input_span(),
            "expected two expressions to compare",
        ));
    };

    let message = if it.peek().is_some() {
        Some(FormatArgs::from_exprs(cx, it)?)
    } else {
        None
    };

    let output = if let Some(message) = &message {
        let message = message.expand(cx)?;

        quote! {{
            let left = #left;
            let right = #right;

            if !(left == right) {
                let message = #message;
                message += ::std::fmt::format!("\nleft: {:?}", left);
                message += ::std::fmt::format!("\nright: {:?}", right);
                ::std::panic("assertion failed (left == right): " + message);
            }
        }}
    } else {
        let message = cx.lit("assertion failed (left == right):")?;

        quote! {{
            let left = #left;
            let right = #right;

            if !(left == right) {
                let message = ::std::string::String::from(#message);
                message += ::std::fmt::format!("\nleft: {:?}", left);
                message += ::std::fmt::format!("\nright: {:?}", right);
                ::std::panic(message);
            }
        }}
    };

    Ok(output.into_token_stream(cx)?)
}

/// Assert that the two arguments provided are not equal, or cause a vm panic.
///
/// The third argument can optionally be used to format a panic message.
///
/// # Examples
///
/// ```rune
/// let value = 42;
///
/// assert_ne!(value, 10, "Value was 10");
/// ```
#[rune::macro_]
pub(crate) fn assert_ne(
    cx: &mut MacroContext<'_, '_, '_>,
    stream: &TokenStream,
) -> compile::Result<TokenStream> {
    use crate as rune;

    let mut it = cx.exprs(stream)?.into_iter().peekable();

    let (Some(left), Some(right)) = (it.next(), it.next()) else {
        return Err(compile::Error::msg(
            cx.input_span(),
            "expected two expressions to compare",
        ));
    };

    let message = if it.peek().is_some() {
        Some(FormatArgs::from_exprs(cx, it)?)
    } else {
        None
    };

    let output = if let Some(message) = &message {
        let message = message.expand(cx)?;

        quote! {{
            let left = #left;
            let right = #right;

            if !(left != right) {
                let message = #message;
                message += ::std::fmt::format!("\nleft: {:?}", left);
                message += ::std::fmt::format!("\nright: {:?}", right);
                ::std::panic("assertion failed (left != right): " + message);
            }
        }}
    } else {
        let message = cx.lit("assertion failed (left != right):")?;

        quote! {{
            let left = #left;
            let right = #right;

            if !(left != right) {
                let message = ::std::string::String::from(#message);
                message += ::std::fmt::format!("\nleft: {:?}", left);
                message += ::std::fmt::format!("\nright: {:?}", right);
                ::std::panic(message);
            }
        }}
    };

    Ok(output.into_token_stream(cx)?)
}
