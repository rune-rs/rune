use std::fmt;
use std::io;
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
    #[message("opening asset file")]
    OpeningAssetFile,
    #[message("reading yaml")]
    ReadingYaml,
    #[message("opening output file")]
    OpeningOutputFile,
    #[message("Formatting {0}")]
    Formatting(PathBuf),
}

#[derive(Debug, because::Source)]
pub enum Source {
    Io(io::Error),
    Fmt(fmt::Error),
    Yaml(serde_yaml::Error),
}
