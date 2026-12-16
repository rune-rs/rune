use std::io;
use std::path::PathBuf;

use rune::compile::ParseOptionError;
use rune::ContextError;

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(because::Error)]
pub(crate) struct Error {
    message: Message,
    source: Option<Box<Source>>,
}

#[derive(because::Message)]
pub(crate) enum Message {
    #[message("Opening log file {path}")]
    OpeningLog { path: PathBuf },
    #[message("Initializing logging")]
    InitializingLogging,
    #[message("Unsupported option: {0}")]
    UnsupportedOption(String),
    #[message("Setting up the context")]
    SettingUpContext,
    #[message("Parsing compiler options")]
    ParsingOptions,
    #[message("Building the language server")]
    BuildingServer,
}

#[derive(Debug, because::Source)]
enum Source {
    Io(io::Error),
    Context(ContextError),
    ParseOption(ParseOptionError),
    #[source(display)]
    Logging(Box<dyn std::error::Error + Send + Sync>),
    #[source(display)]
    Rune(rune::support::Error),
}
