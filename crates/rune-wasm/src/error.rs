use std::error::Error as _;

use rune::compile::ParseOptionError;
use rune::diagnostics::EmitError;
use rune::ContextError;

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(because::Error)]
pub(crate) struct Error {
    message: Message,
    source: Option<Box<Source>>,
}

impl Error {
    /// The text the playground shows: the cause where there is one, except for
    /// messages which stand on their own.
    pub(crate) fn playground_text(&self) -> String {
        match (&self.message, self.source()) {
            (Message::EmittingDiagnostics, _) | (_, None) => self.to_string(),
            (_, Some(cause)) => cause.to_string(),
        }
    }
}

#[derive(because::Message)]
pub(crate) enum Message {
    #[message("Reading the configuration")]
    ReadingConfig,
    #[message("Adding the source")]
    AddingSource,
    #[message("Setting up the context")]
    SettingUpContext,
    #[message("Setting up the virtual machine")]
    SettingUpVm,
    #[message("Parsing compiler options")]
    ParsingOptions,
    #[message("Emitting to buffer should never fail")]
    EmittingDiagnostics,
    #[message("Converting instructions to UTF-8")]
    ConvertingInstructions,
    #[message("Dumping instructions")]
    DumpingInstructions,
    #[message("Writing the result")]
    WritingResult,
}

#[derive(Debug, because::Source)]
enum Source {
    Json(serde_json::Error),
    Alloc(rune::alloc::Error),
    Context(ContextError),
    ParseOption(ParseOptionError),
    Emit(EmitError),
    Io(std::io::Error),
}
