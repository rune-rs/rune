use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use because::Context as _;

use crate::alloc::{Vec, VecDeque};
use crate::cli::error::{Error, Message, Result};
use crate::cli::{visitor, Io, SharedFlags};
use crate::compile::FileSourceLoader;
use crate::runtime::unit::UnitLimits;
use crate::runtime::ConstLimits;
use crate::sync::Arc;
use crate::{Context, Diagnostics, Hash, ItemBuf, Options, Source, Sources, Unit};

pub(super) struct Load {
    pub(super) unit: Arc<Unit>,
    pub(super) sources: Sources,
    pub(super) functions: Vec<(Hash, ItemBuf)>,
}

/// Load context and code for a given path
pub(super) fn load(
    io: &mut Io<'_>,
    context: &Context,
    shared: &SharedFlags,
    options: &Options,
    path: &Path,
    declarations: &[PathBuf],
    attribute: visitor::Attribute,
) -> Result<Load> {
    let bytecode_path = path.with_extension("rnc");

    let source =
        Source::from_path(path).with_context(|| Message::CannotReadFile(path.to_path_buf()))?;

    let mut sources = Sources::new();
    sources.insert(source)?;
    super::insert_declarations(&mut sources, declarations)?;

    let constants = ConstLimits::default()
        .with_max_depth(options.max_const_depth)
        .with_max_nodes(options.max_const_size);
    let limits = UnitLimits::default().with_constants(constants);

    let use_cache = options.bytecode && should_cache_be_used(path, &bytecode_path)?;

    // TODO: how do we deal with tests discovery for bytecode loading
    let maybe_unit = if use_cache {
        load_cached_unit(&bytecode_path, &limits)?
    } else {
        None
    };

    let (unit, functions) = match maybe_unit {
        Some(unit) => (unit, Default::default()),
        None => {
            tracing::trace!("building file: {}", path.display());

            let mut diagnostics = if shared.warnings {
                Diagnostics::new()
            } else {
                Diagnostics::without_warnings()
            };

            let mut functions = visitor::FunctionVisitor::new(attribute);
            let mut source_loader = FileSourceLoader::new();

            let result = crate::prepare(&mut sources)
                .with_context(context)
                .with_diagnostics(&mut diagnostics)
                .with_options(options)
                .with_visitor(&mut functions)?
                .with_source_loader(&mut source_loader)
                .build();

            diagnostics.emit(io.stdout, &sources)?;
            let unit = result?;

            if options.bytecode {
                tracing::trace!("serializing cache: {}", bytecode_path.display());
                let bytes = unit.encode(&limits)?;
                let mut file = fs::File::create(&bytecode_path)?;
                file.write_all(&bytes)?;
            }

            (Arc::try_new(unit)?, functions.into_functions())
        }
    };

    Ok(Load {
        unit,
        sources,
        functions,
    })
}

/// Read and decode a cached `.rnc` unit, returning `Ok(None)` when the cache
/// exceeds limits, changed while reading, or fails validation so the caller can
/// rebuild it cleanly.
fn load_cached_unit(path: &Path, limits: &UnitLimits) -> Result<Option<Arc<Unit>>> {
    let file = fs::File::open(path)?;
    let max_file_size = limits.max_bytes().min(limits.max_memory());
    let size = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);

    if size > max_file_size {
        tracing::warn!(
            "Ignoring oversized cache: {} ({size} bytes exceeds limit {max_file_size})",
            path.display(),
        );
        return Ok(None);
    }

    let mut bytes = Vec::try_with_capacity(size)?;
    let limit = u64::try_from(size)
        .ok()
        .and_then(|n| n.checked_add(1))
        .unwrap_or(u64::MAX);
    let mut reader = file.take(limit);
    bytes.try_resize(size, 0)?;

    #[cfg_attr(not(feature = "tracing"), allow(unused_variables))]
    if let Err(error) = reader.read_exact(&mut bytes) {
        tracing::warn!("Failed to read cache: {}: {error}", path.display());
        return Ok(None);
    }

    let mut extra = [0u8; 1];

    if reader.read(&mut extra)? != 0 {
        tracing::warn!("Ignoring cache that grew while reading: {}", path.display(),);
        return Ok(None);
    }

    let decode_limits =
        limits.with_max_memory(limits.max_memory().saturating_sub(bytes.capacity()));

    match Unit::decode(&bytes, &decode_limits) {
        Ok(unit) => {
            tracing::trace!("Using cache: {}", path.display());
            Ok(Some(Arc::try_new(unit)?))
        }
        #[cfg_attr(not(feature = "tracing"), allow(unused_variables))]
        Err(error) => {
            tracing::error!("Failed to deserialize: {}: {error}", path.display());
            Ok(None)
        }
    }
}

/// Test if path `a` is newer than path `b`.
fn should_cache_be_used(source: &Path, cached: &Path) -> io::Result<bool> {
    let source = fs::metadata(source)?;

    let cached = match fs::metadata(cached) {
        Ok(cached) => cached,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };

    Ok(source.modified()? < cached.modified()?)
}

pub(super) fn recurse_paths(
    recursive: bool,
    first: PathBuf,
) -> impl Iterator<Item = Result<PathBuf>> {
    let mut queue = VecDeque::new();
    let mut first = Some(first);

    std::iter::from_fn(move || loop {
        let path = first.take().or_else(|| queue.pop_front())?;

        if !recursive {
            return Some(Ok(path));
        }

        if path.is_file() {
            if path.extension() == Some(OsStr::new("rn")) {
                return Some(Ok(path));
            }

            continue;
        }

        let d = match fs::read_dir(path) {
            Ok(d) => d,
            Err(error) => return Some(Err(Error::from(error))),
        };

        for e in d {
            let e = match e {
                Ok(e) => e,
                Err(error) => return Some(Err(Error::from(error))),
            };

            if let Err(error) = queue.try_push_back(e.path()) {
                return Some(Err(Error::from(error)));
            }
        }
    })
}
