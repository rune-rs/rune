use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use because::Context as _;
use lsp::Uri;
use ropey::{Rope, RopeSlice};
use tokio::sync::Notify;

use crate::alloc::fmt::TryWrite;
use crate::alloc::prelude::*;
use crate::alloc::{self, HashMap, String, Vec};
use crate::ast::{Span, Spanned};
use crate::compile::meta;
use crate::compile::{
    self, CompileVisitor, IndentStyle, LinkerError, Located, Location, MetaError, MetaRef,
    SourceMeta, WithSpan,
};
use crate::diagnostics::{Diagnostic, FatalDiagnosticKind};
use crate::doc::VisitorData;
use crate::item::ComponentRef;
use crate::languageserver::cargo::{self, Metadata};
use crate::languageserver::connection::Outbound;
use crate::languageserver::error::{Message, Result};
use crate::languageserver::Language;
use crate::workspace::{self, WorkspaceError, MANIFEST_FILE};
use crate::{self as rune, Diagnostics};
use crate::{BuildError, Context, Hash, Item, Options, Source, SourceId, Sources, Unit};

#[derive(Default)]
struct Reporter {
    by_url: BTreeMap<Uri, Vec<lsp::Diagnostic>>,
}

impl Reporter {
    /// Ensure that the given URL is being reporter.
    fn ensure(&mut self, url: &Uri) {
        if !self.by_url.contains_key(url) {
            self.by_url.insert(url.clone(), Vec::new());
        }
    }

    /// Get entry for the given URL.
    fn entry(&mut self, url: &Uri) -> &mut Vec<lsp::Diagnostic> {
        self.by_url.entry(url.clone()).or_default()
    }
}

struct Build {
    id_to_url: HashMap<SourceId, Uri>,
    sources: Sources,
    /// If a file is coming from a workspace.
    workspace: bool,
}

impl Build {
    pub(super) fn from_workspace() -> Self {
        Self {
            id_to_url: HashMap::new(),
            sources: Sources::default(),
            workspace: true,
        }
    }

    pub(super) fn from_file() -> Self {
        Self {
            id_to_url: HashMap::new(),
            sources: Sources::default(),
            workspace: false,
        }
    }

    pub(super) fn populate(&mut self, reporter: &mut Reporter) -> Result<()> {
        for id in self.sources.source_ids() {
            let Some(source) = self.sources.get(id) else {
                continue;
            };

            let Some(path) = source.path() else {
                continue;
            };

            let Ok(url) = crate::languageserver::url::from_file_path(path) else {
                continue;
            };

            reporter.ensure(&url);
            self.id_to_url.try_insert(id, url)?;
        }

        Ok(())
    }

    // `Uri` caches parts of itself in cells, but hashes and compares by its
    // string alone.
    #[allow(clippy::mutable_key_type)]
    pub(super) fn visit(&mut self, visited: &mut HashSet<Uri>) {
        for id in self.sources.source_ids() {
            let Some(source) = self.sources.get(id) else {
                continue;
            };

            let Some(path) = source.path() else {
                continue;
            };

            let Ok(url) = crate::languageserver::url::from_file_path(path) else {
                continue;
            };

            visited.insert(url.clone());
        }
    }
}

pub(super) enum StateEncoding {
    Utf8,
    Utf16,
}

impl StateEncoding {
    /// Get line column out of source.
    pub(super) fn source_range(&self, source: &Source, span: Span) -> Result<lsp::Range> {
        let start = self.source_position(source, span.start.into_usize())?;
        let end = self.source_position(source, span.end.into_usize())?;
        Ok(lsp::Range { start, end })
    }

    /// Get line column out of source.
    pub(super) fn source_position(&self, source: &Source, at: usize) -> Result<lsp::Position> {
        // A character is counted in the units the encoding names, the same way
        // round as when one arrives - under `utf-8` that is bytes, and
        // `find_line_column` counts characters, which is what a diagnostic
        // printed for a person wants and not what is sent over the wire.
        let (l, c) = match self {
            StateEncoding::Utf16 => source.find_utf16cu_line_column(at),
            StateEncoding::Utf8 => source.find_utf8_line_column(at),
        };

        Ok(lsp::Position {
            line: u32::try_from(l)?,
            character: u32::try_from(c)?,
        })
    }

    /// How wide `text` is in the units a position is counted in.
    pub(super) fn width(&self, text: &str) -> usize {
        match self {
            StateEncoding::Utf16 => text.chars().map(char::len_utf16).sum(),
            StateEncoding::Utf8 => text.len(),
        }
    }

    /// The position just past the last character of `rope`.
    pub(super) fn rope_end(&self, rope: &Rope) -> Result<lsp::Position> {
        let line = rope.len_lines().saturating_sub(1);

        let character = match rope.get_line(line) {
            Some(last) => match self {
                StateEncoding::Utf16 => last.len_utf16_cu(),
                StateEncoding::Utf8 => last.len_bytes(),
            },
            None => 0,
        };

        Ok(lsp::Position {
            line: u32::try_from(line)?,
            character: u32::try_from(character)?,
        })
    }

    pub(super) fn rope_position(&self, rope: &Rope, pos: lsp::Position) -> Result<usize> {
        /// How much of the line the character counts, not counting whatever
        /// ends it.
        ///
        /// "If the character value is greater than the line length it defaults
        /// back to the line length", which is what the protocol says and what
        /// an editor relies on - without it a column past the end of a line
        /// addresses the next one.
        fn line_extent(line: RopeSlice<'_>, measure: fn(RopeSlice<'_>) -> usize) -> usize {
            let mut end = line.len_chars();

            if line.get_char(end.wrapping_sub(1)) == Some('\n') {
                end -= 1;

                if line.get_char(end.wrapping_sub(1)) == Some('\r') {
                    end -= 1;
                }
            }

            measure(line.slice(..end))
        }

        /// Translate the given lsp::Position, which is in UTF-16 because Microsoft.
        ///
        /// Please go complain here:
        /// <https://github.com/microsoft/language-server-protocol/issues/376>
        fn rope_position_utf16(rope: &Rope, pos: lsp::Position) -> Result<usize> {
            let line = usize::try_from(pos.line)?;
            let character = usize::try_from(pos.character)?;

            let start = rope.try_line_to_char(line)?;
            let slice = rope.get_line(line).context(Message::LineOutOfBounds)?;
            let character = character.min(line_extent(slice, |s| s.len_utf16_cu()));

            // The line has to be measured in the units the character is
            // counted in. Adding a count of UTF-16 code units to a count of
            // characters is only the same thing while everything before it is
            // one code unit, so an emoji anywhere earlier in the document moved
            // every edit after it along by one.
            let start = rope.char_to_utf16_cu(start);
            Ok(rope.try_utf16_cu_to_char(start + character)?)
        }

        fn rope_position_utf8(rope: &Rope, pos: lsp::Position) -> Result<usize> {
            let line = usize::try_from(pos.line)?;
            let character = usize::try_from(pos.character)?;

            let start = rope.try_line_to_byte(line)?;
            let slice = rope.get_line(line).context(Message::LineOutOfBounds)?;
            let character = character.min(line_extent(slice, |s| s.len_bytes()));

            // A character is a byte here, not a character.
            Ok(rope.try_byte_to_char(start + character)?)
        }

        match self {
            StateEncoding::Utf16 => rope_position_utf16(rope, pos),
            StateEncoding::Utf8 => rope_position_utf8(rope, pos),
        }
    }
}

impl fmt::Display for StateEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateEncoding::Utf8 => "utf-8".fmt(f),
            StateEncoding::Utf16 => "utf-16".fmt(f),
        }
    }
}

/// Shared server state.
pub(super) struct State<'a> {
    /// The encoding used for project files.
    pub(super) encoding: StateEncoding,
    /// The output abstraction.
    pub(super) out: Outbound,
    /// Sender to indicate interest in rebuilding the project.
    /// Can be triggered on modification.
    rebuild_notify: &'a Notify,
    /// The rune context to build for.
    context: Context,
    /// Build options.
    options: Options,
    /// Indicate if the server is initialized.
    initialized: bool,
    /// Indicate that the server is stopped.
    stopped: bool,
    /// Sources used in the project.
    pub(super) workspace: Workspace,
    /// The declaration sources bundled by cargo crates.
    pub(super) cargo: Cargo,
}

/// The declaration sources named by the cargo project the server was opened
/// in, through `[package.metadata.rune]`.
pub(super) struct Cargo {
    /// What asks cargo for its metadata.
    metadata: Metadata,
    /// Whether cargo is to be asked again before the next build, which is
    /// the case at startup and when a `Cargo.toml` changes.
    pub(super) stale: bool,
    /// The declaration sources found when cargo was last asked.
    declarations: Vec<PathBuf>,
}

impl<'a> State<'a> {
    /// Construct a new state.
    pub(super) fn new(
        rebuild_notify: &'a Notify,
        context: Context,
        options: Options,
        metadata: Metadata,
    ) -> Self {
        Self {
            encoding: StateEncoding::Utf16,
            out: Outbound::new(),
            rebuild_notify,
            context,
            options,
            initialized: bool::default(),
            stopped: bool::default(),
            workspace: Workspace::default(),
            cargo: Cargo {
                metadata,
                stale: true,
                declarations: Vec::new(),
            },
        }
    }

    /// Mark server as initialized.
    pub(super) fn initialize(&mut self) {
        self.initialized = true;
    }

    /// Test if server is initialized.
    pub(super) fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Mark server as stopped.
    pub(super) fn stop(&mut self) {
        self.stopped = true;
    }

    /// Test if server is stopped.
    pub(super) fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Indicate interest in having the project rebuild.
    ///
    /// Sources that have been modified will be marked as dirty.
    pub(super) fn rebuild_interest(&self) {
        self.rebuild_notify.notify_one();
    }

    /// Find definition at the given uri and LSP position.
    pub(super) fn goto_definition(
        &self,
        uri: &Uri,
        position: lsp::Position,
    ) -> Result<Option<lsp::Location>> {
        let Some(source) = self.workspace.get(uri) else {
            return Ok(None);
        };

        let offset = self.encoding.rope_position(&source.content, position)?;

        let Some(def) = source.find_definition_at(Span::point(offset)) else {
            return Ok(None);
        };

        let url = match def.source.path() {
            Some(path) => crate::languageserver::url::from_file_path(path)?,
            None => uri.clone(),
        };

        let Some(source) = source
            .build_sources
            .as_ref()
            .and_then(|s| s.get(def.source.source_id()))
        else {
            return Ok(None);
        };

        let range = self.encoding.source_range(source, def.source.span())?;

        let location = lsp::Location { uri: url, range };

        tracing::trace!("go to location: {:?}", location);
        Ok(Some(location))
    }

    /// Describe what is at the given uri and LSP position: the signature of
    /// what it names and its documentation, which for a declared item is all
    /// there is of it.
    pub(super) fn hover(&self, uri: &Uri, position: lsp::Position) -> Result<Option<lsp::Hover>> {
        let Some(source) = self.workspace.get(uri) else {
            return Ok(None);
        };

        let offset = self.encoding.rope_position(&source.content, position)?;

        let Some(hash) = source
            .find_definition_at(Span::point(offset))
            .and_then(|def| def.hash)
        else {
            return Ok(None);
        };

        let (Some(docs), Some(data)) = (source.docs.as_deref(), source.get_docs_by_hash(hash))
        else {
            return Ok(None);
        };

        let mut value = String::new();

        let header = match &data.kind {
            Some(meta::Kind::Function { signature, .. }) => Some((
                "fn",
                Some(super::completion::signature_detail(
                    docs,
                    &self.context,
                    signature,
                )?),
            )),
            Some(meta::Kind::Struct { .. } | meta::Kind::Type { .. }) => Some(("struct", None)),
            Some(meta::Kind::Enum { .. }) => Some(("enum", None)),
            Some(meta::Kind::Module) => Some(("mod", None)),
            _ => None,
        };

        if let Some((keyword, signature)) = header {
            write!(value, "```rune\n{keyword} {}", data.item)?;

            if let Some(signature) = signature {
                value.try_push_str(&signature)?;
            }

            value.try_push_str("\n```")?;
        }

        if let Some(docs) = super::completion::doc_lines(&data.docs)? {
            if !value.is_empty() {
                value.try_push_str("\n\n")?;
            }

            value.try_push_str(&docs)?;
        }

        if value.is_empty() {
            return Ok(None);
        }

        Ok(Some(lsp::Hover {
            contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                kind: lsp::MarkupKind::Markdown,
                value: value.into_std(),
            }),
            range: None,
        }))
    }

    /// Find definition at the given uri and LSP position.
    #[tracing::instrument(skip_all)]
    pub(super) fn complete(
        &self,
        uri: &Uri,
        position: lsp::Position,
    ) -> Result<Option<Vec<lsp::CompletionItem>>> {
        let sources = &self.workspace.sources;
        tracing::trace!(uri = ?uri, uri_exists = sources.get(uri).is_some());

        let Some(workspace_source) = sources.get(uri) else {
            return Ok(None);
        };

        let offset = self
            .encoding
            .rope_position(&workspace_source.content, position)?;

        let Some((mut symbol, _start)) = workspace_source.looking_back(offset)? else {
            return Ok(None);
        };

        tracing::trace!(?symbol, start = ?_start);

        if symbol.is_empty() {
            return Ok(None);
        }

        let mut results = Vec::new();

        let can_use_instance_fn: &[_] = &['.'];
        let first_char = symbol.remove(0);
        let symbol = symbol.trim();

        // Where the symbol starts, which is what an edit replacing it covers.
        // Working it out by taking the length of the symbol off the position
        // subtracts a count of bytes from a count of whatever the client counts
        // in, and goes negative when the symbol reaches back past the start of
        // the line - which it does when the nearest thing which delimits one is
        // on an earlier line.
        let start = lsp::Position {
            line: position.line,
            character: position
                .character
                .saturating_sub(u32::try_from(self.encoding.width(symbol))?),
        };

        if let Some(unit) = workspace_source.unit.as_ref() {
            super::completion::complete_for_unit(
                workspace_source,
                unit,
                symbol,
                start,
                position,
                &mut results,
            )?;
        }

        if let Some(docs) = workspace_source.docs.as_deref() {
            super::completion::complete_for_docs(
                docs,
                workspace_source.unit.as_ref(),
                &self.context,
                symbol,
                start,
                position,
                &mut results,
            )?;
        }

        if first_char.is_ascii_alphabetic() || can_use_instance_fn.contains(&first_char) {
            super::completion::complete_native_instance_data(
                &self.context,
                symbol,
                start,
                position,
                &mut results,
            )?;
        } else {
            super::completion::complete_native_loose_data(
                &self.context,
                symbol,
                start,
                position,
                &mut results,
            )?;
        }

        Ok(Some(results))
    }

    /// Format a whole document.
    ///
    /// A document which the formatter cannot lay out - one which does not
    /// parse, or which nests deeper than `max-depth` - is an error, which the
    /// handler answers the request with. Answering with nothing instead looked
    /// to the person asking like the formatter had been run and found nothing
    /// to change.
    pub(super) fn format(
        &mut self,
        uri: &Uri,
        format: &lsp::FormattingOptions,
    ) -> Result<Option<lsp::TextEdit>> {
        let sources = &mut self.workspace.sources;
        tracing::trace!(uri = ?uri.try_to_string()?, uri_exists = sources.get(uri).is_some());

        let Some(s) = sources.get_mut(uri) else {
            return Ok(None);
        };

        let source = s.content.try_to_string()?;

        let mut options = self.options.clone();
        options.fmt.indent = indent_style(format);

        let formatted = layout(&source, is_declaration(uri), &options)?;

        // Only modify if changed
        if source == formatted {
            return Ok(None);
        }

        // The range covers the whole document, ending where it really ends. A
        // position past the end is clamped by most clients, but the protocol
        // does not promise that it is.
        let edit = lsp::TextEdit::new(
            lsp::Range::new(
                lsp::Position::new(0, 0),
                self.encoding.rope_end(&s.content)?,
            ),
            formatted.into_std(),
        );

        Ok(Some(edit))
    }

    /// Format the part of a document which `range` covers.
    ///
    /// What is formatted is what the range holds, so the formatter sees it as
    /// though it were a file of its own and lays it out at the left margin.
    /// Putting it back where it came from therefore keeps the whitespace either
    /// side of it as it was, and indents every line after the first to the
    /// indentation of the line it starts on. Without that, formatting the body
    /// of a function pulled it out to the margin and joined its last line onto
    /// whatever followed the selection.
    pub(super) fn range_format(
        &mut self,
        uri: &Uri,
        range: &lsp::Range,
        format: &lsp::FormattingOptions,
    ) -> Result<Option<lsp::TextEdit>> {
        let sources = &mut self.workspace.sources;
        tracing::trace!(uri = ?uri.try_to_string()?, uri_exists = sources.get(uri).is_some());

        let Some(s) = sources.get_mut(uri) else {
            return Ok(None);
        };

        let start = self.encoding.rope_position(&s.content, range.start)?;
        let end = self.encoding.rope_position(&s.content, range.end)?;

        let Some(slice) = s.content.get_slice(start..end) else {
            return Ok(None);
        };

        let source = slice.try_to_string()?;

        let trimmed = source.trim_start();
        let leading = source.strip_suffix(trimmed).unwrap_or_default();
        let inner = trimmed.trim_end();
        let trailing = trimmed.strip_prefix(inner).unwrap_or_default();

        if inner.is_empty() {
            return Ok(None);
        }

        // The indentation of the line the formatted text starts on, which is
        // the whitespace it follows on that line - either the end of what the
        // range starts with, or what is before the range on its first line.
        let indent = match leading.rsplit_once('\n') {
            Some((_, after)) => after.try_to_owned()?,
            None => {
                let line = s.content.try_char_to_line(start)?;
                let line_start = s.content.try_line_to_char(line)?;

                let Some(before) = s.content.get_slice(line_start..start) else {
                    return Ok(None);
                };

                let mut indent = String::new();

                for c in before
                    .chars()
                    .chain(leading.chars())
                    .take_while(|c| c.is_whitespace())
                {
                    indent.try_push(c)?;
                }

                indent
            }
        };

        let mut options = self.options.clone();
        options.fmt.force_newline = false;
        options.fmt.indent = indent_style(format);

        let formatted = layout(inner, is_declaration(uri), &options)?;

        let mut out = String::new();
        out.try_push_str(leading)?;

        for (n, line) in formatted.split('\n').enumerate() {
            if n > 0 {
                out.try_push('\n')?;

                if !line.is_empty() {
                    out.try_push_str(&indent)?;
                }
            }

            out.try_push_str(line)?;
        }

        out.try_push_str(trailing)?;

        // Only modify if changed
        if source == out {
            return Ok(None);
        }

        let edit = lsp::TextEdit::new(*range, out.into_std());
        Ok(Some(edit))
    }

    /// Rebuild the project.
    #[allow(clippy::mutable_key_type)]
    pub(super) fn rebuild(&mut self) -> Result<()> {
        // Keep track of URLs visited as part of workspace builds.
        let mut visited = HashSet::new();
        // Workspace results.
        let mut workspace_results = Vec::new();
        // Build results.
        let mut script_results = Vec::new();
        // Emitted diagnostics, grouped by URL.
        let mut reporter = Reporter::default();

        self.refresh_cargo()?;

        let manifest_path = match &self.workspace.manifest_path {
            Some((url, path)) => Some((url.clone(), path.try_clone()?)),
            None => self.find_manifest()?,
        };

        if let Some((workspace_url, workspace_path)) = &manifest_path {
            let mut diagnostics = workspace::Diagnostics::default();
            let mut build = Build::from_workspace();

            let result = self.load_workspace(
                workspace_url,
                workspace_path,
                &mut build,
                &mut diagnostics,
                &self.workspace,
            );

            match result {
                Err(error) => {
                    tracing::error!("error loading workspace: {error}");

                    let mut source = core::error::Error::source(&error);

                    while let Some(_error) = source {
                        tracing::error!("caused by: {_error}");
                        source = _error.source();
                    }
                }
                Ok(script_builds) => {
                    for script_build in script_builds {
                        script_results
                            .try_push(self.build_scripts(script_build, Some(&mut visited))?)?;
                    }
                }
            };

            workspace_results.try_push((diagnostics, build))?;
        }

        for (url, source) in &self.workspace.sources {
            if visited.contains(url) {
                tracing::trace!(url = ?url.try_to_string()?, "already populated by workspace");
                continue;
            }

            if !matches!(source.language, Language::Rune) {
                continue;
            }

            tracing::trace!(url = ?url.try_to_string()?, "build plain source");

            let mut build = Build::from_file();

            let input = match crate::languageserver::url::to_file_path(url) {
                Ok(path) => Source::with_path(url.as_str(), source.try_to_string()?, path)?,
                Err(..) => Source::new(url.as_str(), source.try_to_string()?)?,
            };

            build.sources.insert(input)?;

            // What the cargo project declares is compiled beside a loose
            // script too, since a host's scripts are rarely a package of
            // their own.
            for path in &self.cargo.declarations {
                self.insert_declaration(&mut build, path, Some(url))?;
            }

            script_results.try_push(self.build_scripts(build, None)?)?;
        }

        // We need to populate diagnostics for everything we know about, in
        // order to clear errors which might've previously been set.
        for url in self.workspace.removed.drain(..) {
            reporter.ensure(&url);
        }

        for (diagnostics, mut build) in workspace_results {
            build.populate(&mut reporter)?;
            self.emit_workspace(diagnostics, &build, &mut reporter)?;
        }

        for (diagnostics, mut build, source_visitor, doc_visitor, unit) in script_results {
            build.populate(&mut reporter)?;
            self.emit_scripts(diagnostics, &build, &mut reporter)?;

            let sources = Arc::new(build.sources);
            let doc_visitor = Arc::new(doc_visitor);

            for (source_id, value) in source_visitor.into_indexes() {
                let Some(url) = build.id_to_url.get(&source_id) else {
                    continue;
                };

                let Some(source) = self.workspace.sources.get_mut(url) else {
                    continue;
                };

                source.index = value;
                source.build_sources = Some(sources.clone());

                if let Ok(unit) = &unit {
                    source.unit = Some(unit.try_clone()?);
                }

                source.docs = Some(doc_visitor.clone());
            }
        }

        for (url, diagnostics) in reporter.by_url {
            tracing::info!(
                url = ?url.try_to_string()?,
                diagnostics = diagnostics.len(),
                "publishing diagnostics"
            );

            let diagnostics = lsp::PublishDiagnosticsParams {
                uri: url.clone(),
                diagnostics: diagnostics.into_std(),
                version: None,
            };

            self.out
                .notification::<lsp::notification::PublishDiagnostics>(diagnostics)?;
        }

        Ok(())
    }

    /// Try to load workspace.
    fn load_workspace(
        &self,
        url: &Uri,
        path: &Path,
        manifest_build: &mut Build,
        diagnostics: &mut workspace::Diagnostics,
        workspace: &Workspace,
    ) -> Result<Vec<Build>> {
        tracing::info!(url = ?url.try_to_string(), "building workspace");

        let source = match workspace.sources.get(url) {
            Some(source) => source.chunks().try_collect::<String>()?,
            None => match std::fs::read_to_string(path) {
                Ok(source) => String::try_from(source)?,
                Err(error) => {
                    return Err(error).context(Message::Reading(url.try_to_string()?));
                }
            },
        };

        manifest_build
            .sources
            .insert(Source::with_path(url.as_str(), source, path)?)?;

        let mut source_loader = WorkspaceSourceLoader::new(&self.workspace.sources);

        let manifest = workspace::prepare(&mut manifest_build.sources)
            .with_diagnostics(diagnostics)
            .with_source_loader(&mut source_loader)
            .build()?;

        let mut script_builds = Vec::new();

        for p in manifest.find_all(workspace::WorkspaceFilter::All)? {
            let Ok(url) = crate::languageserver::url::from_file_path(&p.found.path) else {
                continue;
            };

            tracing::trace!("Found manifest source: {}", url.as_str());

            let source = match workspace.sources.get(&url) {
                Some(source) => source.chunks().try_collect::<String>()?,
                None => match std::fs::read_to_string(&p.found.path) {
                    Ok(string) => String::try_from(string)?,
                    Err(err) => {
                        let path = p.found.path.display().try_to_string()?;
                        return Err(err).context(Message::Reading(path));
                    }
                },
            };

            let mut build = Build::from_workspace();

            build
                .sources
                .insert(Source::with_path(url.as_str(), source, p.found.path)?)?;

            // The declaration sources of the package and its dependencies,
            // and those the cargo project bundles, are compiled beside each
            // entry point so that what they declare resolves.
            let mut declared = Vec::new();

            for path in &p.package.declarations {
                declared.try_extend(crate::languageserver::url::from_file_path(path).ok())?;
                self.insert_declaration(&mut build, path, None)?;
            }

            for path in &self.cargo.declarations {
                let url = crate::languageserver::url::from_file_path(path);

                if !url.is_ok_and(|url| declared.contains(&url)) {
                    self.insert_declaration(&mut build, path, None)?;
                }
            }

            script_builds.try_push(build)?;
        }

        Ok(script_builds)
    }

    /// Insert the declaration source at `path` into `build`, unless it is
    /// `skip`, which is the source the build is for. One that is open is taken
    /// as the editor has it, and one that cannot be read is logged and left
    /// out.
    fn insert_declaration(&self, build: &mut Build, path: &Path, skip: Option<&Uri>) -> Result<()> {
        let Ok(url) = crate::languageserver::url::from_file_path(path) else {
            return Ok(());
        };

        if skip == Some(&url) {
            return Ok(());
        }

        let source = match self.workspace.sources.get(&url) {
            Some(source) => source.chunks().try_collect::<String>()?,
            None => match std::fs::read_to_string(path) {
                Ok(string) => String::try_from(string)?,
                Err(_error) => {
                    tracing::warn!(path = ?path, "reading declaration source: {_error}");
                    return Ok(());
                }
            },
        };

        build
            .sources
            .insert(Source::with_path(url.as_str(), source, path)?)?;
        Ok(())
    }

    /// Find the manifest of the package an open source is in when the client
    /// named no root holding one, which is the nearest `Rune.toml` above it.
    fn find_manifest(&self) -> Result<Option<(Uri, PathBuf)>> {
        let Some((url, _)) = self.workspace.sources.iter().next() else {
            return Ok(None);
        };

        let Ok(path) = crate::languageserver::url::to_file_path(url) else {
            return Ok(None);
        };

        for dir in path.ancestors().skip(1) {
            let candidate = dir.join(MANIFEST_FILE);

            if candidate.is_file() {
                let url = crate::languageserver::url::from_file_path(&candidate)?;
                return Ok(Some((url, candidate)));
            }
        }

        Ok(None)
    }

    /// Ask cargo again for the declaration sources its packages name, if
    /// that is due. A cargo which is missing or fails is a warning, since a
    /// server which cannot use it is still a server.
    fn refresh_cargo(&mut self) -> Result<()> {
        if !self.cargo.stale || !self.initialized {
            return Ok(());
        }

        let dir = match (&self.workspace.root, self.workspace.sources.keys().next()) {
            (Some(root), _) => root.try_clone()?,
            (None, Some(url)) => match crate::languageserver::url::to_file_path(url) {
                Ok(mut path) => {
                    path.pop();
                    path
                }
                Err(..) => return Ok(()),
            },
            // Nowhere to look from yet, so look again once a source is open.
            (None, None) => return Ok(()),
        };

        self.cargo.stale = false;

        let mut warnings = Vec::new();

        let result = match (self.cargo.metadata)(&dir) {
            Ok(Some(metadata)) => cargo::declarations(&metadata, &mut warnings),
            Ok(None) => Ok(Vec::new()),
            Err(error) => Err(error),
        };

        match result {
            Ok(declarations) => {
                tracing::info!(?declarations, "cargo declarations");
                self.cargo.declarations = declarations;
            }
            Err(error) => {
                self.out.log(
                    lsp::MessageType::WARNING,
                    format_args!("cargo metadata: {error:#}"),
                )?;
            }
        }

        for warning in warnings {
            self.out.log(lsp::MessageType::WARNING, warning)?;
        }

        Ok(())
    }

    fn build_scripts(
        &self,
        mut build: Build,
        built: Option<&mut HashSet<Uri>>,
    ) -> Result<(
        crate::Diagnostics,
        Build,
        Visitor,
        crate::doc::Visitor,
        Result<Unit, BuildError>,
    )> {
        let mut diagnostics = crate::Diagnostics::new();
        let mut source_visitor = Visitor::default();
        let mut doc_visitor = crate::doc::Visitor::new(Item::new())?;

        let mut source_loader = ScriptSourceLoader::new(&self.workspace.sources);

        let mut options = self.options.clone();

        if !build.workspace {
            options.script = true;
        }

        let unit = crate::prepare(&mut build.sources)
            .with_context(&self.context)
            .with_diagnostics(&mut diagnostics)
            .with_options(&options)
            .with_visitor(&mut doc_visitor)?
            .with_visitor(&mut source_visitor)?
            .with_source_loader(&mut source_loader)
            .build();

        if let Some(built) = built {
            build.visit(built);
        }

        Ok((diagnostics, build, source_visitor, doc_visitor, unit))
    }

    /// Emit diagnostics workspace.
    fn emit_workspace(
        &self,
        diagnostics: workspace::Diagnostics,
        build: &Build,
        reporter: &mut Reporter,
    ) -> Result<()> {
        if tracing::enabled!(tracing::Level::TRACE) {
            let _id_to_url = build
                .id_to_url
                .iter()
                .map(|(k, v)| Ok::<_, alloc::Error>((*k, v.try_to_string()?)))
                .try_collect::<alloc::Result<HashMap<_, _>, _>>()??;

            tracing::trace!(id_to_url = ?_id_to_url, "emitting manifest diagnostics");
        }

        for diagnostic in diagnostics.diagnostics() {
            tracing::trace!(?diagnostic, "workspace diagnostic");

            let workspace::Diagnostic::Fatal(f) = diagnostic;
            self.report(build, reporter, f.source_id(), f.error(), to_error)?;
        }

        Ok(())
    }

    /// Emit regular compile diagnostics.
    fn emit_scripts(
        &self,
        diagnostics: crate::Diagnostics,
        build: &Build,
        reporter: &mut Reporter,
    ) -> Result<()> {
        if tracing::enabled!(tracing::Level::TRACE) {
            let _id_to_url = build
                .id_to_url
                .iter()
                .map(|(k, v)| Ok::<_, alloc::Error>((*k, v.try_to_string()?)))
                .try_collect::<alloc::Result<HashMap<_, _>, _>>()??;

            tracing::trace!(id_to_url = ?_id_to_url, "emitting script diagnostics");
        }

        for diagnostic in diagnostics.diagnostics() {
            tracing::trace!(?diagnostic, id_to_url = ?build.id_to_url, "script diagnostic");

            match diagnostic {
                Diagnostic::Fatal(f) => match f.kind() {
                    FatalDiagnosticKind::CompileError(e) => {
                        self.report(build, reporter, f.source_id(), e, to_error)?;
                    }
                    FatalDiagnosticKind::LinkError(e) => match e {
                        LinkerError::MissingFunction { hash, spans } => {
                            for (span, source_id) in spans {
                                let (Some(url), Some(source)) = (
                                    build.id_to_url.get(source_id),
                                    build.sources.get(*source_id),
                                ) else {
                                    continue;
                                };

                                let range = self.encoding.source_range(source, *span)?;

                                let diagnostics = reporter.entry(url);

                                diagnostics.try_push(to_error(
                                    range,
                                    format_args!("Missing function with hash `{hash}`"),
                                )?)?;
                            }
                        }
                    },
                    FatalDiagnosticKind::Custom(e) => {
                        report_without_span(build, reporter, f.source_id(), e, to_error)?;
                    }
                },
                Diagnostic::Warning(e) => {
                    self.report(build, reporter, e.source_id(), e, to_warning)?;
                }
                Diagnostic::Runtime(_) => {}
            }
        }

        Ok(())
    }

    /// Convert the given span and error into an error diagnostic.
    fn report<E, R>(
        &self,
        build: &Build,
        reporter: &mut Reporter,
        source_id: SourceId,
        error: E,
        report: R,
    ) -> Result<()>
    where
        E: fmt::Display,
        E: Spanned,
        R: Fn(lsp::Range, E) -> alloc::Result<lsp::Diagnostic>,
    {
        let span = error.span();

        let (Some(source), Some(url)) = (
            build.sources.get(source_id),
            build.id_to_url.get(&source_id),
        ) else {
            return Ok(());
        };

        let range = self.encoding.source_range(source, span)?;

        let diagnostic = report(range, error)?;
        let diagnostics = reporter.entry(url);

        // A source shared between builds, like the declaration sources of a
        // dependency, is compiled once per entry point and would otherwise
        // have what is wrong with it said as many times.
        if !diagnostics.contains(&diagnostic) {
            diagnostics.try_push(diagnostic)?;
        }

        Ok(())
    }
}

/// A collection of open sources.
#[derive(Default)]
pub(super) struct Workspace {
    /// Found workspace root.
    pub(super) manifest_path: Option<(Uri, PathBuf)>,
    /// The directory the client opened, if it named one.
    pub(super) root: Option<PathBuf>,
    /// Sources that might be modified.
    sources: alloc::BTreeMap<Uri, ServerSource>,
    /// A source that has been removed.
    removed: Vec<Uri>,
}

impl Workspace {
    /// Insert the given source at the given url.
    pub(super) fn insert_source(
        &mut self,
        url: Uri,
        text: String,
        language: Language,
    ) -> alloc::Result<Option<ServerSource>> {
        let source = ServerSource {
            content: Rope::from_str(text.as_str()),
            index: Default::default(),
            build_sources: None,
            language,
            unit: None,
            docs: None,
        };

        Ok(self.sources.try_insert(url, source)?)
    }

    /// Get the source at the given url.
    pub(super) fn get(&self, url: &Uri) -> Option<&ServerSource> {
        self.sources.get(url)
    }

    /// Get the mutable source at the given url.
    pub(super) fn get_mut(&mut self, url: &Uri) -> Option<&mut ServerSource> {
        self.sources.get_mut(url)
    }

    /// Remove the given url as a source.
    pub(super) fn remove(&mut self, url: &Uri) -> Result<()> {
        if self.sources.remove(url).is_some() {
            self.removed.try_push(url.clone())?;
        }

        Ok(())
    }
}

/// A single open source.
pub(super) struct ServerSource {
    /// The content of the current source.
    content: Rope,
    /// Indexes used to answer queries.
    index: Index,
    /// Loaded Rune sources for this source file. Will be present after the
    /// source file has been built.
    build_sources: Option<Arc<Sources>>,
    /// The language of the source.
    language: Language,
    /// The compiled unit
    unit: Option<Unit>,
    /// Comments captured
    docs: Option<Arc<crate::doc::Visitor>>,
}

impl ServerSource {
    /// Find the definition at the given span.
    pub(super) fn find_definition_at(&self, span: Span) -> Option<&Definition> {
        let (found_span, definition) = self.index.definitions.range(..=span).next_back()?;

        if span.start >= found_span.start && span.end <= found_span.end {
            tracing::trace!("found {:?}", definition);
            return Some(definition);
        }

        None
    }

    /// Modify the given lsp range in the file.
    pub(super) fn modify_lsp_range(
        &mut self,
        encoding: &StateEncoding,
        range: lsp::Range,
        content: &str,
    ) -> Result<()> {
        let start = encoding.rope_position(&self.content, range.start)?;
        let end = encoding.rope_position(&self.content, range.end)?;
        self.modify_range(start, end, content)
    }

    /// Modify the full range of the file.
    pub(super) fn modify_lsp_full_range(&mut self, content: &str) -> Result<()> {
        self.modify_range(0, self.content.len_chars(), content)
    }

    fn modify_range(&mut self, start: usize, end: usize, content: &str) -> Result<()> {
        self.content.try_remove(start..end)?;

        if !content.is_empty() {
            self.content.try_insert(start, content)?;
        }

        Ok(())
    }

    /// Iterate over the text chunks in the source.
    pub(super) fn chunks(&self) -> impl Iterator<Item = &str> {
        self.content.chunks()
    }

    /// Returns the best match wordwise when looking back. Note that this will also include the *previous* terminal token.
    pub(crate) fn looking_back(&self, at: usize) -> alloc::Result<Option<(String, usize)>> {
        looking_back(&self.content, at)
    }

    pub(super) fn get_docs_by_hash(&self, hash: crate::Hash) -> Option<&VisitorData> {
        self.docs.as_ref().and_then(|docs| docs.get_by_hash(hash))
    }
}

impl fmt::Display for ServerSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.content)
    }
}

/// The best match wordwise when looking back from `at`.
///
/// `at` is a character index, which is what a position resolves to. What is
/// searched is bytes, and a byte index taken from a character index lands inside
/// a character as soon as the document has one which is wider than a byte -
/// which reads the wrong part of the line, and slicing there is not a mistake
/// which can be recovered from.
pub(super) fn looking_back(content: &Rope, at: usize) -> alloc::Result<Option<(String, usize)>> {
    let len = content.len_chars();
    let offset = content.char_to_byte(at.min(len));
    let (chunk, start_byte, _, _) = content.chunk_at_byte(offset);

    // The set of tokens that delimit symbols. A line ending is one of them:
    // what is being completed is on the line the cursor is on, and without it
    // a line whose text reaches back to a delimiter on an earlier line was
    // taken to be part of the symbol.
    let x: &[_] = &[
        ',', ';', '(', '.', '=', '+', '-', '*', '/', '}', '{', ']', '[', ')', '\n',
    ];

    // Up to and including the character being looked back from, which is where
    // it ends rather than one byte past where it starts.
    let end = content.char_to_byte(at.saturating_add(1).min(len));
    let end_search = end.saturating_sub(start_byte).min(chunk.len());

    let mut search = chunk.get(..end_search).unwrap_or_default();

    // A cursor at the end of a line is on the line ending, which ends the
    // line rather than delimiting what was typed on it. Taken as a delimiter,
    // the symbol was always empty and nothing typed last on a line was ever
    // completed.
    if let Some(rest) = search.strip_suffix('\n') {
        search = rest.strip_suffix('\r').unwrap_or(rest);
    }

    let Some(found) = search.rfind(x) else {
        return Ok(None);
    };

    let found_str = search.get(found..).unwrap_or_default();

    let Some(delimiter) = found_str.chars().next() else {
        return Ok(None);
    };

    // The delimiter is kept, since what asks says what to complete by it, and
    // only what is between it and the symbol is trimmed. Trimming the whole of
    // it lost a line ending, and the first character of the symbol was then
    // taken for the delimiter.
    let mut symbol = String::new();
    symbol.try_push(delimiter)?;
    symbol.try_push_str(
        found_str
            .get(delimiter.len_utf8()..)
            .unwrap_or_default()
            .trim(),
    )?;

    Ok(Some((symbol, start_byte.saturating_add(found))))
}

/// Test if the document at `uri` is a declaration source (`.d.rn`).
fn is_declaration(uri: &Uri) -> bool {
    crate::source::is_declaration_name(uri.path().as_str())
}

/// Lay out `source` with the in-process formatter.
///
/// An error says where in `source` it is, since the person who asked for the
/// document to be formatted sees nothing else of it.
fn layout(source: &str, declaration: bool, options: &Options) -> Result<String> {
    let mut diagnostics = Diagnostics::new();

    match crate::fmt::layout_source_as(
        source,
        SourceId::EMPTY,
        declaration,
        options,
        &mut diagnostics,
    ) {
        Ok(formatted) => Ok(formatted),
        Err(error) => {
            let at = error.span().start.into_usize();
            let before = source.get(..at).unwrap_or(source);
            let line = before.matches('\n').count().saturating_add(1);
            let column = before
                .rsplit('\n')
                .next()
                .map_or(0, |l| l.chars().count())
                .saturating_add(1);
            Err(error).context(Message::Formatting { line, column })
        }
    }
}

/// Convert formatting options from a client request into an indentation style.
fn indent_style(options: &lsp::FormattingOptions) -> IndentStyle {
    if options.insert_spaces {
        // NB: Explicitly saturate to usize::MAX.
        let spaces = usize::try_from(options.tab_size).unwrap_or(usize::MAX);
        IndentStyle::Spaces(spaces)
    } else {
        IndentStyle::Tabs
    }
}

/// Convert the given span and error into an error diagnostic.
fn report_without_span<E, R>(
    build: &Build,
    reporter: &mut Reporter,
    source_id: SourceId,
    error: E,
    report: R,
) -> Result<()>
where
    E: fmt::Display,
    R: Fn(lsp::Range, E) -> alloc::Result<lsp::Diagnostic>,
{
    let Some(url) = build.id_to_url.get(&source_id) else {
        return Ok(());
    };

    let range = lsp::Range::default();
    let diagnostics = reporter.entry(url);
    diagnostics.try_push(report(range, error)?)?;
    Ok(())
}

/// Convert the given span and error into an error diagnostic.
fn to_error<E>(range: lsp::Range, error: E) -> alloc::Result<lsp::Diagnostic>
where
    E: fmt::Display,
{
    display_to_diagnostic(range, error, lsp::DiagnosticSeverity::ERROR)
}

/// Convert the given span and error into a warning diagnostic.
fn to_warning<E>(range: lsp::Range, error: E) -> alloc::Result<lsp::Diagnostic>
where
    E: fmt::Display,
{
    display_to_diagnostic(range, error, lsp::DiagnosticSeverity::WARNING)
}

/// Convert a span and something displayeable into diagnostics.
fn display_to_diagnostic<E>(
    range: lsp::Range,
    error: E,
    severity: lsp::DiagnosticSeverity,
) -> alloc::Result<lsp::Diagnostic>
where
    E: fmt::Display,
{
    Ok(lsp::Diagnostic {
        range,
        severity: Some(severity),
        code: None,
        code_description: None,
        source: None,
        message: error.try_to_string()?.into_std(),
        related_information: None,
        tags: None,
        data: None,
    })
}

#[derive(Default)]
pub(super) struct Index {
    /// Spans mapping to their corresponding definitions.
    definitions: BTreeMap<Span, Definition>,
}

/// A definition source.
#[derive(Debug, TryClone)]
pub(super) enum DefinitionSource {
    /// Only a file source.
    Source(SourceId),
    /// A location definition (source and span).
    Location(Location),
    /// A complete compile source.
    SourceMeta(SourceMeta),
}

impl DefinitionSource {
    fn span(&self) -> Span {
        match self {
            Self::Source(..) => Span::empty(),
            Self::Location(location) => location.span,
            Self::SourceMeta(compile_source) => compile_source.location.span,
        }
    }

    fn source_id(&self) -> SourceId {
        match self {
            Self::Source(source_id) => *source_id,
            Self::Location(location) => location.source_id,
            Self::SourceMeta(compile_source) => compile_source.location.source_id,
        }
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Self::SourceMeta(compile_source) => compile_source.path.as_deref(),
            _ => None,
        }
    }
}

#[derive(Debug, TryClone)]
pub(super) struct Definition {
    /// The kind of the definition.
    pub(super) kind: DefinitionKind,
    /// The id of the source id the definition corresponds to.
    pub(super) source: DefinitionSource,
    /// The hash of the item defined, which is what its documentation is
    /// found by. A local or a module has none.
    pub(super) hash: Option<Hash>,
}

#[derive(Debug, TryClone, Clone, Copy)]
#[try_clone(copy)]
pub(super) enum DefinitionKind {
    /// A unit struct.
    EmptyStruct,
    /// A tuple struct.
    TupleStruct,
    /// A struct.
    Struct,
    /// A unit variant.
    UnitVariant,
    /// A tuple variant.
    TupleVariant,
    /// A struct variant.
    StructVariant,
    /// An enum.
    Enum,
    /// A function.
    Function,
    /// An associated function.
    AssociatedFunction,
    /// A local variable.
    Local,
    /// A module that can be jumped to.
    Module,
}

#[derive(Default)]
struct Visitor {
    indexes: alloc::BTreeMap<SourceId, Index>,
}

impl Visitor {
    /// Convert visitor back into an index.
    pub(super) fn into_indexes(self) -> alloc::BTreeMap<SourceId, Index> {
        self.indexes
    }
}

impl CompileVisitor for Visitor {
    fn visit_meta(&mut self, location: &dyn Located, meta: MetaRef<'_>) -> Result<(), MetaError> {
        let Some(source) = meta.source else {
            return Ok(());
        };

        let kind = match &meta.kind {
            meta::Kind::Struct {
                fields: meta::Fields::Empty,
                enum_hash: Hash::EMPTY,
                ..
            } => DefinitionKind::EmptyStruct,
            meta::Kind::Struct {
                fields: meta::Fields::Unnamed(..),
                enum_hash: Hash::EMPTY,
                ..
            } => DefinitionKind::TupleStruct,
            meta::Kind::Struct {
                fields: meta::Fields::Named(..),
                enum_hash: Hash::EMPTY,
                ..
            } => DefinitionKind::Struct,
            meta::Kind::Struct {
                fields: meta::Fields::Empty,
                ..
            } => DefinitionKind::UnitVariant,
            meta::Kind::Struct {
                fields: meta::Fields::Unnamed(..),
                ..
            } => DefinitionKind::TupleVariant,
            meta::Kind::Struct {
                fields: meta::Fields::Named(..),
                ..
            } => DefinitionKind::StructVariant,
            meta::Kind::Enum { .. } => DefinitionKind::Enum,
            meta::Kind::Function {
                associated: None, ..
            } => DefinitionKind::Function,
            meta::Kind::Function {
                associated: Some(..),
                ..
            } => DefinitionKind::AssociatedFunction,
            _ => return Ok(()),
        };

        let definition = Definition {
            kind,
            source: DefinitionSource::SourceMeta(source.try_clone()?),
            hash: Some(meta.hash),
        };

        let location = location.location();

        let index = self.indexes.entry(location.source_id).or_try_default()?;

        if let Some(_def) = index.definitions.insert(location.span, definition) {
            tracing::warn!("Replaced definition: {:?}", _def.kind);
        }

        Ok(())
    }

    fn visit_variable_use(
        &mut self,
        source_id: SourceId,
        var_span: &dyn Spanned,
        span: &dyn Spanned,
    ) -> Result<(), MetaError> {
        let definition = Definition {
            kind: DefinitionKind::Local,
            source: DefinitionSource::Location(Location::new(source_id, var_span.span())),
            hash: None,
        };

        let index = self.indexes.entry(source_id).or_try_default()?;

        if let Some(_def) = index.definitions.insert(span.span(), definition) {
            tracing::debug!("replaced definition: {:?}", _def.kind);
        }

        Ok(())
    }

    fn visit_mod(&mut self, location: &dyn Located) -> Result<(), MetaError> {
        let location = location.location();

        let definition = Definition {
            kind: DefinitionKind::Module,
            source: DefinitionSource::Source(location.source_id),
            hash: None,
        };

        let index = self.indexes.entry(location.source_id).or_try_default()?;

        if let Some(_def) = index.definitions.insert(location.span, definition) {
            tracing::debug!("replaced definition: {:?}", _def.kind);
        }

        Ok(())
    }
}

struct ScriptSourceLoader<'a> {
    sources: &'a alloc::BTreeMap<Uri, ServerSource>,
    base: compile::FileSourceLoader,
}

impl<'a> ScriptSourceLoader<'a> {
    /// Construct a new source loader.
    pub(super) fn new(sources: &'a alloc::BTreeMap<Uri, ServerSource>) -> Self {
        Self {
            sources,
            base: compile::FileSourceLoader::new(),
        }
    }

    /// Generate a collection of URl candidates.
    fn candidates(
        root: &Path,
        item: &Item,
        span: &dyn Spanned,
    ) -> compile::Result<Option<[(Uri, PathBuf); 2]>> {
        let mut base = root.try_to_owned()?;

        let mut it = item.iter().peekable();
        let mut last = None;

        while let Some(c) = it.next() {
            if it.peek().is_none() {
                let ComponentRef::Str(string) = c else {
                    return Ok(None);
                };

                last = Some(string);
                break;
            }

            let ComponentRef::Str(string) = c else {
                return Ok(None);
            };

            base.push(string);
        }

        let Some(last) = last else {
            return Ok(None);
        };

        let mut a = base.clone();
        a.push(format!("{last}.rn"));

        let mut b = base;
        b.push(last);
        b.push("mod.rn");

        let a_url = crate::languageserver::url::from_file_path(&a)
            .map_err(|error| crate::compile::Error::msg(span, format_args!("{error:#}")))?;
        let b_url = crate::languageserver::url::from_file_path(&b)
            .map_err(|error| crate::compile::Error::msg(span, format_args!("{error:#}")))?;

        Ok(Some([(a_url, a), (b_url, b)]))
    }
}

impl crate::compile::SourceLoader for ScriptSourceLoader<'_> {
    fn load(
        &mut self,
        sources: &Sources,
        root: SourceId,
        item: &Item,
        span: &dyn Spanned,
    ) -> compile::Result<Source> {
        let Some(path) = sources.path(root) else {
            return self.base.load(sources, root, item, span);
        };

        tracing::trace!("load {} (root: {})", item, path.display());

        if let Some(candidates) = Self::candidates(path, item, span)? {
            for (url, path) in candidates {
                if let Some(s) = self.sources.get(&url) {
                    return Ok(Source::with_path(url.as_str(), s.try_to_string()?, path)?);
                }
            }
        }

        self.base.load(sources, root, item, span)
    }
}

struct WorkspaceSourceLoader<'a> {
    sources: &'a alloc::BTreeMap<Uri, ServerSource>,
    base: workspace::FileSourceLoader,
}

impl<'a> WorkspaceSourceLoader<'a> {
    /// Construct a new source loader.
    pub(super) fn new(sources: &'a alloc::BTreeMap<Uri, ServerSource>) -> Self {
        Self {
            sources,
            base: workspace::FileSourceLoader::new(),
        }
    }
}

impl workspace::SourceLoader for WorkspaceSourceLoader<'_> {
    fn load(&mut self, span: Span, path: &Path) -> Result<Source, WorkspaceError> {
        if let Ok(url) = crate::languageserver::url::from_file_path(path) {
            if let Some(s) = self.sources.get(&url) {
                let source = s.try_to_string().with_span(span)?;
                return Ok(Source::with_path(url.as_str(), source, path).with_span(span)?);
            }
        }

        self.base.load(span, path)
    }
}
