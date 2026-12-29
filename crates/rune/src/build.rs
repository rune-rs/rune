use core::fmt;
use core::marker::PhantomData;
use core::mem::take;

use crate::alloc::borrow::TryToOwned;
use crate::alloc::{self, String, Vec};
use crate::ast::{Span, Spanned};
#[cfg(feature = "std")]
use crate::compile::FileSourceLoader as DefaultSourceLoader;
#[cfg(not(feature = "std"))]
use crate::compile::NoopSourceLoader as DefaultSourceLoader;
use crate::compile::{
    self, CompileVisitor, Located, MetaError, Options, ParseOptionError, Pool, SourceLoader,
};
use crate::runtime::unit::{DefaultStorage, UnitEncoder};
use crate::runtime::{Globals, Unit};
use crate::sync::Arc;
use crate::{parse, Context, Diagnostics, Item, SourceId, Sources, Statics, Vm};

/// Error raised when we failed to load sources.
///
/// Look at the passed in [Diagnostics] instance for details.
#[derive(Default, Debug)]
#[non_exhaustive]
pub struct BuildError {
    kind: BuildErrorKind,
}

impl From<ParseOptionError> for BuildError {
    #[inline]
    fn from(error: ParseOptionError) -> Self {
        Self {
            kind: BuildErrorKind::ParseOptionError(error),
        }
    }
}

impl From<alloc::Error> for BuildError {
    #[inline]
    fn from(error: alloc::Error) -> Self {
        Self {
            kind: BuildErrorKind::Alloc(error),
        }
    }
}

#[derive(Default, Debug)]
enum BuildErrorKind {
    #[default]
    Default,
    ParseOptionError(ParseOptionError),
    Alloc(alloc::Error),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            BuildErrorKind::Default => write!(
                f,
                "Failed to build rune sources (see diagnostics for details)"
            ),
            BuildErrorKind::ParseOptionError(error) => error.fmt(f),
            BuildErrorKind::Alloc(error) => error.fmt(f),
        }
    }
}

impl core::error::Error for BuildError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match &self.kind {
            BuildErrorKind::Alloc(error) => Some(error),
            _ => None,
        }
    }
}

/// Entry point to building a collection [`Sources`] of Rune into a default
/// executable [`Unit`].
///
/// This returns a [`Build`] instance using a default configuration for a build
/// that can be customized.
///
/// By default, if any error is encountered during compilation the error type
/// [`BuildError`] doesn't provide any diagnostics on what went wrong. To get
/// rich diagnostics you should instead associated a [`Diagnostics`] type
/// through [`Build::with_diagnostics`] and examine it before handling any
/// [`Err`] produced.
///
/// Uses the [`Source::name`] when generating diagnostics to reference the file.
///
/// [`Source::name`]: crate::Source::name
///
/// # Examples
///
/// Note: these must be built with the `emit` feature enabled (default) to give
/// access to `rune::termcolor`.
///
/// ```no_run
/// use rune::termcolor::{ColorChoice, StandardStream};
/// use rune::{Context, Source, Vm};
/// use rune::sync::Arc;
///
/// let context = Context::with_default_modules()?;
/// let runtime = Arc::try_new(context.runtime()?)?;
///
/// let mut sources = rune::Sources::new();
///
/// sources.insert(Source::memory(r#"
/// pub fn main() {
///     println!("Hello World");
/// }
/// "#)?)?;
///
/// let mut diagnostics = rune::Diagnostics::new();
///
/// let result = rune::prepare(&mut sources)
///     .with_context(&context)
///     .with_diagnostics(&mut diagnostics)
///     .build();
///
/// if !diagnostics.is_empty() {
///     let mut writer = StandardStream::stderr(ColorChoice::Always);
///     diagnostics.emit(&mut writer, &sources)?;
/// }
///
/// let unit = result?;
/// let unit = Arc::try_new(unit)?;
/// let vm = Vm::new(runtime, unit);
/// # Ok::<_, rune::support::Error>(())
/// ```
pub fn prepare(sources: &mut Sources) -> Build<'_, DefaultStorage> {
    prepare_with(sources)
}

/// Prepare with a custom unit storage.
pub fn prepare_with<S>(sources: &mut Sources) -> Build<'_, S>
where
    S: UnitEncoder,
{
    Build {
        sources,
        context: None,
        diagnostics: None,
        options: None,
        args: Vec::new(),
        statics: None,
        visitors: Vec::new(),
        source_loader: None,
        const_unit: None,
        _unit_storage: PhantomData,
    }
}

/// A builder for a [Unit].
///
/// See [`rune::prepare`] for more.
///
/// [`rune::prepare`]: prepare
pub struct Build<'a, S> {
    sources: &'a mut Sources,
    context: Option<&'a Context>,
    diagnostics: Option<&'a mut Diagnostics>,
    options: Option<&'a Options>,
    args: Vec<String>,
    statics: Option<&'a Statics>,
    visitors: Vec<&'a mut dyn compile::CompileVisitor>,
    source_loader: Option<&'a mut dyn SourceLoader>,
    const_unit: Option<&'a mut Option<Arc<Unit>>>,
    _unit_storage: PhantomData<S>,
}

/// Wraps a collection of CompileVisitor
struct CompileVisitorGroup<'a> {
    visitors: Vec<&'a mut dyn compile::CompileVisitor>,
}

impl compile::CompileVisitor for CompileVisitorGroup<'_> {
    fn register_meta(&mut self, meta: compile::MetaRef<'_>) -> Result<(), MetaError> {
        for v in self.visitors.iter_mut() {
            v.register_meta(meta)?;
        }

        Ok(())
    }

    fn visit_meta(
        &mut self,
        location: &dyn Located,
        meta: compile::MetaRef<'_>,
    ) -> Result<(), MetaError> {
        for v in self.visitors.iter_mut() {
            v.visit_meta(location, meta)?;
        }

        Ok(())
    }

    fn visit_variable_use(
        &mut self,
        source_id: SourceId,
        var_span: &dyn Spanned,
        span: &dyn Spanned,
    ) -> Result<(), MetaError> {
        for v in self.visitors.iter_mut() {
            v.visit_variable_use(source_id, var_span, span)?;
        }

        Ok(())
    }

    fn visit_mod(&mut self, location: &dyn Located) -> Result<(), MetaError> {
        for v in self.visitors.iter_mut() {
            v.visit_mod(location)?;
        }

        Ok(())
    }

    fn visit_doc_comment(
        &mut self,
        location: &dyn Located,
        item: &Item,
        hash: crate::Hash,
        doc: &str,
    ) -> Result<(), MetaError> {
        for v in self.visitors.iter_mut() {
            v.visit_doc_comment(location, item, hash, doc)?;
        }

        Ok(())
    }

    fn visit_field_doc_comment(
        &mut self,
        location: &dyn Located,
        item: &Item,
        hash: crate::Hash,
        field: &str,
        doc: &str,
    ) -> Result<(), MetaError> {
        for v in self.visitors.iter_mut() {
            v.visit_field_doc_comment(location, item, hash, field, doc)?;
        }

        Ok(())
    }
}

impl<'a, S> Build<'a, S> {
    /// Modify the current [`Build`] to use the given [`Context`] while
    /// building.
    ///
    /// If unspecified the empty context constructed with [`Context::new`] will
    /// be used. Since this counts as building without a context,
    /// [`Vm::without_runtime`] can be used when running the produced [`Unit`].
    #[inline]
    pub fn with_context(mut self, context: &'a Context) -> Self {
        self.context = Some(context);
        self
    }

    /// Modify the current [Build] to use the given [Diagnostics] collection.
    #[inline]
    pub fn with_diagnostics(mut self, diagnostics: &'a mut Diagnostics) -> Self {
        self.diagnostics = Some(diagnostics);
        self
    }

    /// Modify the current [Build] to use the given [Options].
    #[inline]
    pub fn with_options(mut self, options: &'a Options) -> Self {
        self.options = Some(options);
        self
    }

    /// Associate an implicit argument with the build.
    ///
    /// When the produced unit is executed as a script, this argument will be
    /// part of the top-level function that is being defined.
    ///
    /// This requires [`Options::script`] to be set. See the [`scripts`
    /// example].
    ///
    /// [`scripts` example]: https://github.com/rune-rs/rune/blob/main/examples/examples/scripts.rs
    ///
    /// # Examples
    ///
    /// ```
    /// use rune::{Source, Sources, Options};
    ///
    /// let mut sources = Sources::new();
    /// sources.insert(Source::memory("(a + b * 2) / c")?)?;
    ///
    /// let mut options = Options::from_default_env()?;
    /// options.script(true);
    ///
    /// let result = rune::prepare(&mut sources)
    ///     .with_args(["a", "b"])?
    ///     .with_arg("c")?
    ///     .with_options(&options)
    ///     .build()?;
    /// # Ok::<(), rune::support::Error>(())
    /// ```
    pub fn with_arg(mut self, arg: impl AsRef<str>) -> alloc::Result<Self> {
        self.args.try_push(arg.as_ref().try_to_owned()?)?;
        Ok(self)
    }

    /// Associate a collection of implicit arguments with the build.
    ///
    /// When the produced unit is executed as a script, this argument will be
    /// part of the top-level function that is being defined.
    ///
    /// This requires [`Options::script`] to be set. See the [`scripts`
    /// example].
    ///
    /// [`scripts` example]: https://github.com/rune-rs/rune/blob/main/examples/examples/scripts.rs
    ///
    /// # Examples
    ///
    /// ```
    /// use rune::{Source, Sources, Options};
    ///
    /// let mut sources = Sources::new();
    /// sources.insert(Source::memory("(a + b * 2) / c")?)?;
    ///
    /// let mut options = Options::from_default_env()?;
    /// options.script(true);
    ///
    /// let result = rune::prepare(&mut sources)
    ///     .with_args(["a", "b"])?
    ///     .with_arg("c")?
    ///     .with_options(&options)
    ///     .build()?;
    /// # Ok::<(), rune::support::Error>(())
    /// ```
    pub fn with_args(mut self, args: impl IntoIterator<Item: AsRef<str>>) -> alloc::Result<Self> {
        for arg in args {
            self.args.try_push(arg.as_ref().try_to_owned()?)?;
        }

        Ok(self)
    }

    /// Declare a collection of [`Statics`] with the build.
    ///
    /// Every static declared this way is added to the unit as if the source had
    /// declared it, which lets a script use a static the host owns without
    /// declaring it itself. Such a static has no initializer, so the caller has
    /// to assign it through [`Globals::set`] before anything reads it.
    ///
    /// [`Globals::set`]: crate::runtime::Globals::set
    ///
    /// # Examples
    ///
    /// ```
    /// use rune::{Source, Sources, Statics};
    /// use rune::runtime::Globals;
    /// use rune::sync::Arc;
    ///
    /// let mut sources = Sources::new();
    /// sources.insert(Source::memory("pub fn main() { LIMIT }")?)?;
    ///
    /// let mut statics = Statics::new();
    /// statics.insert(["LIMIT"])?;
    ///
    /// let unit = rune::prepare(&mut sources)
    ///     .with_statics(&statics)
    ///     .build()?;
    ///
    /// let globals = Globals::new(Arc::try_new(unit)?)?;
    /// globals.set(["LIMIT"], rune::to_value(42i64)?)?;
    /// # Ok::<(), rune::support::Error>(())
    /// ```
    #[inline]
    pub fn with_statics(mut self, statics: &'a Statics) -> Self {
        self.statics = Some(statics);
        self
    }

    /// Modify the current [Build] to configure the given [CompileVisitor].
    ///
    /// A compile visitor allows for custom collecting of compile-time metadata.
    /// Like if you want to collect every function that is discovered in the
    /// project.
    #[inline]
    pub fn with_visitor(mut self, visitor: &'a mut dyn CompileVisitor) -> alloc::Result<Self> {
        self.visitors.try_push(visitor)?;
        Ok(self)
    }

    /// Modify the current [Build] to configure the given [SourceLoader].
    ///
    /// Source loaders are used to determine how sources are loaded externally
    /// from the current file (as is neede when a module is imported).
    #[inline]
    pub fn with_source_loader(mut self, source_loader: &'a mut dyn SourceLoader) -> Self {
        self.source_loader = Some(source_loader);
        self
    }

    /// Capture the compiled constant-evaluation [`Unit`], if any constants are
    /// present.
    ///
    /// When set and [`Options::debug_info`] is enabled, debug information is
    /// recorded on the constant unit as well.
    #[inline]
    pub fn with_const_unit(mut self, const_unit: &'a mut Option<Arc<Unit>>) -> Self {
        self.const_unit = Some(const_unit);
        self
    }

    /// Build a [`Unit`] with the current configuration.
    ///
    /// See [`rune::prepare`] for more.
    ///
    /// [`rune::prepare`]: prepare
    pub fn build(self) -> Result<Unit<S>, BuildError>
    where
        S: Default + UnitEncoder,
    {
        let (unit, ()) = self.build_inner(|_| ())?;
        Ok(unit)
    }

    #[inline]
    fn build_inner<O>(
        mut self,
        extra: impl FnOnce(&Context) -> O,
    ) -> Result<(Unit<S>, O), BuildError>
    where
        S: Default + UnitEncoder,
    {
        let default_context;

        let context = match self.context.take() {
            Some(context) => context,
            None => {
                default_context = Context::new();
                &default_context
            }
        };

        let mut unit = compile::UnitBuilder::default();

        let prelude = if context.has_default_modules() {
            compile::Prelude::with_default_prelude()?
        } else {
            compile::Prelude::default()
        };

        let mut default_diagnostics;

        let diagnostics = match self.diagnostics {
            Some(diagnostics) => diagnostics,
            None => {
                default_diagnostics = Diagnostics::new();
                &mut default_diagnostics
            }
        };

        let default_options;

        let options = match self.options {
            Some(options) => options,
            None => {
                default_options = Options::from_default_env()?;
                &default_options
            }
        };

        let mut default_visitors;
        let visitors = match self.visitors.is_empty() {
            true => {
                default_visitors = CompileVisitorGroup {
                    visitors: Vec::new(),
                };
                &mut default_visitors
            }
            false => {
                let v = take(&mut self.visitors);
                default_visitors = CompileVisitorGroup { visitors: v };

                &mut default_visitors
            }
        };

        let mut default_source_loader;

        let source_loader = match self.source_loader.take() {
            Some(source_loader) => source_loader,
            None => {
                default_source_loader = DefaultSourceLoader::default();
                &mut default_source_loader
            }
        };

        if !self.args.is_empty() {
            if let Some(options) = &mut self.options {
                if !options.script {
                    diagnostics.internal(
                        SourceId::empty(),
                        "cannot set script arguments without enabling script mode",
                    )?;

                    return Err(BuildError::default());
                }
            }

            for arg in &self.args {
                if !parse::is_ident(arg) {
                    diagnostics.internal(
                        SourceId::empty(),
                        format!("script argument '{arg}' is not a valid identifier"),
                    )?;
                }
            }
        }

        let default_statics;

        let statics = match self.statics.take() {
            Some(statics) => statics,
            None => {
                default_statics = Statics::new();
                &default_statics
            }
        };

        for s in statics.iter() {
            let item = s.item();

            if item.is_empty() {
                diagnostics.internal(SourceId::empty(), "static must be declared with a name")?;
                continue;
            }

            for c in item.iter() {
                if !c.as_str().is_some_and(parse::is_ident) {
                    diagnostics.internal(
                        SourceId::empty(),
                        format!("static '{item}' is not a valid item"),
                    )?;
                    break;
                }
            }
        }

        if diagnostics.has_error() {
            return Err(BuildError::default());
        }

        let mut pool = Pool::new()?;
        let mut unit_storage = S::default();

        compile::compile(
            &mut unit,
            &prelude,
            self.sources,
            &mut pool,
            context,
            visitors,
            diagnostics,
            source_loader,
            options,
            &self.args,
            statics,
            &mut unit_storage,
            self.const_unit.take(),
        )?;

        if diagnostics.has_error() {
            return Err(BuildError::default());
        }

        if options.link_checks {
            unit.link(context, diagnostics)?;
        }

        if diagnostics.has_error() {
            return Err(BuildError::default());
        }

        match unit.build(Span::empty(), unit_storage) {
            Ok(unit) => Ok((unit, extra(context))),
            Err(error) => {
                diagnostics.error(SourceId::empty(), error)?;
                Err(BuildError::default())
            }
        }
    }
}

impl<'a> Build<'a, DefaultStorage> {
    /// Convenience method to build a [`Vm`] directly from the current build
    /// using default storage.
    ///
    /// The virtual machine is configured with freshly allocated [`Globals`]
    /// storage for any static items the unit declares. Use [`Vm::globals`] to
    /// access it.
    pub fn build_vm(self) -> Result<Vm, BuildError> {
        let (unit, runtime) = self.build_inner(|context| context.runtime())?;
        let runtime = runtime?;
        let runtime = Arc::try_new(runtime)?;
        let unit = Arc::try_new(unit)?;
        let globals = Globals::new(unit.clone())?;
        Ok(Vm::new(runtime, unit).with_globals(globals))
    }
}
