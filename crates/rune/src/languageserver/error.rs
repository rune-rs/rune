use std::boxed::Box;
use std::io;
use std::num::{ParseIntError, TryFromIntError};
use std::process::ExitStatus;
use std::str::Utf8Error;

use crate::alloc::{self, String};

pub(super) type Result<T, E = Error> = core::result::Result<T, E>;

/// An error raised when building or running a
/// [`LanguageServer`][super::LanguageServer].
#[derive(because::Error)]
pub struct Error {
    message: Message,
    source: Option<rust_alloc::boxed::Box<Source>>,
}

/// The operation which failed while serving a language-server request.
#[derive(because::Message)]
pub(super) enum Message {
    #[message("Allocating memory")]
    Allocating,
    #[message("Performing I/O")]
    PerformingIo,
    #[message("Processing JSON")]
    ProcessingJson,
    #[message("Converting an integer")]
    ConvertingInteger,
    #[message("Editing a document")]
    EditingDocument,
    #[message("Parsing a URL")]
    ParsingUrl,
    #[message("Setting up the context")]
    SettingUpContext,
    #[message("Parsing compiler options")]
    ParsingOptions,
    #[message("Building the workspace")]
    BuildingWorkspace,
    #[message("Finding entry points")]
    FindingEntryPoints,
    #[message("Parsing a URI")]
    ParsingUri,
    #[message("reading {0}")]
    Reading(String),
    #[message("formatting at {line}:{column}")]
    Formatting { line: usize, column: usize },
    #[message("Line is out of bounds")]
    LineOutOfBounds,
    #[message("writing output")]
    WritingOutput,
    #[message("flushing output")]
    FlushingOutput,
    #[message("decoding line")]
    DecodingLine,
    #[message("bad header")]
    BadHeader,
    #[message("Unsupported content-type `{0}`")]
    UnsupportedContentType(String),
    #[message("bad content-length: {0}")]
    BadContentLength(String),
    #[message("Unsupported header `{0}`")]
    UnsupportedHeader(String),
    #[message("Missing content-length in header")]
    MissingContentLength,
    #[message("spawning cargo")]
    SpawningCargo,
    #[message("timed out after {0}s")]
    CargoTimedOut(u64),
    #[message("{status}: {}", .stderr.trim())]
    CargoFailed { status: ExitStatus, stderr: String },
    #[message("reading the output of cargo failed")]
    ReadingCargoOutput,
    #[message("parsing the output of cargo metadata")]
    ParsingCargoMetadata,
    #[message("the output of cargo metadata has no packages")]
    NoCargoPackages,
    #[message("URL `{0}` is not a file path")]
    NotAFilePath(url::Url),
    #[message("URL `{0}` cannot have path segments")]
    NoPathSegments(String),
    #[message("Path must be absolute")]
    PathNotAbsolute,
    #[message("UNC server is not valid UTF-8")]
    UncServerNotUtf8,
    #[message("UNC share is not valid UTF-8")]
    UncShareNotUtf8,
    #[message("Illegal path component")]
    IllegalPathComponent,
    #[message("Path component is not valid UTF-8")]
    PathComponentNotUtf8,
}

#[derive(Debug, because::Source)]
pub(super) enum Source {
    Error(Error),
    Alloc(alloc::Error),
    Io(io::Error),
    Json(serde_json::Error),
    TryFromInt(TryFromIntError),
    Rope(ropey::Error),
    Url(url::ParseError),
    Context(crate::ContextError),
    ParseOption(crate::compile::ParseOptionError),
    Workspace(crate::workspace::BuildError),
    Find(crate::workspace::FindError),
    Utf8(Utf8Error),
    ParseInt(ParseIntError),
    Compile(crate::compile::Error),
    #[source(no_from)]
    Uri(<lsp::Uri as core::str::FromStr>::Err),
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
    alloc::Error => Alloc, Allocating;
    io::Error => Io, PerformingIo;
    serde_json::Error => Json, ProcessingJson;
    TryFromIntError => TryFromInt, ConvertingInteger;
    ropey::Error => Rope, EditingDocument;
    url::ParseError => Url, ParsingUrl;
    crate::ContextError => Context, SettingUpContext;
    crate::compile::ParseOptionError => ParseOption, ParsingOptions;
    crate::workspace::BuildError => Workspace, BuildingWorkspace;
    crate::workspace::FindError => Find, FindingEntryPoints;
}

#[cfg(test)]
mod tests {
    use rust_alloc::string::ToString;

    use because::Context as _;

    use super::{Error, Message};

    #[test]
    fn context_preserves_the_original_cause() {
        let error = Error::from(std::io::Error::other("the pipe broke"));
        assert_eq!(error.to_string(), "Performing I/O");
        assert_eq!(
            rust_alloc::format!("{error:#}"),
            "Performing I/O: the pipe broke"
        );
        assert!(std::error::Error::source(&error)
            .unwrap()
            .is::<std::io::Error>());

        let error = Err::<(), _>(std::io::Error::other("the pipe broke"))
            .context(Message::WritingOutput)
            .unwrap_err();

        assert_eq!(error.to_string(), "writing output");
        assert_eq!(
            rust_alloc::format!("{error:#}"),
            "writing output: the pipe broke"
        );
    }
}
