// Implementation copied and adjusted from https://github.com/servo/rust-url

use std::path::{Path, PathBuf};

use crate::alloc::fmt::TryWrite;
use crate::alloc::prelude::*;
use crate::alloc::String;
use because::Context as _;

use crate::languageserver::error::{Message, Result, Source};

use lsp::Uri;
use percent_encoding::{percent_encode, AsciiSet, CONTROLS};

/// https://url.spec.whatwg.org/#fragment-percent-encode-set
const FRAGMENT: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>').add(b'`');
/// https://url.spec.whatwg.org/#path-percent-encode-set
const PATH: &AsciiSet = &FRAGMENT.add(b'#').add(b'?').add(b'{').add(b'}');
const PATH_SEGMENT: &AsciiSet = &PATH.add(b'/').add(b'%');

/// Convert a file path into a URL.
///
/// Parent directory components are resolved, so that a file has the same URL
/// as the client gives it.
pub(super) fn from_file_path<P>(path: P) -> Result<Uri>
where
    P: AsRef<Path>,
{
    let mut buf = "file://".try_to_owned()?;
    path_to_file_url_segments(path.as_ref(), &mut buf)?;
    url::Url::parse(&buf)?
        .as_str()
        .parse()
        .map_err(Source::Uri)
        .context(Message::ParsingUri)
}

/// Convert a `file:` URL into a file path.
pub(super) fn to_file_path(uri: &Uri) -> Result<PathBuf> {
    let url = url::Url::parse(uri.as_str())?;

    let Ok(path) = url.to_file_path() else {
        return Err(Message::NotAFilePath(url).into());
    };

    Ok(path)
}

/// Append a path segment to a URL.
pub(super) fn join(uri: &Uri, segment: &str) -> Result<Uri> {
    let mut url = url::Url::parse(uri.as_str())?;

    let Ok(mut path) = url.path_segments_mut() else {
        return Err(Message::NoPathSegments(uri.as_str().try_to_owned()?).into());
    };

    path.push(segment);
    drop(path);
    url.as_str()
        .parse()
        .map_err(Source::Uri)
        .context(Message::ParsingUri)
}

#[cfg(any(unix, target_os = "redox", target_os = "wasi"))]
fn path_to_file_url_segments(path: &Path, buf: &mut String) -> Result<()> {
    #[cfg(any(unix, target_os = "redox"))]
    use std::os::unix::prelude::OsStrExt;
    #[cfg(target_os = "wasi")]
    use std::os::wasi::prelude::OsStrExt;

    if !path.is_absolute() {
        return Err(Message::PathNotAbsolute.into());
    }

    let mut empty = true;

    // skip the root component
    for component in path.components().skip(1) {
        empty = false;
        buf.try_push('/')?;
        buf.try_extend(percent_encode(
            component.as_os_str().as_bytes(),
            PATH_SEGMENT,
        ))?;
    }

    if empty {
        // An URL’s path must not be empty.
        buf.try_push('/')?;
    }

    Ok(())
}

#[cfg(windows)]
fn path_to_file_url_segments(path: &Path, buf: &mut String) -> Result<()> {
    path_to_file_url_segments_windows(path, buf)
}

// Build this unconditionally to alleviate https://github.com/servo/rust-url/issues/102
#[cfg_attr(not(windows), allow(dead_code))]
fn path_to_file_url_segments_windows(path: &Path, buf: &mut String) -> Result<()> {
    use std::path::{Component, Prefix};

    if !path.is_absolute() {
        return Err(Message::PathNotAbsolute.into());
    }

    let mut components = path.components();

    match components.next() {
        Some(Component::Prefix(ref p)) => match p.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                buf.try_push('/')?;
                buf.try_push((letter as char).to_ascii_lowercase())?;
                buf.try_push_str("%3A")?;
            }
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                let Some(server) = server.to_str() else {
                    return Err(Message::UncServerNotUtf8.into());
                };

                let host = url::Host::parse(server)?;
                write!(buf, "{host}")?;
                buf.try_push('/')?;

                let Some(share) = share.to_str() else {
                    return Err(Message::UncShareNotUtf8.into());
                };

                buf.try_extend(percent_encode(share.as_bytes(), PATH_SEGMENT))?;
            }
            _ => return Err(Message::IllegalPathComponent.into()),
        },
        _ => return Err(Message::IllegalPathComponent.into()),
    }

    let mut only_prefix = true;

    for component in components {
        if component == Component::RootDir {
            continue;
        }

        only_prefix = false;

        let Some(component) = component.as_os_str().to_str() else {
            return Err(Message::PathComponentNotUtf8.into());
        };

        buf.try_push('/')?;
        buf.try_extend(percent_encode(component.as_bytes(), PATH_SEGMENT))?;
    }

    if only_prefix {
        buf.try_push('/')?;
    }

    Ok(())
}
