use std::boxed::Box;
use std::io;
use std::path::PathBuf;

use crate::alloc;

/// An error raised when looking for the entry points of a workspace, such as
/// with [`Manifest::find_all`][super::Manifest::find_all].
#[derive(because::Error)]
pub struct FindError {
    message: Message,
    source: Option<Box<Source>>,
}

impl FindError {
    pub(super) fn missing_file_stem(path: PathBuf) -> Self {
        Self::from(Message::MissingFileStem(path))
    }

    pub(super) fn missing_directory_name(path: PathBuf) -> Self {
        Self::from(Message::MissingDirectoryName(path))
    }
}

#[derive(because::Message)]
enum Message {
    #[message("Allocating memory while finding entry points")]
    Allocating,
    #[message("Reading directories to find entry points")]
    ReadingDirectory,
    #[message("failed to find file stem for {0:?}")]
    MissingFileStem(PathBuf),
    #[message("failed to find trailing directory name for {0:?}")]
    MissingDirectoryName(PathBuf),
}

#[derive(Debug, because::Source)]
enum Source {
    Alloc(alloc::Error),
    Io(io::Error),
}

impl From<alloc::Error> for FindError {
    #[inline]
    fn from(error: alloc::Error) -> Self {
        Self {
            message: Message::Allocating,
            source: Some(Box::new(Source::Alloc(error))),
        }
    }
}

impl From<io::Error> for FindError {
    #[inline]
    fn from(error: io::Error) -> Self {
        Self {
            message: Message::ReadingDirectory,
            source: Some(Box::new(Source::Io(error))),
        }
    }
}
