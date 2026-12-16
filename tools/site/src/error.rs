use std::io;
use std::net::AddrParseError;
use std::num::ParseIntError;
use std::path::{PathBuf, StripPrefixError};
use std::process::ExitStatus;

pub use because::Context;

use crate::USAGE;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(because::Error)]
pub struct Error {
    #[error(boxed)]
    message: Box<Message>,
    source: Option<Box<Source>>,
}

#[derive(because::Message)]
pub enum Message {
    #[message("missing directory")]
    MissingDirectory,
    #[message("missing port")]
    MissingPort,
    #[message("Parsing port `{0}`")]
    ParsingPort(String),
    #[message("missing address")]
    MissingAddress,
    #[message("unknown argument `{0}`\n{usage}", usage = USAGE)]
    UnknownArgument(String),
    #[message("{}", USAGE)]
    Usage,
    #[message("{path} would overwrite what the build writes to `{reserved}`; remove it")]
    Reserved {
        path: PathBuf,
        reserved: &'static str,
    },

    #[message("{0}")]
    Path(PathBuf),
    #[message("Reading {0}")]
    Reading(PathBuf),
    #[message("Writing {0}")]
    Writing(PathBuf),
    #[message("Creating directory {0}")]
    CreatingDirectory(PathBuf),
    #[message("Removing {0}")]
    Removing(PathBuf),
    #[message("Renaming {0}")]
    Renaming(PathBuf),
    #[message("Making {0} relative")]
    Relative(PathBuf),
    #[message("Serializing {0}")]
    Serializing(&'static str),

    #[message("running cargo")]
    RunningCargo,
    #[message("building rune-wasm failed: {0}")]
    BuildingWasm(ExitStatus),
    #[message("running wasm-bindgen")]
    RunningWasmBindgen,
    #[message("{0}: build without --no-wasm first")]
    NoWasmBuild(PathBuf),
    #[message("{path}: expected one build, found {found}; build without --no-wasm")]
    WasmBuildCount { path: PathBuf, found: usize },

    #[message("file name")]
    FileName,
    #[message("{0}: missing title")]
    MissingTitle(PathBuf),
    #[message("{0}: missing date")]
    MissingDate(PathBuf),
    #[message("`{0}` has no date")]
    NoDate(toml::value::Datetime),
    #[message("{0}: content is either a page or a post")]
    UnknownContent(PathBuf),
    #[message("{0}: unterminated front matter")]
    UnterminatedFrontMatter(PathBuf),
    #[message("snippet attributes `{0}`")]
    SnippetAttributes(String),

    #[message("Listening on {bind}:{port}")]
    Listening { bind: String, port: u16 },
    #[message("Reading request")]
    ReadingRequest,
    #[message("Writing response")]
    WritingResponse,
}

#[derive(Debug, because::Source)]
pub enum Source {
    Error(Error),
    Io(io::Error),
    ParseInt(ParseIntError),
    AddrParse(AddrParseError),
    StripPrefix(StripPrefixError),
    Json(serde_json::Error),
    Toml(toml::de::Error),
    /// The error of `wasm-bindgen`, which is not a `std::error::Error`.
    #[source(display)]
    Bindgen(String),
}
