use core::fmt;

use rust_alloc::boxed::Box;

use crate::docstring;

/// Error raised when trying to parse an invalid option.
#[derive(Debug, Clone)]
pub struct ParseOptionError {
    env: Option<&'static str>,
    option: Box<str>,
}

impl fmt::Display for ParseOptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Unsupported compile option `{}`", self.option)?;

        if let Some(env) = self.env {
            write!(f, " (environment `{env}`)")?;
        }

        Ok(())
    }
}

impl core::error::Error for ParseOptionError {}

/// The indentation to use when formatting.
#[derive(Debug, Clone, Copy)]
pub(crate) enum IndentStyle {
    /// Indent using the given number of spaces.
    #[cfg_attr(not(feature = "fmt"), allow(dead_code))]
    Spaces(usize),
    /// Indent using tabs.
    Tabs,
}

/// Options specific to formatting.
#[derive(Debug, Clone)]
pub(crate) struct FmtOptions {
    /// Attempt to format even when faced with syntax errors.
    pub(crate) error_recovery: bool,
    /// Force newline at end of document.
    pub(crate) force_newline: bool,
    /// The indentation to use.
    pub(crate) indent: IndentStyle,
}

impl FmtOptions {
    /// The default format option.
    pub(crate) const DEFAULT: Self = Self {
        error_recovery: false,
        force_newline: true,
        indent: IndentStyle::Spaces(4),
    };

    /// Parse an option with the extra diagnostics metadata.
    ///
    /// The `option` is the full option being parsed, and is used for error
    /// reporting, while `head` and `tail` are the already split option key and
    /// optional value.
    fn parse_option_with(
        &mut self,
        option: &str,
        head: &str,
        tail: Option<&str>,
        env: Option<&'static str>,
    ) -> Result<(), ParseOptionError> {
        match head {
            "error-recovery" => {
                self.error_recovery = tail.is_none_or(|s| s == "true");
            }
            "force-newline" => {
                self.force_newline = tail.is_none_or(|s| s == "true");
            }
            "indent" => {
                self.indent = match tail {
                    Some("tab") => IndentStyle::Tabs,
                    Some(n) => match n.parse() {
                        Ok(n) => IndentStyle::Spaces(n),
                        Err(..) => {
                            return Err(ParseOptionError {
                                env,
                                option: option.into(),
                            });
                        }
                    },
                    None => {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    }
                };
            }
            _ => {
                return Err(ParseOptionError {
                    env,
                    option: option.into(),
                });
            }
        }

        Ok(())
    }
}

impl Default for FmtOptions {
    #[inline]
    fn default() -> Self {
        FmtOptions::DEFAULT
    }
}

/// Documentation for a single compiler option.
#[non_exhaustive]
pub struct OptionMeta {
    /// The key.
    pub key: &'static str,
    /// Whether the option is unstable or not.
    pub unstable: bool,
    /// The documentation for the option.
    pub doc: &'static [&'static str],
    /// The default value for the option.
    pub default: &'static str,
    /// Available options.
    pub options: &'static str,
}

/// Options that can be provided to the compiler.
///
/// See [Build::with_options][crate::Build::with_options].
#[derive(Debug, Clone)]
pub struct Options {
    /// Perform link-time checks.
    pub(crate) link_checks: bool,
    /// Memoize the instance function in a loop.
    pub(crate) memoize_instance_fn: bool,
    /// Include debug information when compiling.
    pub(crate) debug_info: bool,
    /// Support macros.
    pub(crate) macros: bool,
    /// Support bytecode caching.
    pub(crate) bytecode: bool,
    /// Build sources as scripts.
    ///
    /// The function to run will be named 0, which can be constructed with
    /// `Hash::EMPTY`.
    pub(crate) script: bool,
    /// When running tests, include std tests.
    pub(crate) test_std: bool,
    /// Enable lowering optimizations.
    pub(crate) lowering: u8,
    /// Print source tree.
    pub(crate) print_tree: bool,
    /// Maximum depth expansions - macros, template literals and format
    /// specifications - are allowed to nest to.
    ///
    /// An expansion produces a tree of its own, which lowering walks by
    /// recursing since it cannot park a foreign tree in its frames, so this has
    /// to stay well under what the native stack can take. Nesting of around 25
    /// exhausted an 8 MiB stack in an unoptimised build when this was measured.
    pub(crate) max_macro_depth: usize,
    /// Maximum depth of the work stacks used by the compiler.
    ///
    /// The compiler performs its tree walks over explicit heap allocated work
    /// stacks rather than the call stack. This bounds how large those are
    /// allowed to grow, so that pathological input is reported as a diagnostic
    /// instead of exhausting memory.
    pub(crate) max_depth: usize,
    /// Maximum depth of the syntax tree a macro parses its input into.
    ///
    /// The syntax tree parser recurses, and so does everything which walks what
    /// it produced, so this is much smaller than [`Options::max_depth`] and
    /// chains count towards it as well as nesting.
    pub(crate) max_ast_depth: usize,
    /// Maximum nesting of a constant.
    ///
    /// Bounds both constant lowering and conversion into a `ConstValue`.
    /// [`Options::max_depth`] can lower this bound.
    pub(crate) max_const_depth: usize,
    /// Maximum number of nodes a constant value may contain.
    ///
    /// Bounds conversion into a `ConstValue` (and its explicit work stack) so
    /// exponentially shared graphs cannot expand without bound.
    pub(crate) max_const_size: usize,
    /// Maximum number of components an item path may have.
    ///
    /// Every level of lexical nesting - a block, a closure, a nested item -
    /// pushes a component onto the path of the item being built, and allocating
    /// an item hashes and stores its whole path. So a file which nests `n` deep
    /// costs `O(n^2)` in both time and memory even though nothing about it is
    /// otherwise unusual. Bounding the path bounds that.
    pub(crate) max_item_depth: usize,
    /// Maximum number of items built recursively while resolving item
    /// dependencies.
    ///
    /// [`Options::max_depth`] can lower this bound.
    pub(crate) max_item_recursion: usize,
    /// Maximum depth generic arguments are allowed to nest.
    ///
    /// [`Options::max_depth`] can lower this bound.
    pub(crate) max_generics_depth: usize,
    /// Maximum number of imports which may be traversed while resolving a path.
    ///
    /// Imports are followed by recursing, since an import may point at another
    /// import.
    pub(crate) max_import_depth: usize,
    /// The number of instructions a single constant evaluation is allowed to
    /// execute before it is aborted.
    ///
    /// Constants are compiled and run in a virtual machine, so this is what
    /// stops one which does not terminate.
    pub(crate) const_budget: usize,
    /// Rune format options.
    pub(crate) fmt: FmtOptions,
}

impl Options {
    /// The default options.
    pub(crate) const DEFAULT: Options = Options {
        link_checks: true,
        memoize_instance_fn: true,
        debug_info: true,
        macros: true,
        bytecode: false,
        script: false,
        test_std: false,
        lowering: 0,
        print_tree: false,
        max_macro_depth: 16,
        max_depth: 65536,
        max_ast_depth: 64,
        max_const_depth: crate::runtime::ConstLimits::DEFAULT.max_depth,
        max_const_size: crate::runtime::ConstLimits::DEFAULT.max_nodes,
        max_item_depth: 128,
        max_item_recursion: 8,
        max_generics_depth: 32,
        max_import_depth: 128,
        const_budget: 1_000_000,
        fmt: FmtOptions::DEFAULT,
    };

    /// Construct lossy rune options from the `RUNEFLAGS` environment variable.
    pub fn from_default_env() -> Result<Self, ParseOptionError> {
        #[allow(unused_mut)]
        let mut options = Self::DEFAULT;

        #[cfg(feature = "std")]
        {
            /// The environment variable where runeflags are loaded from.
            static ENV: &str = "RUNEFLAGS";

            if let Some(value) = std::env::var_os(ENV) {
                let value = value.to_string_lossy();
                options.parse_option_with(&value, Some(ENV))?;
            }
        }

        Ok(options)
    }

    /// Get a list and documentation for all available compiler options.
    pub fn available() -> &'static [OptionMeta] {
        static BOOL: &str = "true, false";
        static VALUES: &[OptionMeta] = &[
            OptionMeta {
                key: "link-checks",
                unstable: false,
                doc: &docstring! {
                    /// Perform link-time checks to ensure that
                    /// function hashes which are referenced during
                    /// compilation exist.
                },
                default: "true",
                options: BOOL,
            },
            OptionMeta {
                key: "memoize-instance-fn",
                unstable: false,
                doc: &docstring! {
                    /// Memoize the instance function in a loop.
                },
                default: "true",
                options: BOOL,
            },
            OptionMeta {
                key: "debug-info",
                unstable: false,
                doc: &docstring! {
                    /// Include debug information when compiling.
                    ///
                    /// This provides better diagnostics, but also
                    /// increases memory usage.
                },
                default: "true",
                options: BOOL,
            },
            OptionMeta {
                key: "macros",
                unstable: false,
                doc: &docstring! {
                    /// Support macro expansion.
                },
                default: "true",
                options: BOOL,
            },
            OptionMeta {
                key: "bytecode",
                unstable: true,
                doc: &docstring! {
                    /// Make use of bytecode, which might make
                    /// compilation units smaller.
                },
                default: "false",
                options: BOOL,
            },
            OptionMeta {
                key: "function-body",
                unstable: true,
                doc: &docstring! {
                    /// Causes sources to be treated as-if they were
                    /// function bodies, rather than modules.
                },
                default: "false",
                options: BOOL,
            },
            OptionMeta {
                key: "test-std",
                unstable: true,
                doc: &docstring! {
                    /// When running tests, includes tests found in the
                    /// standard library.
                },
                default: "false",
                options: BOOL,
            },
            OptionMeta {
                key: "lowering",
                unstable: true,
                doc: &docstring! {
                    /// Enable lowering optimizations.
                    ///
                    /// Supports a value of 0-1 with increasingly higher
                    /// levels of optimizations applied.
                    ///
                    /// Enabling a higher level results in better code
                    /// generation, but contributes to compilation times.
                },
                default: "0",
                options: "0-1",
            },
            OptionMeta {
                key: "print-tree",
                unstable: false,
                doc: &docstring! {
                    /// Print the parsed source tree when formatting to
                    /// standard output.
                    ///
                    /// Only avialable when the `std` feature is enabled.
                },
                default: "false",
                options: BOOL,
            },
            OptionMeta {
                key: "max-macro-depth",
                unstable: true,
                doc: &docstring! {
                    /// Maximum depth expansions - macros, template
                    /// literals and format specifications - may nest
                    /// to.
                    ///
                    /// An expansion produces a tree of its own, which
                    /// lowering walks by recursing, so this stays well
                    /// under what the native stack can take.
                },
                default: "16",
                options: "<number>",
            },
            OptionMeta {
                key: "max-depth",
                unstable: true,
                doc: &docstring! {
                    /// Maximum depth of the work stacks used by the
                    /// compiler.
                    ///
                    /// The compiler walks trees over explicit heap
                    /// allocated work stacks rather than the call stack,
                    /// both for chained expressions and for lexical
                    /// nesting. This bounds how large those are allowed
                    /// to grow, so pathological input is reported as a
                    /// diagnostic instead of exhausting memory.
                },
                default: "65536",
                options: "<number>",
            },
            OptionMeta {
                key: "max-ast-depth",
                unstable: true,
                doc: &docstring! {
                    /// Maximum depth of the syntax tree a macro parses
                    /// its input into.
                    ///
                    /// Unlike the rest of the compiler, this parser
                    /// recurses, and so does everything which walks
                    /// what it produced. So this is much smaller than
                    /// `max-depth`, and chains count towards it as well
                    /// as nesting.
                },
                default: "64",
                options: "<number>",
            },
            OptionMeta {
                key: "max-item-depth",
                unstable: true,
                doc: &docstring! {
                    /// Maximum number of components an item path may
                    /// have.
                    ///
                    /// Every level of lexical nesting pushes a
                    /// component onto the path of the item being
                    /// built, and allocating an item hashes and stores
                    /// its whole path, so nesting `n` deep costs
                    /// `O(n^2)`. This bounds the path so that a file
                    /// which nests pathologically is reported as a
                    /// diagnostic instead.
                },
                default: "128",
                options: "<number>",
            },
            OptionMeta {
                key: "max-item-recursion",
                unstable: true,
                doc: &docstring! {
                    /// Maximum depth of recursive item builds while
                    /// resolving dependencies. `max-depth` can lower
                    /// this bound.
                },
                default: "8",
                options: "<number>",
            },
            OptionMeta {
                key: "max-generics-depth",
                unstable: true,
                doc: &docstring! {
                    /// Maximum nesting depth of generic arguments.
                    /// `max-depth` can lower this bound.
                },
                default: "32",
                options: "<number>",
            },
            OptionMeta {
                key: "max-const-depth",
                unstable: true,
                doc: &docstring! {
                    /// Maximum nesting of a constant during lowering
                    /// and conversion into a `ConstValue`. `max-depth`
                    /// can lower this bound.
                },
                default: "128",
                options: "<number>",
            },
            OptionMeta {
                key: "max-const-size",
                unstable: true,
                doc: &docstring! {
                    /// Maximum number of nodes a constant value may
                    /// contain.
                },
                default: "65536",
                options: "<number>",
            },
            OptionMeta {
                key: "max-import-depth",
                unstable: true,
                doc: &docstring! {
                    /// Maximum number of imports which may be traversed
                    /// while resolving a path, since an import may
                    /// point at another import.
                },
                default: "128",
                options: "<number>",
            },
            OptionMeta {
                key: "const-budget",
                unstable: true,
                doc: &docstring! {
                    /// The number of instructions a single constant
                    /// evaluation may execute before it is aborted.
                    ///
                    /// Constants are compiled and run in a virtual
                    /// machine, so this is what stops one which does
                    /// not terminate.
                },
                default: "1000000",
                options: "<number>",
            },
            OptionMeta {
                key: "fmt.error-recovery",
                unstable: true,
                doc: &docstring! {
                    /// Perform error recovery when formatting.
                    ///
                    /// This allows code to be formatted even if it
                    /// contains invalid syntax.
                },
                default: "false",
                options: BOOL,
            },
            OptionMeta {
                key: "fmt.force-newline",
                unstable: true,
                doc: &docstring! {
                    /// Force newline at end of document.
                },
                default: "true",
                options: BOOL,
            },
            OptionMeta {
                key: "fmt.indent",
                unstable: true,
                doc: &docstring! {
                    /// Number of spaces to indent with, or `tab` to indent
                    /// using tabs.
                },
                default: "4",
                options: "<number>, tab",
            },
        ];

        VALUES
    }

    /// Parse a compiler option. This is the function which parses the
    /// `<option>[=<value>]` syntax, which is used by among other things the
    /// Rune CLI with the `-O <option>[=<value>]` option.
    ///
    /// It can be used to consistenly parse a collection of options by other
    /// programs as well.
    pub fn parse_option(&mut self, option: &str) -> Result<(), ParseOptionError> {
        self.parse_option_with(option, None)
    }

    fn parse_option_with(
        &mut self,
        option: &str,
        env: Option<&'static str>,
    ) -> Result<(), ParseOptionError> {
        for option in option.split(',') {
            let option = option.trim();

            let (head, tail) = if let Some((head, tail)) = option.trim().split_once('=') {
                (head.trim(), Some(tail.trim()))
            } else {
                (option.trim(), None)
            };

            match head {
                "memoize-instance-fn" => {
                    self.memoize_instance_fn = tail.is_none_or(|s| s == "true");
                }
                "debug-info" => {
                    self.debug_info = tail.is_none_or(|s| s == "true");
                }
                "link-checks" => {
                    self.link_checks = tail.is_none_or(|s| s == "true");
                }
                "macros" => {
                    self.macros = tail.is_none_or(|s| s == "true");
                }
                "bytecode" => {
                    self.bytecode = tail.is_none_or(|s| s == "true");
                }
                "function-body" => {
                    self.script = tail.is_none_or(|s| s == "true");
                }
                "test-std" => {
                    self.test_std = tail.is_none_or(|s| s == "true");
                }
                "lowering" => {
                    self.lowering = match tail {
                        Some("0") | None => 0,
                        Some("1") => 1,
                        _ => {
                            return Err(ParseOptionError {
                                env,
                                option: option.into(),
                            })
                        }
                    };
                }
                "print-tree" if cfg!(feature = "std") => {
                    self.print_tree = tail.is_none_or(|s| s == "true");
                }
                "max-macro-depth" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_macro_depth = number;
                }
                "max-depth" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_depth = number;
                }
                "max-ast-depth" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_ast_depth = number;
                }
                "max-item-depth" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_item_depth = number;
                }
                "max-item-recursion" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_item_recursion = number;
                }
                "max-generics-depth" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_generics_depth = number;
                }
                "max-const-depth" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_const_depth = number;
                }
                "max-const-size" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_const_size = number;
                }
                "max-import-depth" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.max_import_depth = number;
                }
                "const-budget" => {
                    let Some(Ok(number)) = tail.map(str::parse) else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    self.const_budget = number;
                }
                other => {
                    let Some((head, sub)) = other.split_once('.') else {
                        return Err(ParseOptionError {
                            env,
                            option: option.into(),
                        });
                    };

                    let head = head.trim();
                    let sub = sub.trim();

                    match head {
                        "fmt" => {
                            self.fmt.parse_option_with(option, sub, tail, env)?;
                        }
                        _ => {
                            return Err(ParseOptionError {
                                env,
                                option: option.into(),
                            });
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Enable the test configuration flag.
    #[inline]
    pub fn test(&mut self, _enabled: bool) {
        // ignored
    }

    /// Set if debug info is enabled or not. Defaults to `true`.
    #[inline]
    pub fn debug_info(&mut self, enabled: bool) {
        self.debug_info = enabled;
    }

    /// Set if link checks are enabled or not. Defaults to `true`. This will
    /// cause compilation to fail if an instruction references a function which
    /// does not exist.
    #[inline]
    pub fn link_checks(&mut self, enabled: bool) {
        self.link_checks = enabled;
    }

    /// Set if macros are enabled or not. Defaults to `false`.
    #[inline]
    pub fn macros(&mut self, enabled: bool) {
        self.macros = enabled;
    }

    /// Set if bytecode caching is enabled or not. Defaults to `false`.
    #[inline]
    pub fn bytecode(&mut self, enabled: bool) {
        self.bytecode = enabled;
    }

    /// Memoize the instance function in a loop. Defaults to `false`.
    #[inline]
    pub fn memoize_instance_fn(&mut self, enabled: bool) {
        self.memoize_instance_fn = enabled;
    }

    /// Whether to build sources as scripts where the source is executed like a
    /// function body.
    #[inline]
    pub fn script(&mut self, enabled: bool) {
        self.script = enabled;
    }

    /// Set the maximum nesting depth for macro, template literal, and format
    /// specification expansions.
    #[inline]
    pub fn max_macro_depth(&mut self, value: usize) {
        self.max_macro_depth = value;
    }

    /// Set the maximum depth of compiler work stacks.
    #[inline]
    pub fn max_depth(&mut self, value: usize) {
        self.max_depth = value;
    }

    /// Set the maximum syntax tree depth parsed by macros.
    #[inline]
    pub fn max_ast_depth(&mut self, value: usize) {
        self.max_ast_depth = value;
    }

    /// Set the maximum nesting depth of constants.
    #[inline]
    pub fn max_const_depth(&mut self, value: usize) {
        self.max_const_depth = value;
    }

    /// Set the maximum number of nodes a constant value may contain.
    #[inline]
    pub fn max_const_size(&mut self, value: usize) {
        self.max_const_size = value;
    }

    /// Set the maximum number of components an item path may have.
    #[inline]
    pub fn max_item_depth(&mut self, value: usize) {
        self.max_item_depth = value;
    }

    /// Set the maximum depth of recursive item builds while resolving
    /// dependencies.
    #[inline]
    pub fn max_item_recursion(&mut self, value: usize) {
        self.max_item_recursion = value;
    }

    /// Set the maximum nesting depth of generic arguments.
    #[inline]
    pub fn max_generics_depth(&mut self, value: usize) {
        self.max_generics_depth = value;
    }

    /// Set the maximum number of imports followed while resolving a path.
    #[inline]
    pub fn max_import_depth(&mut self, value: usize) {
        self.max_import_depth = value;
    }

    /// Set the instruction budget for a single constant evaluation.
    #[inline]
    pub fn const_budget(&mut self, value: usize) {
        self.const_budget = value;
    }
}

impl Default for Options {
    #[inline]
    fn default() -> Self {
        Options::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::Options;

    #[test]
    fn parse_nested_option_value() {
        let mut options = Options::DEFAULT;
        assert!(options.fmt.force_newline);
        options.parse_option("fmt.force-newline=false").unwrap();
        assert!(!options.fmt.force_newline);
        options.parse_option("fmt.force-newline=true").unwrap();
        assert!(options.fmt.force_newline);
    }

    /// Every value an option says it takes has to be one it takes.
    ///
    /// The values are what `--list-options` prints, so one which is listed and
    /// then rejected sends whoever reads the listing to an error.
    #[test]
    fn every_listed_option_value_parses() {
        for meta in Options::available() {
            let mut values = rust_alloc::vec::Vec::new();

            for value in meta.options.split(',').map(str::trim) {
                match value {
                    // A placeholder for anything of that shape rather than a
                    // value in its own right.
                    "<number>" => values.push(rust_alloc::string::ToString::to_string(&"1")),
                    // An inclusive range of numbers.
                    value if value.contains('-') => {
                        let (start, end) = value.split_once('-').unwrap();
                        let start: u32 = start.parse().expect("range start should be a number");
                        let end: u32 = end.parse().expect("range end should be a number");

                        for n in start..=end {
                            values.push(rust_alloc::format!("{n}"));
                        }
                    }
                    value => values.push(rust_alloc::string::ToString::to_string(&value)),
                }
            }

            // The default is a value like any other.
            values.push(rust_alloc::string::ToString::to_string(&meta.default));

            for value in values {
                let option = rust_alloc::format!("{}={value}", meta.key);
                let mut options = Options::DEFAULT;

                assert!(
                    options.parse_option(&option).is_ok(),
                    "`{option}` is listed for `{}` but is not accepted",
                    meta.key
                );
            }
        }
    }
}
