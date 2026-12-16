use std::io;
use std::path::PathBuf;

use rust_alloc::boxed::Box;

use crate::alloc;
use crate::ItemBuf;

pub(crate) type Result<T, E = Error> = core::result::Result<T, E>;

#[derive(because::Error)]
pub(crate) struct Error {
    message: Message,
    source: Option<Box<Source>>,
}

#[derive(because::Message)]
pub(crate) enum Message {
    #[message("Writing asset {0}")]
    WritingAsset(PathBuf),
    #[message("Creating directory {0}")]
    CreatingDirectory(PathBuf),
    #[message("{0}: missing asset")]
    MissingAssetAt(&'static str),
    #[message("{0}: not utf-8")]
    NotUtf8(&'static str),
    #[message("missing {0}")]
    Missing(&'static str),
    #[message("missing asset")]
    MissingAsset,
    #[message("missing theme")]
    MissingTheme,
    #[message("missing name of module")]
    MissingNameOfModule,
    #[message("Missing meta for {0}")]
    MissingMeta(ItemBuf),
    #[message("Missing module name")]
    MissingModuleName,
    #[message("Missing macro name")]
    MissingMacroName,
    #[message("Missing item name")]
    MissingItemName,
    #[message("Missing trait name")]
    MissingTraitName,
    #[message("Missing file stem")]
    MissingFileStem,
    #[message("Missing file extension")]
    MissingFileExtension,
    #[message("No function name found for instance function")]
    MissingFunctionName,
    #[message("found meta, but not a function")]
    NotAFunction,
    #[message("Cannot set path for {0}")]
    CannotSetPath(alloc::String),
    #[message("Building asset content")]
    BuildingAsset,
    #[message("Allocating memory")]
    Allocating,
    #[message("Compiling a template")]
    CompilingTemplate,
    #[message("Rendering a template")]
    RenderingTemplate,
    #[message("Highlighting code")]
    Highlighting,
    #[message("Decoding UTF-8")]
    DecodingUtf8,
    #[message("Performing I/O")]
    PerformingIo,
}

#[derive(Debug, because::Source)]
enum Source {
    Error(Error),
    Alloc(alloc::Error),
    Template(handlebars::TemplateError),
    Render(handlebars::RenderError),
    Highlight(syntect::Error),
    Utf8(core::str::Utf8Error),
    FromUtf8(rust_alloc::string::FromUtf8Error),
    AllocFromUtf8(alloc::string::FromUtf8Error),
    Io(io::Error),
}

impl From<alloc::alloc::AllocError> for Error {
    #[inline]
    fn from(error: alloc::alloc::AllocError) -> Self {
        Self::from(alloc::Error::from(error))
    }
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
    handlebars::TemplateError => Template, CompilingTemplate;
    handlebars::RenderError => Render, RenderingTemplate;
    syntect::Error => Highlight, Highlighting;
    rust_alloc::string::FromUtf8Error => FromUtf8, DecodingUtf8;
    io::Error => Io, PerformingIo;
}
