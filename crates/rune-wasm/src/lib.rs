//! <img alt="rune logo" src="https://raw.githubusercontent.com/rune-rs/rune/main/assets/icon.png" />
//! <br>
//! <a href="https://github.com/rune-rs/rune"><img alt="github" src="https://img.shields.io/badge/github-rune--rs/rune-8da0cb?style=for-the-badge&logo=github" height="20"></a>
//! <a href="https://crates.io/crates/rune-wasm"><img alt="crates.io" src="https://img.shields.io/crates/v/rune-wasm.svg?style=for-the-badge&color=fc8d62&logo=rust" height="20"></a>
//! <a href="https://docs.rs/rune-wasm"><img alt="docs.rs" src="https://img.shields.io/badge/docs.rs-rune--wasm-66c2a5?style=for-the-badge&logoColor=white&logo=data:image/svg+xml;base64,PHN2ZyByb2xlPSJpbWciIHhtbG5zPSJodHRwOi8vd3d3LnczLm9yZy8yMDAwL3N2ZyIgdmlld0JveD0iMCAwIDUxMiA1MTIiPjxwYXRoIGZpbGw9IiNmNWY1ZjUiIGQ9Ik00ODguNiAyNTAuMkwzOTIgMjE0VjEwNS41YzAtMTUtOS4zLTI4LjQtMjMuNC0zMy43bC0xMDAtMzcuNWMtOC4xLTMuMS0xNy4xLTMuMS0yNS4zIDBsLTEwMCAzNy41Yy0xNC4xIDUuMy0yMy40IDE4LjctMjMuNCAzMy43VjIxNGwtOTYuNiAzNi4yQzkuMyAyNTUuNSAwIDI2OC45IDAgMjgzLjlWMzk0YzAgMTMuNiA3LjcgMjYuMSAxOS45IDMyLjJsMTAwIDUwYzEwLjEgNS4xIDIyLjEgNS4xIDMyLjIgMGwxMDMuOS01MiAxMDMuOSA1MmMxMC4xIDUuMSAyMi4xIDUuMSAzMi4yIDBsMTAwLTUwYzEyLjItNi4xIDE5LjktMTguNiAxOS45LTMyLjJWMjgzLjljMC0xNS05LjMtMjguNC0yMy40LTMzLjd6TTM1OCAyMTQuOGwtODUgMzEuOXYtNjguMmw4NS0zN3Y3My4zek0xNTQgMTA0LjFsMTAyLTM4LjIgMTAyIDM4LjJ2LjZsLTEwMiA0MS40LTEwMi00MS40di0uNnptODQgMjkxLjFsLTg1IDQyLjV2LTc5LjFsODUtMzguOHY3NS40em0wLTExMmwtMTAyIDQxLjQtMTAyLTQxLjR2LS42bDEwMi0zOC4yIDEwMiAzOC4ydi42em0yNDAgMTEybC04NSA0Mi41di03OS4xbDg1LTM4Ljh2NzUuNHptMC0xMTJsLTEwMiA0MS40LTEwMi00MS40di0uNmwxMDItMzguMiAxMDIgMzguMnYuNnoiPjwvcGF0aD48L3N2Zz4K" height="20"></a>
//! <a href="https://discord.gg/v5AeNkT"><img alt="chat on discord" src="https://img.shields.io/discord/558644981137670144.svg?logo=discord&style=flat-square" height="20"></a>
//! <br>
//! Minimum support: Rust <b>1.100+</b>.
//! <br>
//! <br>
//! <a href="https://rune-rs.github.io"><b>Visit the site 🌐</b></a>
//! &mdash;
//! <a href="https://rune-rs.github.io/book/"><b>Read the book 📖</b></a>
//! <br>
//! <br>
//!
//! A WASM module for the Rune Language, an embeddable dynamic programming language for Rust.
//!
//! <br>
//!
//! ## Usage
//!
//! This is part of the [Rune Language].
//!
//! [Rune Language]: https://rune-rs.github.io

#![allow(clippy::collapsible_match)]
#![allow(clippy::single_match)]
#![allow(clippy::unused_unit)]
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::string_slice,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::unwrap_used
    )
)]

use std::fmt;

use because::Context as _;
use gloo_utils::format::JsValueSerdeExt;
use rune::ast::Spanned;
use rune::compile::LinkerError;
use rune::diagnostics::Diagnostic;
use rune::modules::capture_io::CaptureIo;
use rune::runtime::budget;
use rune::sync::Arc;
use rune::termcolor;
use rune::{Context, ContextError, Options, Vm};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

mod app;
pub mod editor;
mod error;
mod http;
mod icons;
mod listing;
pub mod model;
mod theme;
mod time;

use self::error::{Message, Result};

#[derive(Default, Serialize)]
struct WasmPosition {
    line: u32,
    character: u32,
}

impl From<(usize, usize)> for WasmPosition {
    fn from((line, col): (usize, usize)) -> Self {
        Self {
            line: line as u32,
            character: col as u32,
        }
    }
}

#[derive(Deserialize)]
struct Config {
    /// Budget.
    #[serde(default)]
    budget: Option<usize>,
    /// Compiler options.
    #[serde(default)]
    options: Vec<String>,
    /// Show instructions.
    #[serde(default)]
    instructions: bool,
    /// Show constant-evaluation instructions.
    #[serde(default)]
    const_instructions: bool,
    /// Suppress text warnings.
    #[serde(default)]
    suppress_text_warnings: bool,
}

#[derive(Default)]
struct InstructionsOutput {
    instructions: Option<String>,
    listing: Vec<listing::Row>,
    const_instructions: Option<String>,
    const_listing: Vec<listing::Row>,
}

#[derive(Serialize)]
enum WasmDiagnosticKind {
    #[serde(rename = "error")]
    Error,
    #[serde(rename = "warning")]
    Warning,
}

#[derive(Serialize)]
struct WasmDiagnostic {
    kind: WasmDiagnosticKind,
    #[serde(skip)]
    span: (usize, usize),
    start: WasmPosition,
    end: WasmPosition,
    message: String,
}

#[derive(Serialize)]
pub struct WasmCompileResult {
    error: Option<String>,
    diagnostics_output: Option<String>,
    diagnostics: Vec<WasmDiagnostic>,
    result: Option<String>,
    output: Option<String>,
    instructions: Option<String>,
    listing: Vec<listing::Row>,
    const_instructions: Option<String>,
    const_listing: Vec<listing::Row>,
}

impl WasmCompileResult {
    /// Construct output from compile result.
    fn output(
        io: &CaptureIo,
        result: String,
        diagnostics_output: Option<String>,
        diagnostics: Vec<WasmDiagnostic>,
        output: InstructionsOutput,
    ) -> Self {
        Self {
            error: None,
            diagnostics_output,
            diagnostics,
            result: Some(result),
            output: io.drain_utf8().ok().map(|s| s.into_std()),
            instructions: output.instructions,
            listing: output.listing,
            const_instructions: output.const_instructions,
            const_listing: output.const_listing,
        }
    }

    /// Construct a result from an error.
    fn from_error<E>(
        io: &CaptureIo,
        error: E,
        diagnostics_output: Option<String>,
        diagnostics: Vec<WasmDiagnostic>,
        output: InstructionsOutput,
    ) -> Self
    where
        E: fmt::Display,
    {
        Self {
            error: Some(error.to_string()),
            diagnostics_output,
            diagnostics,
            result: None,
            output: io.drain_utf8().ok().map(|s| s.into_std()),
            instructions: output.instructions,
            listing: output.listing,
            const_instructions: output.const_instructions,
            const_listing: output.const_listing,
        }
    }
}

/// Setup a wasm-compatible context.
fn setup_context(io: &CaptureIo) -> Result<Context, ContextError> {
    let mut context = Context::with_config(false)?;

    context.install(rune::modules::capture_io::module(io)?)?;
    context.install(time::module()?)?;
    context.install(http::module()?)?;
    context.install(rune_modules::json::module(false)?)?;
    context.install(rune_modules::toml::module(false)?)?;
    context.install(rune_modules::toml::ser::module(false)?)?;
    context.install(rune_modules::toml::de::module(false)?)?;
    context.install(rune_modules::rand::module(false)?)?;

    Ok(context)
}

async fn inner_compile(input: String, config: Config, io: &CaptureIo) -> Result<WasmCompileResult> {
    let mut instructions = InstructionsOutput::default();
    let budget = config.budget.unwrap_or(1_000_000);

    let source = rune::Source::new("entry", input).context(Message::AddingSource)?;
    let mut sources = rune::Sources::new();
    let source_id = sources.insert(source).context(Message::AddingSource)?;

    let context = setup_context(io).context(Message::SettingUpContext)?;
    let runtime = context.runtime().context(Message::SettingUpVm)?;
    let runtime = Arc::try_new(runtime).context(Message::SettingUpVm)?;

    let mut options = Options::from_default_env().context(Message::ParsingOptions)?;

    for option in &config.options {
        options
            .parse_option(option)
            .context(Message::ParsingOptions)?;
    }

    let mut d = rune::Diagnostics::new();
    let mut diagnostics = Vec::new();
    let mut const_unit = None;

    let mut build = rune::prepare(&mut sources)
        .with_context(&context)
        .with_diagnostics(&mut d)
        .with_options(&options);

    if config.const_instructions {
        build = build.with_const_unit(&mut const_unit);
    }

    let result = build.build();

    for diagnostic in d.diagnostics() {
        match diagnostic {
            Diagnostic::Fatal(error) => {
                if let Some(source) = sources.get(error.source_id()) {
                    if let Some(error) = error.as_compile_error() {
                        let span = error.span();

                        let start =
                            WasmPosition::from(source.find_line_column(span.start.into_usize()));
                        let end =
                            WasmPosition::from(source.find_line_column(span.end.into_usize()));

                        diagnostics.push(WasmDiagnostic {
                            kind: WasmDiagnosticKind::Error,
                            span: (span.start.into_usize(), span.end.into_usize()),
                            start,
                            end,
                            message: error.to_string(),
                        });

                        continue;
                    }

                    if let Some(error) = error.as_link_error() {
                        match error {
                            LinkerError::MissingFunction { hash, spans } => {
                                for (span, _) in spans {
                                    let start = WasmPosition::from(
                                        source.find_line_column(span.start.into_usize()),
                                    );
                                    let end = WasmPosition::from(
                                        source.find_line_column(span.end.into_usize()),
                                    );

                                    diagnostics.push(WasmDiagnostic {
                                        kind: WasmDiagnosticKind::Error,
                                        span: (span.start.into_usize(), span.end.into_usize()),
                                        start,
                                        end,
                                        message: format!("missing function (hash: {hash})"),
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Diagnostic::Warning(warning) => {
                let span = warning.span();

                if let Some(source) = sources.get(warning.source_id()) {
                    let start =
                        WasmPosition::from(source.find_line_column(span.start.into_usize()));
                    let end = WasmPosition::from(source.find_line_column(span.end.into_usize()));

                    diagnostics.push(WasmDiagnostic {
                        kind: WasmDiagnosticKind::Warning,
                        span: (span.start.into_usize(), span.end.into_usize()),
                        start,
                        end,
                        message: warning.to_string(),
                    });
                }
            }
            _ => {}
        }
    }

    let mut writer = termcolor::Buffer::no_color();

    if !config.suppress_text_warnings {
        d.emit(&mut writer, &sources)
            .context(Message::EmittingDiagnostics)?;
    }

    if config.const_instructions {
        if let Some(const_unit) = &const_unit {
            let mut out = termcolor::Buffer::no_color();
            const_unit
                .emit_instructions(&mut out, &sources, true)
                .context(Message::DumpingInstructions)?;
            let text = diagnostics_output(out).context(Message::ConvertingInstructions)?;
            let rows = listing::rows(const_unit, source_id, &text);
            instructions.const_instructions = Some(text);
            instructions.const_listing = rows;
        } else {
            instructions.const_instructions = Some(String::new());
        }
    }

    let unit = match result {
        Ok(unit) => Arc::try_new(unit).context(Message::SettingUpVm)?,
        Err(error) => {
            return Ok(WasmCompileResult::from_error(
                io,
                error,
                diagnostics_output(writer),
                diagnostics,
                instructions,
            ));
        }
    };

    if config.instructions {
        let mut out = termcolor::Buffer::no_color();
        unit.emit_instructions(&mut out, &sources, true)
            .context(Message::DumpingInstructions)?;
        let text = diagnostics_output(out).context(Message::ConvertingInstructions)?;
        let rows = listing::rows(&unit, source_id, &text);
        instructions.instructions = Some(text);
        instructions.listing = rows;
    }

    let mut vm = Vm::new(runtime, unit);

    let mut execution = match vm.execute(["main"], ()) {
        Ok(execution) => execution,
        Err(error) => {
            error
                .emit(&mut writer, &sources)
                .context(Message::EmittingDiagnostics)?;

            return Ok(WasmCompileResult::from_error(
                io,
                error,
                diagnostics_output(writer),
                diagnostics,
                instructions,
            ));
        }
    };

    let future = budget::with(budget, execution.async_complete());

    let output = match future.await {
        Ok(output) => output,
        Err(error) => {
            let vm = execution.vm();

            let (unit, ip) = match error.first_location() {
                Some(loc) => (&loc.unit, loc.ip),
                None => (execution.unit(), vm.last_ip()),
            };

            // NB: emit diagnostics if debug info is available.
            if let Some(debug) = unit.debug_info() {
                if let Some(inst) = debug.instruction_at(ip) {
                    if let Some(source) = sources.get(inst.source_id) {
                        let start = WasmPosition::from(
                            source.find_line_column(inst.span.start.into_usize()),
                        );

                        let end =
                            WasmPosition::from(source.find_line_column(inst.span.end.into_usize()));

                        diagnostics.push(WasmDiagnostic {
                            kind: WasmDiagnosticKind::Error,
                            span: (inst.span.start.into_usize(), inst.span.end.into_usize()),
                            start,
                            end,
                            message: error.to_string(),
                        });
                    }
                }
            }

            error
                .emit(&mut writer, &sources)
                .context(Message::EmittingDiagnostics)?;

            return Ok(WasmCompileResult::from_error(
                io,
                error,
                diagnostics_output(writer),
                diagnostics,
                instructions,
            ));
        }
    };

    let result = vm.with(|| format!("{output:?}"));

    Ok(WasmCompileResult::output(
        io,
        result,
        diagnostics_output(writer),
        diagnostics,
        instructions,
    ))
}

fn diagnostics_output(writer: termcolor::Buffer) -> Option<String> {
    let mut string = String::from_utf8(writer.into_inner()).ok()?;
    let new_len = string.trim_end().len();
    string.truncate(new_len);
    Some(string)
}

async fn compile_with(input: String, config: Result<Config>) -> WasmCompileResult {
    let io = CaptureIo::new();

    let result = match config {
        Ok(config) => inner_compile(input, config, &io).await,
        Err(error) => Err(error),
    };

    match result {
        Ok(result) => result,
        Err(error) => WasmCompileResult::from_error(
            &io,
            error.playground_text(),
            None,
            Vec::new(),
            InstructionsOutput::default(),
        ),
    }
}

fn to_js<T>(value: &T) -> Result<JsValue, JsError>
where
    T: Serialize,
{
    <JsValue as JsValueSerdeExt>::from_serde(value)
        .context(Message::WritingResult)
        .map_err(|error: error::Error| JsError::new(&error.playground_text()))
}

#[wasm_bindgen]
pub async fn compile(input: String, config: JsValue) -> Result<JsValue, JsError> {
    let config = JsValueSerdeExt::into_serde(&config).context(Message::ReadingConfig);
    let result = compile_with(input, config).await;

    to_js(&result)
}

#[derive(Serialize)]
struct WasmHighlight {
    class: &'static str,
    start: u32,
    end: u32,
}

/// Classify `input` for syntax highlighting, as `{class, start, end}` byte
/// spans which cover it.
#[wasm_bindgen]
pub fn highlight(input: &str) -> Result<JsValue, JsError> {
    let tokens = rune::highlight::highlight(input)
        .map(|tokens| {
            tokens
                .iter()
                .map(|t| WasmHighlight {
                    class: t.class.as_str(),
                    start: t.span.start.into_usize() as u32,
                    end: t.span.end.into_usize() as u32,
                })
                .collect::<std::vec::Vec<_>>()
        })
        .unwrap_or_default();

    to_js(&tokens)
}
