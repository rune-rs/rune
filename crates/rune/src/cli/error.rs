use std::boxed::Box;
use std::path::PathBuf;
use std::string::String;

use crate::alloc;
use crate::compile;
use crate::diagnostics::EmitError;
use crate::runtime;
use crate::source::FromPathError;
use crate::workspace;
use crate::{BuildError, ContextError};

/// Result type used by the command line interface.
pub(super) type Result<T, E = Error> = core::result::Result<T, E>;

/// An error reported by the command line interface.
#[derive(because::Error)]
pub(super) struct Error {
    message: Message,
    source: Option<Box<Source>>,
}

#[derive(because::Message)]
pub(super) enum Message {
    #[message("Performing I/O")]
    PerformingIo,
    #[message("Allocating memory")]
    Allocating,
    #[message("Parsing compiler options")]
    ParsingOptions,
    #[message("Running the virtual machine")]
    Running,
    #[message("Accessing a value")]
    AccessingValue,
    #[message("Emitting diagnostics")]
    EmittingDiagnostics,
    #[message("Loading source")]
    LoadingSource,
    #[message("Setting up the context")]
    SettingUpContext,
    #[message("Building the program")]
    Building,
    #[message("Building the workspace")]
    BuildingWorkspace,
    #[message("Encoding or decoding bytecode")]
    EncodingByteCode,
    #[message("Building documentation")]
    BuildingDocumentation,
    #[message("Building autocomplete")]
    BuildingAutocomplete,
    #[message("Building the editor theme")]
    BuildingTheme,
    #[message("Building an asset")]
    BuildingAsset,
    #[message("Finding entry points")]
    FindingEntryPoints,
    #[message("Parsing an item")]
    ParsingItem,
    #[message("Building the language server")]
    BuildingLanguageServer,
    #[message("Running the language server")]
    RunningLanguageServer,
    #[message("Initializing logging")]
    InitializingLogging,
    #[message("cannot read file: {0}")]
    CannotReadFile(PathBuf),
    #[message("reading file: {0}")]
    ReadingFile(PathBuf),
    #[message("reading declaration source: {0}")]
    ReadingDeclaration(PathBuf),
    #[message("Context builder not configured with Entry::context")]
    MissingContextBuilder,
    #[message(
        "Could not find `{}` in this or parent directories nor any of the special files: {special}",
        workspace::MANIFEST_FILE
    )]
    MissingEntrypoint { special: String },
    #[message("Trace limit reached")]
    TraceLimit,
}

#[derive(Debug, because::Source)]
pub(super) enum Source {
    Error(Error),
    Io(std::io::Error),
    Alloc(alloc::Error),
    AllocLayout(alloc::alloc::AllocError),
    ParseOption(compile::ParseOptionError),
    Vm(runtime::VmError),
    Runtime(runtime::RuntimeError),
    AnyObj(runtime::AnyObjError),
    Emit(EmitError),
    FromPath(FromPathError),
    Context(ContextError),
    Build(BuildError),
    Workspace(workspace::BuildError),
    WorkspaceEmit(workspace::EmitError),
    Storage(runtime::unit::UnitFormatError),
    Doc(crate::doc::Error),
    Find(workspace::FindError),
    #[source(no_from)]
    Item(<crate::ItemBuf as core::str::FromStr>::Err),
    LanguageServer(crate::languageserver::Error),
    Logging(tracing_subscriber::util::TryInitError),
}

macro_rules! from {
    ($($ty:ty => $variant:ident, $message:ident;)*) => {
        $(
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
    std::io::Error => Io, PerformingIo;
    alloc::Error => Alloc, Allocating;
    alloc::alloc::AllocError => AllocLayout, Allocating;
    compile::ParseOptionError => ParseOption, ParsingOptions;
    runtime::VmError => Vm, Running;
    runtime::RuntimeError => Runtime, Running;
    runtime::AnyObjError => AnyObj, AccessingValue;
    EmitError => Emit, EmittingDiagnostics;
    FromPathError => FromPath, LoadingSource;
    ContextError => Context, SettingUpContext;
    BuildError => Build, Building;
    workspace::BuildError => Workspace, BuildingWorkspace;
    workspace::EmitError => WorkspaceEmit, EmittingDiagnostics;
    runtime::unit::UnitFormatError => Storage, EncodingByteCode;
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;
    use std::string::ToString;

    use because::Context as _;

    use super::{Error, Message};

    #[test]
    fn context_preserves_the_original_cause() {
        let error = Err::<(), _>(std::io::Error::other("the pipe broke"))
            .context(Message::PerformingIo)
            .unwrap_err();
        let error = Err::<(), _>(error)
            .context(Message::BuildingDocumentation)
            .unwrap_err();

        assert_eq!(error.to_string(), "Building documentation");
        assert_eq!(
            rust_alloc::format!("{error:#}"),
            "Building documentation: Performing I/O: the pipe broke"
        );
        let cause = error.source().unwrap().source().unwrap();
        assert!(cause.is::<std::io::Error>());
    }

    #[test]
    fn conversion_adds_context_and_preserves_the_cause() {
        let error = Error::from(crate::alloc::Error::CapacityOverflow);
        assert_eq!(error.to_string(), "Allocating memory");
        assert!(error.source().unwrap().is::<crate::alloc::Error>());
    }
}
