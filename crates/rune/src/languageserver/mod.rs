//! Utility for building a language server.

#![allow(clippy::too_many_arguments)]

// The tests drive a whole server, which needs a tokio runtime with timers and
// asks the filesystem whether a path the client named is a file. Neither is
// something miri can run, and there is no unsafe code here for it to check, so
// they are left out of it the way the tests in `crate::tests` are.
#[cfg(all(test, not(miri)))]
mod tests;

mod cargo;
mod completion;
mod connection;
pub mod envelope;
mod error;
mod fs;
mod state;
mod url;

use because::Context as _;
use lsp::notification::Notification;
use lsp::request::Request;
use serde::Deserialize;
#[cfg(feature = "std")]
use tokio::io::{self, Stdin, Stdout};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::Notify;

use crate::alloc::{try_format, String};
use crate::languageserver::envelope::Code;
use crate::languageserver::state::State;
use crate::workspace::MANIFEST_FILE;
use crate::{Context, Options};

use self::connection::Input;
use self::error::{Message, Result};
use self::state::StateEncoding;

pub use self::error::Error;

/// Construct a new empty builder without any configured I/O.
///
/// In order to actually call build, the input and output streams must be
/// configured using [`with_input`], and [`with_output`], or a method such as
/// [`with_stdio`].
///
/// [`with_input`]: Builder::with_input
/// [`with_output`]: Builder::with_output
/// [`with_stdio`]: Builder::with_stdio
///
/// # Examples
///
/// ```no_run
/// use rune::Context;
/// use rune::languageserver;
///
/// let context = Context::with_default_modules()?;
///
/// let languageserver = languageserver::builder()
///     .with_context(context)
///     .with_stdio()
///     .build()?;
///
/// # Ok::<_, rune::support::Error>(())
/// ```
pub fn builder() -> Builder<Unset, Unset> {
    Builder {
        input: Unset,
        output: Unset,
        context: None,
        options: None,
        metadata: None,
    }
}

/// A builder for a language server.
///
/// See [`builder()`] for more details.
pub struct Builder<I, O> {
    input: I,
    output: O,
    context: Option<Context>,
    options: Option<Options>,
    metadata: Option<cargo::Metadata>,
}

/// Unset placeholder I/O types for language server.
///
/// These must be replaced in order to actually construct a language server.
///
/// See [`builder()`] for more details.
pub struct Unset;

impl<I, O> Builder<I, O> {
    /// Associate the specified input with the builder.
    pub fn with_input<T>(self, input: T) -> Builder<T, O>
    where
        T: Unpin + AsyncRead,
    {
        Builder {
            input,
            output: self.output,
            context: self.context,
            options: self.options,
            metadata: self.metadata,
        }
    }

    /// Associate the specified output with the builder.
    pub fn with_output<T>(self, output: T) -> Builder<I, T>
    where
        T: Unpin + AsyncWrite,
    {
        Builder {
            input: self.input,
            output,
            context: self.context,
            options: self.options,
            metadata: self.metadata,
        }
    }

    /// Associate [`Stdin`] and [`Stdout`] as the input and output of the
    /// builder.
    #[cfg(feature = "std")]
    #[cfg_attr(rune_docsrs, doc(cfg(feature = "std")))]
    pub fn with_stdio(self) -> Builder<Stdin, Stdout> {
        self.with_input(io::stdin()).with_output(io::stdout())
    }

    /// Associate the specified context with the builder.
    ///
    /// If none is specified, a default context will be constructed.
    pub fn with_context(self, context: Context) -> Self {
        Self {
            input: self.input,
            output: self.output,
            context: Some(context),
            options: self.options,
            metadata: self.metadata,
        }
    }

    /// Associate the specified options with the builder.
    pub fn with_options(self, options: Options) -> Self {
        Self {
            input: self.input,
            output: self.output,
            context: self.context,
            options: Some(options),
            metadata: self.metadata,
        }
    }

    /// Have the output of `cargo metadata` produced by `metadata` rather than
    /// by running cargo, which is what lets a test describe a cargo project
    /// without one being there.
    #[cfg(all(test, not(miri)))]
    pub(crate) fn with_cargo_metadata(mut self, metadata: cargo::Metadata) -> Self {
        self.metadata = Some(metadata);
        self
    }

    /// Build a new language server using the provided options.
    pub fn build(self) -> Result<LanguageServer<I, O>>
    where
        I: Unpin + AsyncRead,
        O: Unpin + AsyncWrite,
    {
        let context = match self.context {
            Some(context) => context,
            None => Context::with_default_modules()?,
        };

        let options = match self.options {
            Some(options) => options,
            None => Options::from_default_env()?,
        };

        let metadata = match self.metadata {
            Some(metadata) => metadata,
            None => rust_alloc::boxed::Box::new(cargo::spawn),
        };

        Ok(LanguageServer {
            input: self.input,
            output: self.output,
            context,
            options,
            metadata,
        })
    }
}

enum Language {
    Rune,
    Other,
}

/// The instance of a language server, as constructed through [`builder()`].
pub struct LanguageServer<I, O> {
    input: I,
    output: O,
    context: Context,
    options: Options,
    metadata: cargo::Metadata,
}

impl<I, O> LanguageServer<I, O>
where
    I: Unpin + AsyncRead,
    O: Unpin + AsyncWrite,
{
    /// Run a language server.
    pub async fn run(mut self) -> Result<()> {
        let mut input = Input::new(self.input);

        let rebuild_notify = Notify::new();

        let rebuild = rebuild_notify.notified();
        tokio::pin!(rebuild);

        let mut state = State::new(&rebuild_notify, self.context, self.options, self.metadata);
        tracing::info!("Starting server");
        state.rebuild()?;

        let mut content = rust_alloc::vec::Vec::new();

        while !state.is_stopped() {
            tokio::select! {
                _ = rebuild.as_mut() => {
                    tracing::info!("Rebuilding project");
                    state.rebuild()?;
                    rebuild.set(rebuild_notify.notified());
                },
                len = self.output.write(state.out.readable()), if !state.out.is_empty() => {
                    let len = len.context(Message::WritingOutput)?;
                    state.out.advance(len);

                    if state.out.is_empty() {
                        self.output.flush().await.context(Message::FlushingOutput)?;
                    }
                },
                frame = input.next(&mut content) => {
                    if !frame? {
                        break;
                    };

                    let incoming: envelope::IncomingMessage<'_> = serde_json::from_slice(&content)?;
                    tracing::trace!(?incoming);

                    // If server is not initialized, reject incoming requests.
                    // A notification has nothing to reject it with, so the
                    // protocol has it dropped.
                    if !state.is_initialized() && incoming.method != lsp::request::Initialize::METHOD {
                        if incoming.id.is_none() {
                            tracing::debug!(method = incoming.method, "Dropping notification before initialization");
                            content.clear();
                            continue;
                        }

                        state.out
                            .error(
                                incoming.id,
                                Code::InvalidRequest,
                                "Server not initialized",
                                None::<()>,
                            )?;

                        continue;
                    }

                    macro_rules! handle {
                        ($(req($req_ty:ty, $req_handle:ident)),* $(, notif($notif_ty:ty, $notif_handle:ident))* $(,)?) => {
                            match incoming.method {
                                $(<$req_ty>::METHOD => {
                                    // A request which cannot be served is
                                    // answered with an error. Leaving it to
                                    // end the loop instead takes the whole
                                    // session down - every open file, every
                                    // diagnostic - over one request, and a
                                    // position the document does not have is
                                    // just a client which is a keystroke
                                    // ahead of us.
                                    match <$req_ty as Request>::Params::deserialize(incoming.params) {
                                        Ok(params) => match $req_handle(&mut state, params) {
                                            Ok(result) => {
                                                state.out.response(incoming.id, result)?;
                                            }
                                            Err(error) => {
                                                state.out.error(
                                                    incoming.id,
                                                    Code::InternalError,
                                                    try_format!("{}: {error:#}", <$req_ty>::METHOD),
                                                    None::<()>,
                                                )?;
                                            }
                                        },
                                        Err(error) => {
                                            state.out.error(
                                                incoming.id,
                                                Code::InvalidParams,
                                                try_format!("{}: {error:#}", <$req_ty>::METHOD),
                                                None::<()>,
                                            )?;
                                        }
                                    }
                                })*
                                $(<$notif_ty>::METHOD => {
                                    // A notification has no reply to put an
                                    // error in, so it is logged.
                                    let result = match <$notif_ty as Notification>::Params::deserialize(incoming.params) {
                                        Ok(params) => $notif_handle(&mut state, params),
                                        Err(error) => Err(error.into()),
                                    };

                                    if let Err(error) = result {
                                        state.out.log(
                                            lsp::MessageType::WARNING,
                                            format_args!("{}: {error:#}", <$notif_ty>::METHOD),
                                        )?;
                                    }
                                })*
                                // Only a request is answered. A notification
                                // has no id to put in a response, and one
                                // with an id of `null` is not a reply to
                                // anything. The protocol says a `$/`
                                // notification the server does not know is
                                // ignored, and a client sends those
                                // routinely.
                                method => match incoming.id {
                                    Some(id) => {
                                        state.out.log(
                                            lsp::MessageType::INFO,
                                            format!("Unhandled method `{method}`"),
                                        )?;
                                        state.out.method_not_found(Some(id))?;
                                    }
                                    None if method.starts_with("$/") => {
                                        tracing::trace!(method, "Ignoring notification");
                                    }
                                    None => {
                                        tracing::debug!(method, "Unhandled notification");
                                    }
                                },
                            }
                        }
                    }

                    handle! {
                        req(lsp::request::Initialize, initialize),
                        req(lsp::request::Shutdown, shutdown),
                        req(lsp::request::GotoDefinition, goto_definition),
                        req(lsp::request::Completion, completion),
                        req(lsp::request::HoverRequest, hover),
                        req(lsp::request::Formatting, formatting),
                        req(lsp::request::RangeFormatting, range_formatting),
                        notif(lsp::notification::DidOpenTextDocument, did_open_text_document),
                        notif(lsp::notification::DidChangeTextDocument, did_change_text_document),
                        notif(lsp::notification::DidCloseTextDocument, did_close_text_document),
                        notif(lsp::notification::DidSaveTextDocument, did_save_text_document),
                        notif(lsp::notification::DidChangeWatchedFiles, did_change_watched_files),
                        notif(lsp::notification::Initialized, initialized),
                        notif(lsp::notification::Cancel, cancel_request),
                    }

                    content.clear();
                },
            }
        }

        while !state.out.is_empty() {
            let len = self.output.write(state.out.readable()).await?;
            state.out.advance(len);
        }

        Ok(())
    }
}

fn is_utf8(params: &lsp::InitializeParams) -> bool {
    let Some(general) = &params.capabilities.general else {
        return false;
    };

    let Some(encodings) = &general.position_encodings else {
        return false;
    };

    for encoding in encodings {
        if *encoding == lsp::PositionEncodingKind::UTF8 {
            return true;
        }
    }

    false
}

/// Initialize the language state.
fn initialize(s: &mut State<'_>, params: lsp::InitializeParams) -> Result<lsp::InitializeResult> {
    s.initialize();

    s.out
        .log(lsp::MessageType::INFO, "Starting language server")?;

    let position_encoding = if is_utf8(&params) {
        s.encoding = StateEncoding::Utf8;
        Some(lsp::PositionEncodingKind::UTF8)
    } else {
        None
    };

    s.out.log(
        lsp::MessageType::INFO,
        format_args!("Using {} position encoding", s.encoding),
    )?;

    let capabilities = lsp::ServerCapabilities {
        position_encoding,
        text_document_sync: Some(lsp::TextDocumentSyncCapability::Kind(
            lsp::TextDocumentSyncKind::INCREMENTAL,
        )),
        definition_provider: Some(lsp::OneOf::Left(true)),
        hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
        completion_provider: Some(lsp::CompletionOptions {
            all_commit_characters: None,
            resolve_provider: Some(false),
            trigger_characters: Some(vec![".".into(), "::".into()]),
            work_done_progress_options: lsp::WorkDoneProgressOptions {
                work_done_progress: None,
            },
            completion_item: Some(lsp::CompletionOptionsCompletionItem {
                label_details_support: Some(true),
            }),
        }),
        document_formatting_provider: Some(lsp::OneOf::Left(true)),
        document_range_formatting_provider: Some(lsp::OneOf::Left(true)),
        ..Default::default()
    };

    let server_info = lsp::ServerInfo {
        name: String::try_from("Rune Language Server")?.into_std(),
        version: None,
    };

    let mut rebuild = false;

    #[allow(deprecated)]
    if let Some(root_uri) = &params.root_uri {
        s.workspace.root = url::to_file_path(root_uri).ok();
        rebuild = true;

        let manifest_uri = url::join(root_uri, MANIFEST_FILE);
        let manifest_path = manifest_uri
            .as_ref()
            .ok()
            .and_then(|u| url::to_file_path(u).ok());

        if let (Ok(manifest_uri), Some(manifest_path)) = (manifest_uri, manifest_path) {
            if fs::is_file(&manifest_path)? {
                tracing::trace!(?manifest_uri, ?manifest_path, "Activating workspace");
                s.workspace.manifest_path = Some((manifest_uri, manifest_path));
            }
        }
    }

    if rebuild {
        s.rebuild_interest();
    }

    Ok(lsp::InitializeResult {
        capabilities,
        server_info: Some(server_info),
    })
}

fn shutdown(s: &mut State<'_>, _: ()) -> Result<()> {
    s.stop();
    Ok(())
}

/// Handle initialized notification.
fn initialized(_: &mut State<'_>, _: lsp::InitializedParams) -> Result<()> {
    tracing::info!("Initialized");
    Ok(())
}

/// Handle a request being cancelled.
///
/// Requests are served one at a time to completion, so by the time this is
/// read the request it names has already been answered or was never seen, and
/// there is nothing left to cancel.
#[cfg_attr(not(feature = "tracing"), allow(unused))]
fn cancel_request(_: &mut State<'_>, params: lsp::CancelParams) -> Result<()> {
    tracing::trace!(id = ?params.id, "Cancel request");
    Ok(())
}

/// Handle initialized notification.
fn goto_definition(
    s: &mut State<'_>,
    params: lsp::GotoDefinitionParams,
) -> Result<Option<lsp::GotoDefinitionResponse>> {
    let position = s.goto_definition(
        &params.text_document_position_params.text_document.uri,
        params.text_document_position_params.position,
    )?;

    Ok(position.map(lsp::GotoDefinitionResponse::Scalar))
}

/// Handle a hover request.
fn hover(s: &mut State<'_>, params: lsp::HoverParams) -> Result<Option<lsp::Hover>> {
    s.hover(
        &params.text_document_position_params.text_document.uri,
        params.text_document_position_params.position,
    )
}

/// Handle initialized notification.
fn completion(
    state: &mut State<'_>,
    params: lsp::CompletionParams,
) -> Result<Option<lsp::CompletionResponse>> {
    let Some(results) = state.complete(
        &params.text_document_position.text_document.uri,
        params.text_document_position.position,
    )?
    else {
        return Ok(None);
    };

    Ok(Some(lsp::CompletionResponse::Array(results.into_std())))
}

/// Handle formatting request.
fn formatting(
    state: &mut State<'_>,
    params: lsp::DocumentFormattingParams,
) -> Result<Option<rust_alloc::vec::Vec<lsp::TextEdit>>> {
    state
        .format(&params.text_document.uri, &params.options)
        .map(|option| option.map(|formatted| vec![formatted]))
}

/// Handle formatting request.
fn range_formatting(
    state: &mut State<'_>,
    params: lsp::DocumentRangeFormattingParams,
) -> Result<Option<rust_alloc::vec::Vec<lsp::TextEdit>>> {
    state
        .range_format(&params.text_document.uri, &params.range, &params.options)
        .map(|option| option.map(|formatted| vec![formatted]))
}

/// Handle open text document.
fn did_open_text_document(s: &mut State<'_>, params: lsp::DidOpenTextDocumentParams) -> Result<()> {
    let lagnuage = match params.text_document.language_id.as_str() {
        "rune" => Language::Rune,
        _ => Language::Other,
    };

    if s.workspace
        .insert_source(
            params.text_document.uri.clone(),
            params.text_document.text.try_into()?,
            lagnuage,
        )?
        .is_some()
    {
        tracing::warn!(
            "opened text document `{}`, but it was already open!",
            params.text_document.uri.as_str()
        );
    }

    s.rebuild_interest();
    Ok(())
}

/// Handle open text document.
fn did_change_text_document(
    s: &mut State<'_>,
    params: lsp::DidChangeTextDocumentParams,
) -> Result<()> {
    let mut interest = false;
    let mut rejected = crate::alloc::Vec::new();

    if let Some(source) = s.workspace.get_mut(&params.text_document.uri) {
        for change in params.content_changes {
            let result = if let Some(range) = change.range {
                source.modify_lsp_range(&s.encoding, range, &change.text)
            } else {
                source.modify_lsp_full_range(&change.text)
            };

            // A range which the document does not have is a client which is
            // out of step with us. Stopping over it loses the whole session -
            // every open file, every diagnostic - for one edit which did not
            // land, so it is reported and the rest are applied.
            if let Err(error) = result {
                rejected.try_push(error)?;
                continue;
            }

            interest = true;
        }
    } else {
        tracing::warn!(
            "tried to modify `{}`, but it was not open!",
            params.text_document.uri.as_str()
        );
    }

    for error in rejected {
        s.out.log(
            lsp::MessageType::WARNING,
            format_args!(
                "{}: a change could not be applied: {error:#}",
                params.text_document.uri.as_str()
            ),
        )?;
    }

    if interest {
        s.rebuild_interest();
    }

    Ok(())
}

/// Handle open text document.
fn did_close_text_document(
    s: &mut State<'_>,
    params: lsp::DidCloseTextDocumentParams,
) -> Result<()> {
    s.workspace.remove(&params.text_document.uri)?;
    s.rebuild_interest();
    Ok(())
}

/// Handle saving of text documents.
fn did_save_text_document(s: &mut State<'_>, params: lsp::DidSaveTextDocumentParams) -> Result<()> {
    if cargo::is_manifest(params.text_document.uri.as_str()) {
        s.cargo.stale = true;
    }

    s.rebuild_interest();
    Ok(())
}

/// Handle files changing which the client watches, of which a `Cargo.toml`
/// is what makes the declarations cargo packages name worth looking up again.
fn did_change_watched_files(
    s: &mut State<'_>,
    params: lsp::DidChangeWatchedFilesParams,
) -> Result<()> {
    if params
        .changes
        .iter()
        .any(|change| cargo::is_manifest(change.uri.as_str()))
    {
        s.cargo.stale = true;
        s.rebuild_interest();
    }

    Ok(())
}
