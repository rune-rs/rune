//! This module is primarily provided to support test cases and examples. It is
//! not intended for end-users and might change at any time.

use core::fmt;

use rust_alloc::boxed::Box;

use crate::alloc;
use crate::build;
use crate::compile;
use crate::runtime;

/// Type alias for results which use [`Error`] by default.
pub type Result<T, E = Error> = core::result::Result<T, E>;

/// An error raised while setting up, compiling or running Rune.
///
/// The errors Rune produces convert into it with `?`. Use [`because::Context`]
/// with a [`Message`] to say what was being done, and `{:#}` to format the
/// whole chain of causes.
///
/// # Examples
///
/// ```
/// use because::Context as _;
/// use rune::support::{Error, Message};
/// use rune::Source;
///
/// let source = Source::memory("pub fn main() { 42 }").context(Message::LoadingSource)?;
/// assert_eq!(source.name(), "<memory>");
///
/// let error = Error::msg("Something went wrong");
/// assert_eq!(error.to_string(), "Something went wrong");
/// # Ok::<_, Error>(())
/// ```
#[derive(because::Error)]
pub struct Error {
    message: Message,
    source: Option<Box<Source>>,
}

impl Error {
    /// Create an error with a printable message and no cause.
    pub fn msg<M>(message: M) -> Self
    where
        M: fmt::Display,
    {
        match alloc::fmt::try_format(format_args!("{message}")) {
            Ok(string) => Self::from(Message::Owned(string)),
            Err(error) => Self::from(error),
        }
    }
}

/// What was being done when an [`Error`] happened, to attach with
/// [`because::Context`].
#[derive(because::Message)]
pub enum Message {
    /// Loading source.
    #[message("Loading source")]
    LoadingSource,
    /// Missing source.
    #[message("Missing source")]
    MissingSource,
    /// Allocating pool.
    #[message("Allocating pool")]
    AllocatingPool,
    /// Inserting root module.
    #[message("Inserting root module")]
    InsertingRootModule,
    /// Looking up root item.
    #[message("Looking up root item")]
    LookingUpRootItem,
    /// Constructing items.
    #[message("Constructing items")]
    ConstructingItems,
    /// Building indexer scopes.
    #[message("Building indexer scopes")]
    BuildingIndexerScopes,
    /// Converting to integer.
    #[message("Converting to integer")]
    ConvertingToInteger,
    #[cfg(test)]
    /// Decoding output as UTF-8.
    #[message("Decoding output as UTF-8")]
    DecodingOutputUtf8,
    #[cfg(test)]
    /// Missing debug info.
    #[message("missing debug info")]
    MissingDebugInfo,
    #[cfg(test)]
    /// Missing constant.
    #[message("missing constant")]
    MissingConstant,
    #[cfg(test)]
    /// Debug info.
    #[message("debug info")]
    DebugInfo,
    #[cfg(test)]
    /// Building capture module.
    #[message("building capture module")]
    BuildingCaptureModule,
    #[cfg(test)]
    /// Building context.
    #[message("building context")]
    BuildingContext,
    #[cfg(test)]
    /// Installing module.
    #[message("installing module")]
    InstallingModule,
    #[cfg(test)]
    /// Building source.
    #[message("building source")]
    BuildingSource,
    #[cfg(test)]
    /// Inserting source.
    #[message("inserting source")]
    InsertingSource,
    #[cfg(test)]
    /// A global was expected to be initialized.
    #[message("{0} to be initialized")]
    GlobalToBeInitialized(&'static str),
    #[cfg(test)]
    /// Looking up a global.
    #[message("{0}")]
    Global(&'static str),
    #[cfg(test)]
    /// Looking up the slot for a global.
    #[message("slot for {0}")]
    GlobalSlot(&'static str),
    #[cfg(test)]
    /// Looking up debug information for a global.
    #[message("debug info for {0}")]
    GlobalDebugInfo(&'static str),
    #[cfg(test)]
    /// Calling a function for a generic type.
    #[message("{0}: {1}: Working call")]
    WorkingCall(&'static str, &'static str),
    #[cfg(test)]
    /// Converting the output of a function for a generic type.
    #[message("{0}: {1}: Output value")]
    OutputValue(&'static str, &'static str),
    /// A custom message.
    #[message("{0}")]
    Static(&'static str),
    /// A custom message.
    #[message("{0}")]
    Owned(alloc::String),
    /// Allocating memory.
    #[message("Allocating memory")]
    Allocating,
    /// Setting up the context.
    #[message("Setting up the context")]
    SettingUpContext,
    /// Compiling.
    #[message("Compiling")]
    Compiling,
    /// Building.
    #[message("Building")]
    Building,
    /// Parsing options.
    #[message("Parsing options")]
    ParsingOptions,
    /// Running.
    #[message("Running")]
    Running,
    /// Accessing a value.
    #[message("Accessing a value")]
    AccessingValue,
    /// Accessing globals.
    #[message("Accessing globals")]
    AccessingGlobals,
    /// Decoding UTF-8.
    #[message("Decoding UTF-8")]
    DecodingUtf8,
    #[cfg(feature = "std")]
    /// Performing I/O.
    #[message("Performing I/O")]
    PerformingIo,
    #[cfg(feature = "workspace")]
    /// Finding entry points.
    #[message("Finding entry points")]
    FindingEntryPoints,
    #[cfg(feature = "languageserver")]
    /// Running the language server.
    #[message("Running the language server")]
    LanguageServer,
    #[cfg(feature = "emit")]
    /// Emitting diagnostics.
    #[message("Emitting diagnostics")]
    EmittingDiagnostics,
    #[cfg(test)]
    /// Running test.
    #[message("Running test")]
    RunningTest,
    #[cfg(test)]
    /// Serializing.
    #[message("Serializing")]
    Serializing,
}

#[derive(Debug, because::Source)]
enum Source {
    Error(Error),
    Alloc(alloc::Error),
    Context(compile::ContextError),
    Compile(compile::Error),
    Build(build::BuildError),
    ParseOption(compile::ParseOptionError),
    Vm(runtime::VmError),
    Runtime(runtime::RuntimeError),
    Access(runtime::AccessError),
    AnyObj(runtime::AnyObjError),
    Globals(runtime::GlobalsError),
    FromUtf8(rust_alloc::string::FromUtf8Error),
    AllocFromUtf8(alloc::string::FromUtf8Error),
    #[cfg(feature = "std")]
    Io(std::io::Error),
    #[cfg(feature = "workspace")]
    Find(crate::workspace::FindError),
    #[cfg(feature = "languageserver")]
    LanguageServer(crate::languageserver::Error),
    #[cfg(feature = "emit")]
    Emit(crate::diagnostics::EmitError),
    #[cfg(test)]
    Test(crate::tests::TestError),
    #[cfg(test)]
    AnySequenceTake(runtime::AnySequenceTakeError),
    #[cfg(test)]
    SerdeJson(serde_json::Error),
    #[cfg(all(test, feature = "byte-code"))]
    MusliStorage(musli::storage::Error),
}

macro_rules! from {
    ($($(#[$meta:meta])* $ty:ty => $variant:ident, $message:ident;)*) => {
        $(
            $(#[$meta])*
            impl From<$ty> for Error {
                #[inline]
                fn from(error: $ty) -> Self {
                    Self {
                        message: Message::$message,
                        source: Some(Box::new(Source::$variant(error))),
                    }
                }
            }
        )*
    };
}

from! {
    alloc::Error => Alloc, Allocating;
    compile::ContextError => Context, SettingUpContext;
    compile::Error => Compile, Compiling;
    build::BuildError => Build, Building;
    compile::ParseOptionError => ParseOption, ParsingOptions;
    runtime::VmError => Vm, Running;
    runtime::RuntimeError => Runtime, Running;
    runtime::AccessError => Access, AccessingValue;
    runtime::AnyObjError => AnyObj, AccessingValue;
    runtime::GlobalsError => Globals, AccessingGlobals;
    rust_alloc::string::FromUtf8Error => FromUtf8, DecodingUtf8;
    alloc::string::FromUtf8Error => AllocFromUtf8, DecodingUtf8;
    #[cfg(feature = "std")]
    std::io::Error => Io, PerformingIo;
    #[cfg(feature = "workspace")]
    crate::workspace::FindError => Find, FindingEntryPoints;
    #[cfg(feature = "languageserver")]
    crate::languageserver::Error => LanguageServer, LanguageServer;
    #[cfg(feature = "emit")]
    crate::diagnostics::EmitError => Emit, EmittingDiagnostics;
    #[cfg(test)]
    crate::tests::TestError => Test, RunningTest;
    #[cfg(test)]
    runtime::AnySequenceTakeError => AnySequenceTake, AccessingValue;
    #[cfg(test)]
    serde_json::Error => SerdeJson, Serializing;
    #[cfg(all(test, feature = "byte-code"))]
    musli::storage::Error => MusliStorage, Serializing;
}

impl From<&'static str> for Error {
    #[inline]
    fn from(message: &'static str) -> Self {
        Self::from(Message::Static(message))
    }
}

impl From<rust_alloc::string::String> for Error {
    #[inline]
    fn from(message: rust_alloc::string::String) -> Self {
        match alloc::String::try_from(message) {
            Ok(string) => Self::from(Message::Owned(string)),
            Err(error) => Self::from(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use rust_alloc::string::ToString;

    use because::Context as _;

    use super::{Error, Message};

    /// Without this, a script's result could not be carried out of a thread
    /// or a spawned task as it could when the error was anyhow's.
    #[test]
    fn errors_can_be_sent_between_threads() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<Error>();
    }

    /// The message says what was being done and the alternate form adds
    /// every cause, so an error converted with `?` and then given context
    /// still reports what went wrong underneath.
    #[test]
    fn context_is_followed_by_its_causes() {
        let error = Error::from(crate::alloc::Error::CapacityOverflow);
        assert_eq!(error.to_string(), "Allocating memory");

        let error = Err::<(), _>(error)
            .context(Message::LoadingSource)
            .unwrap_err();

        assert_eq!(error.to_string(), "Loading source");
        assert_eq!(
            rust_alloc::format!("{error:#}"),
            "Loading source: Allocating memory: Capacity overflow"
        );
    }
}
