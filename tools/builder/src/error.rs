use std::io;
use std::num::ParseIntError;
use std::path::PathBuf;

pub use because::Context;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(because::Error)]
pub struct Error {
    message: Message,
    source: Option<Box<Source>>,
}

#[derive(because::Message)]
pub enum Message {
    #[message("expected argument to --channel")]
    ExpectedChannel,
    #[message("Unsupported option `{0}`")]
    UnsupportedOption(String),
    #[message("missing: GITHUB_REF")]
    MissingGithubRef,
    #[message("Expected valid version")]
    ExpectedValidVersion,
    #[message("expected GITHUB_REF: refs/tags/*")]
    ExpectedTagRef,
    #[message("Compiling version pattern")]
    CompilingVersionPattern,
    #[message("Parsing version `{0}`")]
    ParsingVersion(String),
    #[message("Running cargo")]
    RunningCargo,
    #[message("Failed to run cargo")]
    CargoFailed,
    #[message("creating upload directory")]
    CreatingUploadDirectory,
    #[message("Creating directory {0}")]
    CreatingDirectory(PathBuf),
    #[message("Creating {0}")]
    CreatingFile(PathBuf),
    #[message("Opening {0}")]
    OpeningFile(PathBuf),
    #[message("file name is not a string")]
    FileNameNotString,
    #[message("Adding {0} to zip file")]
    AddingToZip(PathBuf),
    #[message("Finishing zip file {0}")]
    FinishingZip(PathBuf),
    #[message("Compressing {0}")]
    Compressing(PathBuf),
    #[message("building rune")]
    BuildingRune,
    #[message("building rune-languageserver")]
    BuildingLanguageServer,
    #[message("building .zip")]
    BuildingZip,
    #[message("building {0} .gz")]
    BuildingGz(&'static str),
}

#[derive(Debug, because::Source)]
pub enum Source {
    Error(Error),
    Io(io::Error),
    ParseInt(ParseIntError),
    Regex(regex::Error),
    Zip(zip::result::ZipError),
}
