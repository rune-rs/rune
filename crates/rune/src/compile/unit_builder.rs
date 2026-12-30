//! A single execution unit in the runestick virtual machine.
//!
//! A unit consists of a sequence of instructions, and lookaside tables for
//! metadata like function locations.

use core::fmt;

use crate::alloc::fmt::TryWrite;
use crate::alloc::prelude::*;
use crate::alloc::{self, try_format, BTreeMap, Box, HashMap, String, Vec};
use crate::ast::{Span, Spanned};
use crate::compile::meta;
use crate::compile::{self, Assembly, AssemblyInst, ErrorKind, Location, Pool, WithSpan};
use crate::hash;
use crate::query::QueryInner;
use crate::runtime::debug::{DebugArgs, DebugGlobal, DebugSignature};
use crate::runtime::inst;
use crate::runtime::unit::Instructions;
use crate::runtime::{
    Address, Call, ConstValueBuf, DebugInfo, DebugInst, Inst, Label, Protocol, Rtti, RttiKind,
    StaticString, Unit, UnitFn,
};
use crate::sync::Arc;
use crate::{Context, Diagnostics, Hash, Item, ItemBuf, SourceId};

/// Errors that can be raised when linking units.
#[derive(Debug)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum LinkerError {
    MissingFunction {
        hash: Hash,
        spans: Vec<(Span, SourceId)>,
    },
}

impl fmt::Display for LinkerError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            LinkerError::MissingFunction { hash, .. } => {
                write!(f, "Missing function with hash {hash}")
            }
        }
    }
}

impl core::error::Error for LinkerError {}

/// Instructions from a single source file.
#[derive(Debug, Default)]
pub(crate) struct UnitBuilder {
    /// Registered re-exports.
    reexports: BTreeMap<Hash, Hash>,
    /// Where functions are located in the collection of instructions.
    functions: hash::Map<UnitFn>,
    /// Function by address.
    functions_rev: BTreeMap<usize, Hash>,
    /// Functions declared by a declaration source, which the host is expected
    /// to provide at run time and which the linker therefore does not require.
    declared: BTreeMap<Hash, ItemBuf>,
    /// A static string.
    static_strings: Vec<Arc<StaticString>>,
    /// Reverse lookup for static strings.
    static_string_rev: HashMap<Hash, usize>,
    /// A static byte string.
    static_bytes: Vec<Vec<u8>>,
    /// Reverse lookup for static byte strings.
    static_bytes_rev: HashMap<Hash, usize>,
    /// Slots used for object keys.
    ///
    /// This is used when an object is used in a pattern match, to avoid having
    /// to send the collection of keys to the virtual machine.
    ///
    /// All keys are sorted with the default string sort.
    static_object_keys: Vec<Arc<[String]>>,
    /// Used to detect duplicates in the collection of static object keys.
    static_object_keys_rev: HashMap<Hash, usize>,
    /// A static string.
    drop_sets: Vec<Arc<[Address]>>,
    /// Reverse lookup for drop sets.
    drop_sets_rev: HashMap<Vec<Address>, usize>,
    /// Jump tables.
    jump_tables: Vec<Arc<[usize]>>,
    /// Reverse lookup for jump tables.
    jump_tables_rev: HashMap<Vec<usize>, usize>,
    /// Runtime type information for types.
    rtti: hash::Map<Arc<Rtti>>,
    /// The current label count.
    label_count: usize,
    /// A collection of required function hashes.
    required_functions: BTreeMap<Hash, Vec<(Span, SourceId)>>,
    /// Debug info if available for unit.
    debug: Option<Box<DebugInfo>>,
    /// Constant values
    constants: hash::Map<ConstValueBuf>,
    /// Hash to identifiers.
    hash_to_ident: BTreeMap<Hash, Box<str>>,
    /// Initializers for static items, indexed by the slot they've been
    /// assigned.
    globals: Vec<Option<ConstValueBuf>>,
    /// Reverse lookup from the type hash of a static item to its slot.
    globals_rev: hash::Map<usize>,
}

impl crate::runtime::LookupRtti for UnitBuilder {
    #[inline]
    fn lookup_rtti(&self, hash: &Hash) -> Option<&Arc<Rtti>> {
        self.rtti.get(hash)
    }
}

impl UnitBuilder {
    /// Construct a new drop set.
    pub(crate) fn drop_set(&mut self) -> DropSet<'_> {
        DropSet {
            builder: self,
            addresses: Vec::new(),
        }
    }

    /// Record a function which a declaration source declared, so that calling
    /// it without the host providing it can name it at run time.
    pub(crate) fn insert_declared(&mut self, hash: Hash, item: &Item) -> alloc::Result<()> {
        self.declared.try_insert(hash, item.try_to_owned()?)?;
        Ok(())
    }

    /// Insert an identifier for debug purposes.
    pub(crate) fn insert_debug_ident(&mut self, ident: &str) -> alloc::Result<()> {
        self.hash_to_ident
            .try_insert(Hash::ident(ident), ident.try_into()?)?;
        Ok(())
    }

    /// Convert into a runtime unit, shedding our build metadata in the process.
    ///
    /// Returns `None` if the builder is still in use.
    pub(crate) fn build(mut self, span: Span, storage: Instructions) -> compile::Result<Unit> {
        if let Some(debug) = &mut self.debug {
            debug.functions_rev = self.functions_rev;
            debug.hash_to_ident = self.hash_to_ident;
            debug.declared = self.declared;
        }

        for (from, to) in self.reexports {
            if let Some(info) = self.functions.get(&to) {
                let info = *info;
                if self
                    .functions
                    .try_insert(from, info)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::FunctionConflictHash { hash: from },
                    ));
                }
                continue;
            }

            if let Some(value) = self.constants.get(&to) {
                let const_value = value.try_clone()?;

                if self
                    .constants
                    .try_insert(from, const_value)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::ConstantConflict { hash: from },
                    ));
                }

                continue;
            }

            return Err(compile::Error::new(
                span,
                ErrorKind::MissingFunctionHash { hash: to },
            ));
        }

        Ok(Unit::new(
            storage,
            self.functions,
            self.static_strings,
            self.static_bytes,
            self.static_object_keys,
            self.drop_sets,
            self.jump_tables,
            self.rtti,
            self.debug,
            self.constants,
            self.globals,
            self.globals_rev,
        ))
    }

    pub(crate) fn insert_const(
        &mut self,
        span: Span,
        hash: Hash,
        value: ConstValueBuf,
    ) -> compile::Result<()> {
        self.constants.try_insert(hash, value).with_span(span)?;
        Ok(())
    }

    /// Build the unit assembled for constant evaluation, keeping debug
    /// information only when `debug_info` is enabled.
    pub(crate) fn into_const_unit(mut self, storage: Instructions, debug_info: bool) -> Unit {
        let debug = if debug_info {
            if let Some(debug) = &mut self.debug {
                debug.functions_rev = self.functions_rev;
                debug.hash_to_ident = self.hash_to_ident;
                debug.declared = self.declared;
            }
            self.debug
        } else {
            None
        };

        Unit::new(
            storage,
            self.functions,
            self.static_strings,
            self.static_bytes,
            self.static_object_keys,
            self.drop_sets,
            self.jump_tables,
            self.rtti,
            debug,
            self.constants,
            self.globals,
            self.globals_rev,
        )
    }

    /// Allocate an internal global slot without recording a hash or debug name.
    pub(crate) fn alloc_global(&mut self, init: Option<ConstValueBuf>) -> alloc::Result<usize> {
        let slot = self.globals.len();
        self.globals.try_push(init)?;
        Ok(slot)
    }

    /// Get the slot assigned to the static item with the given type hash,
    /// allocating a new one if this is the first time we see it.
    ///
    /// Slots are handed out in the order they are requested, so a static which
    /// is used before it is built still ends up with a single stable slot.
    pub(crate) fn global_slot(&mut self, hash: Hash) -> alloc::Result<usize> {
        if let Some(slot) = self.globals_rev.get(&hash).copied() {
            return Ok(slot);
        }

        let slot = self.globals.len();
        self.globals.try_push(None)?;
        self.globals_rev.try_insert(hash, slot)?;
        Ok(slot)
    }

    /// Record the initializer and the debug name for a static item.
    pub(crate) fn insert_global(
        &mut self,
        hash: Hash,
        path: &Item,
        init: Option<ConstValueBuf>,
        debug_info: bool,
    ) -> alloc::Result<usize> {
        let slot = self.global_slot(hash)?;

        if let Some(init) = init {
            self.globals[slot] = Some(init);
        }

        if debug_info {
            let debug = self.debug_mut()?;

            while debug.globals.len() <= slot {
                debug.globals.try_push(DebugGlobal::new(ItemBuf::new()))?;
            }

            debug.globals[slot] = DebugGlobal::new(path.try_to_owned()?);
        }

        Ok(slot)
    }

    /// Insert a static string and return its associated slot that can later be
    /// looked up through [lookup_string][Unit::lookup_string].
    ///
    /// Only uses up space if the static string is unique.
    pub(crate) fn new_static_string(
        &mut self,
        span: &dyn Spanned,
        current: &str,
    ) -> compile::Result<usize> {
        let current = StaticString::new(current)?;
        let hash = current.hash();

        if let Some(existing_slot) = self.static_string_rev.get(&hash).copied() {
            let Some(existing) = self.static_strings.get(existing_slot) else {
                return Err(compile::Error::new(
                    span,
                    ErrorKind::StaticStringMissing {
                        hash,
                        slot: existing_slot,
                    },
                ));
            };

            if ***existing != *current {
                return Err(compile::Error::new(
                    span,
                    ErrorKind::StaticStringHashConflict {
                        hash,
                        current: (*current).try_clone()?,
                        existing: (***existing).try_clone()?,
                    },
                ));
            }

            return Ok(existing_slot);
        }

        let new_slot = self.static_strings.len();
        self.static_strings.try_push(Arc::try_new(current)?)?;
        self.static_string_rev.try_insert(hash, new_slot)?;
        Ok(new_slot)
    }

    /// Insert a static byte string and return its associated slot that can
    /// later be looked up through [lookup_bytes][Unit::lookup_bytes].
    ///
    /// Only uses up space if the static byte string is unique.
    pub(crate) fn new_static_bytes(
        &mut self,
        span: &dyn Spanned,
        current: &[u8],
    ) -> compile::Result<usize> {
        let hash = Hash::static_bytes(current);

        if let Some(existing_slot) = self.static_bytes_rev.get(&hash).copied() {
            let existing = self.static_bytes.get(existing_slot).ok_or_else(|| {
                compile::Error::new(
                    span,
                    ErrorKind::StaticBytesMissing {
                        hash,
                        slot: existing_slot,
                    },
                )
            })?;

            if &**existing != current {
                return Err(compile::Error::new(
                    span,
                    ErrorKind::StaticBytesHashConflict {
                        hash,
                        current: current.try_to_owned()?,
                        existing: existing.try_clone()?,
                    },
                ));
            }

            return Ok(existing_slot);
        }

        let new_slot = self.static_bytes.len();
        self.static_bytes.try_push(current.try_to_owned()?)?;
        self.static_bytes_rev.try_insert(hash, new_slot)?;
        Ok(new_slot)
    }

    /// Insert a new collection of static object keys, or return one already
    /// existing.
    pub(crate) fn new_static_object_keys_iter(
        &mut self,
        span: &dyn Spanned,
        current: impl IntoIterator<Item: AsRef<str>>,
    ) -> compile::Result<usize> {
        let current = current
            .into_iter()
            .map(|s| s.as_ref().try_to_owned())
            .try_collect::<alloc::Result<Box<_>>>()??;

        self.new_static_object_keys(span, current)
    }

    /// Insert a new collection of static object keys, or return one already
    /// existing.
    pub(crate) fn new_static_object_keys(
        &mut self,
        span: &dyn Spanned,
        current: Box<[String]>,
    ) -> compile::Result<usize> {
        let hash = Hash::object_keys(&current[..]);

        if let Some(existing_slot) = self.static_object_keys_rev.get(&hash).copied() {
            let existing = self.static_object_keys.get(existing_slot).ok_or_else(|| {
                compile::Error::new(
                    span,
                    ErrorKind::StaticObjectKeysMissing {
                        hash,
                        slot: existing_slot,
                    },
                )
            })?;

            if **existing != *current {
                return Err(compile::Error::new(
                    span,
                    ErrorKind::StaticObjectKeysHashConflict {
                        hash,
                        current,
                        existing: existing
                            .iter()
                            .try_cloned()
                            .try_collect::<alloc::Result<Box<_>>>()??,
                    },
                ));
            }

            return Ok(existing_slot);
        }

        let new_slot = self.static_object_keys.len();
        self.static_object_keys
            .try_push(Arc::try_from(Vec::from(current))?)?;
        self.static_object_keys_rev.try_insert(hash, new_slot)?;
        Ok(new_slot)
    }

    /// Declare a new struct.
    pub(crate) fn insert_meta(
        &mut self,
        span: &dyn Spanned,
        meta: &meta::Meta,
        pool: &Pool,
        query: &QueryInner,
        debug_info: bool,
    ) -> compile::Result<()> {
        debug_assert_eq! {
            pool.item_type_hash(meta.item_meta.item),
            meta.hash,
        };

        match meta.kind {
            meta::Kind::Type { .. } => {
                let rtti = Arc::try_new(Rtti {
                    kind: RttiKind::Empty,
                    hash: meta.hash,
                    variant_hash: Hash::EMPTY,
                    item: pool.item(meta.item_meta.item).try_to_owned()?,
                    fields: HashMap::default(),
                })?;

                self.constants
                    .try_insert(
                        Hash::associated_function(meta.hash, &Protocol::INTO_TYPE_NAME),
                        ConstValueBuf::try_from(rtti.item.try_to_string()?)?,
                    )
                    .with_span(span)?;

                if self
                    .rtti
                    .try_insert(meta.hash, rtti)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::TypeRttiConflict { hash: meta.hash },
                    ));
                }
            }
            meta::Kind::Struct {
                fields: meta::Fields::Empty,
                enum_hash: Hash::EMPTY,
                ..
            } => {
                let info = UnitFn::EmptyStruct { hash: meta.hash };

                let signature = DebugSignature::new(
                    pool.item(meta.item_meta.item).try_to_owned()?,
                    DebugArgs::EmptyArgs,
                );

                let rtti = Arc::try_new(Rtti {
                    kind: RttiKind::Empty,
                    hash: meta.hash,
                    variant_hash: Hash::EMPTY,
                    item: pool.item(meta.item_meta.item).try_to_owned()?,
                    fields: HashMap::default(),
                })?;

                if self
                    .rtti
                    .try_insert(meta.hash, rtti)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::TypeRttiConflict { hash: meta.hash },
                    ));
                }

                if self
                    .functions
                    .try_insert(meta.hash, info)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::FunctionConflict {
                            existing: signature,
                        },
                    ));
                }

                self.constants
                    .try_insert(
                        Hash::associated_function(meta.hash, &Protocol::INTO_TYPE_NAME),
                        ConstValueBuf::try_from(signature.path.try_to_string()?)?,
                    )
                    .with_span(span)?;

                if debug_info {
                    self.debug_mut()?
                        .functions
                        .try_insert(meta.hash, signature)?;
                }
            }
            meta::Kind::Struct {
                fields: meta::Fields::Empty,
                enum_hash,
                ..
            } => {
                let rtti = Arc::try_new(Rtti {
                    kind: RttiKind::Empty,
                    hash: enum_hash,
                    variant_hash: meta.hash,
                    item: pool.item(meta.item_meta.item).try_to_owned()?,
                    fields: HashMap::default(),
                })?;

                if self
                    .rtti
                    .try_insert(meta.hash, rtti)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::RttiConflict { hash: meta.hash },
                    ));
                }

                let info = UnitFn::EmptyStruct { hash: meta.hash };

                let signature = DebugSignature::new(
                    pool.item(meta.item_meta.item).try_to_owned()?,
                    DebugArgs::EmptyArgs,
                );

                if self
                    .functions
                    .try_insert(meta.hash, info)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::FunctionConflict {
                            existing: signature,
                        },
                    ));
                }

                if debug_info {
                    self.debug_mut()?
                        .functions
                        .try_insert(meta.hash, signature)?;
                }
            }
            meta::Kind::Struct {
                fields: meta::Fields::Unnamed(args),
                enum_hash: Hash::EMPTY,
                ..
            } => {
                let info = UnitFn::TupleStruct {
                    hash: meta.hash,
                    args,
                };

                let signature = DebugSignature::new(
                    pool.item(meta.item_meta.item).try_to_owned()?,
                    DebugArgs::TupleArgs(args),
                );

                let rtti = Arc::try_new(Rtti {
                    kind: RttiKind::Tuple,
                    hash: meta.hash,
                    variant_hash: Hash::EMPTY,
                    item: pool.item(meta.item_meta.item).try_to_owned()?,
                    fields: HashMap::default(),
                })?;

                if self
                    .rtti
                    .try_insert(meta.hash, rtti)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::TypeRttiConflict { hash: meta.hash },
                    ));
                }

                if self
                    .functions
                    .try_insert(meta.hash, info)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::FunctionConflict {
                            existing: signature,
                        },
                    ));
                }

                self.constants
                    .try_insert(
                        Hash::associated_function(meta.hash, &Protocol::INTO_TYPE_NAME),
                        ConstValueBuf::try_from(signature.path.try_to_string()?)?,
                    )
                    .with_span(span)?;

                if debug_info {
                    self.debug_mut()?
                        .functions
                        .try_insert(meta.hash, signature)?;
                }
            }
            meta::Kind::Struct {
                fields: meta::Fields::Unnamed(args),
                enum_hash,
                ..
            } => {
                let rtti = Arc::try_new(Rtti {
                    kind: RttiKind::Tuple,
                    hash: enum_hash,
                    variant_hash: meta.hash,
                    item: pool.item(meta.item_meta.item).try_to_owned()?,
                    fields: HashMap::default(),
                })?;

                if self
                    .rtti
                    .try_insert(meta.hash, rtti)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::RttiConflict { hash: meta.hash },
                    ));
                }

                let info = UnitFn::TupleStruct {
                    hash: meta.hash,
                    args,
                };

                let signature = DebugSignature::new(
                    pool.item(meta.item_meta.item).try_to_owned()?,
                    DebugArgs::TupleArgs(args),
                );

                if self
                    .functions
                    .try_insert(meta.hash, info)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::FunctionConflict {
                            existing: signature,
                        },
                    ));
                }

                if debug_info {
                    self.debug_mut()?
                        .functions
                        .try_insert(meta.hash, signature)?;
                }
            }
            meta::Kind::Struct {
                fields: meta::Fields::Named(ref named),
                enum_hash: Hash::EMPTY,
                ..
            } => {
                let rtti = Arc::try_new(Rtti {
                    kind: RttiKind::Struct,
                    hash: meta.hash,
                    variant_hash: Hash::EMPTY,
                    item: pool.item(meta.item_meta.item).try_to_owned()?,
                    fields: named.to_fields()?,
                })?;

                self.constants
                    .try_insert(
                        Hash::associated_function(meta.hash, &Protocol::INTO_TYPE_NAME),
                        ConstValueBuf::try_from(rtti.item.try_to_string()?)?,
                    )
                    .with_span(span)?;

                if self
                    .rtti
                    .try_insert(meta.hash, rtti)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::TypeRttiConflict { hash: meta.hash },
                    ));
                }
            }
            meta::Kind::Struct {
                fields: meta::Fields::Named(ref named),
                enum_hash,
                ..
            } => {
                let rtti = Arc::try_new(Rtti {
                    kind: RttiKind::Struct,
                    hash: enum_hash,
                    variant_hash: meta.hash,
                    item: pool.item(meta.item_meta.item).try_to_owned()?,
                    fields: named.to_fields()?,
                })?;

                if self
                    .rtti
                    .try_insert(meta.hash, rtti)
                    .with_span(span)?
                    .is_some()
                {
                    return Err(compile::Error::new(
                        span,
                        ErrorKind::RttiConflict { hash: meta.hash },
                    ));
                }
            }
            meta::Kind::Enum { .. } => {
                let name = pool
                    .item(meta.item_meta.item)
                    .try_to_string()
                    .with_span(span)?;

                self.constants
                    .try_insert(
                        Hash::associated_function(meta.hash, &Protocol::INTO_TYPE_NAME),
                        ConstValueBuf::try_from(name)?,
                    )
                    .with_span(span)?;
            }
            meta::Kind::Const => {
                let Some(const_value) = query.get_const_value(meta.hash) else {
                    return Err(compile::Error::msg(
                        span,
                        try_format!("Missing constant for hash {}", meta.hash),
                    ));
                };

                let value = const_value.try_to_owned().with_span(span)?;

                self.constants
                    .try_insert(meta.hash, value)
                    .with_span(span)?;
            }
            meta::Kind::Static => {
                let init = match query.get_static_init(meta.hash) {
                    Some(init) => Some(init.try_to_owned().with_span(span)?),
                    None => None,
                };

                self.insert_global(meta.hash, pool.item(meta.item_meta.item), init, debug_info)
                    .with_span(span)?;
            }
            meta::Kind::Macro => (),
            meta::Kind::AttributeMacro => (),
            meta::Kind::Function { .. } => (),
            meta::Kind::Closure { .. } => (),
            meta::Kind::AsyncBlock { .. } => (),
            meta::Kind::ConstFn => (),
            meta::Kind::Import { .. } => (),
            meta::Kind::Alias { .. } => (),
            meta::Kind::Module => (),
            meta::Kind::Trait => (),
        }

        Ok(())
    }

    /// Construct a new empty assembly associated with the current unit.
    pub(crate) fn new_assembly(&self, location: Location) -> Assembly {
        Assembly::new(location, self.label_count)
    }

    /// Register a new function re-export.
    pub(crate) fn new_function_reexport(
        &mut self,
        location: Location,
        item: &Item,
        target: &Item,
    ) -> compile::Result<()> {
        let hash = Hash::type_hash(item);
        let target = Hash::type_hash(target);

        if self.reexports.try_insert(hash, target)?.is_some() {
            return Err(compile::Error::new(
                location.span,
                ErrorKind::FunctionReExportConflict { hash },
            ));
        }

        Ok(())
    }

    /// Declare a new instance function at the current instruction pointer.
    pub(crate) fn new_function(
        &mut self,
        location: Location,
        item: &Item,
        instance: Option<(Hash, &str)>,
        args: usize,
        captures: Option<usize>,
        assembly: Assembly,
        call: Call,
        debug_args: Box<[Box<str>]>,
        unit_storage: &mut Instructions,
        size: usize,
    ) -> compile::Result<()> {
        tracing::trace!("instance fn: {}", item);

        let offset = unit_storage.offset();

        let info = UnitFn::Offset {
            offset,
            call,
            args,
            captures,
        };
        let signature = DebugSignature::new(item.try_to_owned()?, DebugArgs::Named(debug_args));

        if let Some((type_hash, name)) = instance {
            let instance_fn = Hash::associated_function(type_hash, name);

            if self
                .functions
                .try_insert(instance_fn, info)
                .with_span(location.span)?
                .is_some()
            {
                return Err(compile::Error::new(
                    location.span,
                    ErrorKind::FunctionConflict {
                        existing: signature,
                    },
                ));
            }

            self.debug_mut()?
                .functions
                .try_insert(instance_fn, signature.try_clone()?)?;
        }

        let hash = Hash::type_hash(item);

        if self
            .functions
            .try_insert(hash, info)
            .with_span(location.span)?
            .is_some()
        {
            return Err(compile::Error::new(
                location.span,
                ErrorKind::FunctionConflict {
                    existing: signature,
                },
            ));
        }

        self.constants
            .try_insert(
                Hash::associated_function(hash, &Protocol::INTO_TYPE_NAME),
                ConstValueBuf::try_from(signature.path.try_to_string().with_span(location.span)?)?,
            )
            .with_span(location.span)?;

        self.debug_mut()?.functions.try_insert(hash, signature)?;
        self.functions_rev.try_insert(offset, hash)?;
        self.add_assembly(location, assembly, unit_storage, size, true)?;
        Ok(())
    }

    /// Encode an anonymous constant body into the unit and return its
    /// instruction offset without registering it in the function table.
    pub(crate) fn add_const_body(
        &mut self,
        location: Location,
        assembly: Assembly,
        unit_storage: &mut Instructions,
        size: usize,
        debug: Option<(Hash, DebugSignature)>,
    ) -> compile::Result<usize> {
        let offset = unit_storage.offset();
        let debug_info = if let Some((body_hash, signature)) = debug {
            self.debug_mut()?
                .functions
                .try_insert(body_hash, signature)?;
            self.functions_rev.try_insert(offset, body_hash)?;
            true
        } else {
            false
        };
        self.add_assembly(location, assembly, unit_storage, size, debug_info)?;
        Ok(offset)
    }

    /// Declare a function which only exists inside of the unit built for
    /// constant evaluation, addressed by hash rather than by item.
    pub(crate) fn new_const_function(
        &mut self,
        location: Location,
        hash: Hash,
        args: usize,
        assembly: Assembly,
        unit_storage: &mut Instructions,
        size: usize,
        debug: Option<DebugSignature>,
    ) -> compile::Result<()> {
        let offset = unit_storage.offset();

        let info = UnitFn::Offset {
            offset,
            call: Call::Immediate,
            args,
            captures: None,
        };

        if self
            .functions
            .try_insert(hash, info)
            .with_span(location.span)?
            .is_some()
        {
            return Err(compile::Error::new(
                location.span,
                ErrorKind::FunctionConflictHash { hash },
            ));
        }

        let debug_info = if let Some(signature) = debug {
            self.debug_mut()?.functions.try_insert(hash, signature)?;
            self.functions_rev.try_insert(offset, hash)?;
            true
        } else {
            false
        };

        self.add_assembly(location, assembly, unit_storage, size, debug_info)?;
        Ok(())
    }

    /// Try to link the unit with the context, checking that all necessary
    /// functions are provided.
    ///
    /// This can prevent a number of runtime errors, like missing functions.
    pub(crate) fn link(
        &mut self,
        context: &Context,
        diagnostics: &mut Diagnostics,
    ) -> alloc::Result<()> {
        for (hash, spans) in &self.required_functions {
            // A declared function is provided by the host, which is not
            // necessarily the context being compiled against: a language
            // server or `rune check` has only the declarations to go by.
            if self.functions.get(hash).is_none()
                && context.lookup_function(*hash).is_none()
                && !self.declared.contains_key(hash)
            {
                diagnostics.error(
                    SourceId::empty(),
                    LinkerError::MissingFunction {
                        hash: *hash,
                        spans: spans.try_clone()?,
                    },
                )?;
            }
        }

        Ok(())
    }

    /// Insert and access debug information.
    fn debug_mut(&mut self) -> alloc::Result<&mut DebugInfo> {
        if self.debug.is_none() {
            self.debug = Some(Box::try_new(DebugInfo::default())?);
        }

        Ok(self.debug.as_mut().unwrap())
    }

    /// Optimize recursive calls targeting a function inside this unit.
    fn resolve_raw(&self, raw: inst::Kind) -> inst::Kind {
        match raw {
            inst @ inst::Kind::Call {
                hash,
                addr,
                args,
                out,
            } => {
                if let Some(UnitFn::Offset {
                    offset,
                    call,
                    args: expected,
                    ..
                }) = self.functions.get(&hash)
                {
                    if args == *expected {
                        inst::Kind::CallOffset {
                            offset: *offset,
                            call: *call,
                            addr,
                            args,
                            out,
                        }
                    } else {
                        inst
                    }
                } else {
                    inst
                }
            }
            kind => kind,
        }
    }

    /// Translate the given assembly into instructions.
    fn add_assembly(
        &mut self,
        location: Location,
        assembly: Assembly,
        storage: &mut Instructions,
        size: usize,
        debug_info: bool,
    ) -> compile::Result<()> {
        self.label_count = assembly.label_count;

        storage
            .encode(Inst::new(inst::Kind::Allocate { size }))
            .with_span(location.span)?;

        if debug_info {
            self.required_functions
                .try_extend(assembly.required_functions)?;
        }

        // Compute exact byte offsets for every instruction position so labels
        // can be resolved to direct byte offsets before encoding.
        let mut pos_offsets = Vec::try_with_capacity(assembly.instructions.len() + 1)?;
        let mut cursor = storage.offset();

        for (inst, span) in &assembly.instructions {
            pos_offsets.try_push(cursor)?;

            let len = match inst {
                AssemblyInst::Jump { .. } => Inst::new(inst::Kind::Jump { jump: 0 }).encoded_len(),
                AssemblyInst::JumpIf { addr, .. } => Inst::new(inst::Kind::JumpIf {
                    cond: *addr,
                    jump: 0,
                })
                .encoded_len(),
                AssemblyInst::JumpIfNot { addr, .. } => Inst::new(inst::Kind::JumpIfNot {
                    cond: *addr,
                    jump: 0,
                })
                .encoded_len(),
                AssemblyInst::IterNext { addr, out, .. } => Inst::new(inst::Kind::IterNext {
                    addr: *addr,
                    jump: 0,
                    out: *out,
                })
                .encoded_len(),
                AssemblyInst::IterRangeNext { cur, end, out, .. } => {
                    Inst::new(inst::Kind::IterRangeNext {
                        cur: *cur,
                        end: *end,
                        jump: 0,
                        out: *out,
                    })
                    .encoded_len()
                }
                AssemblyInst::Select { addr, value, .. } => Inst::new(inst::Kind::Select {
                    addr: *addr,
                    table: 0,
                    value: *value,
                })
                .encoded_len(),
                AssemblyInst::Raw { raw } => Inst::new(self.resolve_raw(*raw)).encoded_len(),
            };

            cursor = cursor
                .checked_add(len)
                .ok_or_else(|| compile::Error::msg(*span, "Instruction byte offset overflow"))?;
        }

        pos_offsets.try_push(cursor)?;

        for (offset, (_, labels)) in &assembly.labels {
            let target = pos_offsets
                .get(*offset)
                .copied()
                .ok_or_else(|| compile::Error::msg(location.span, "Label offset out of range"))?;

            for label in labels {
                if label.jump().is_some() {
                    label.set_jump(target);
                }
            }
        }

        for (pos, (inst, span)) in assembly.instructions.into_iter().enumerate() {
            let mut comment = String::new();

            let at = storage.offset();

            let mut labels = Vec::new();

            for label in assembly
                .labels
                .get(&pos)
                .map(|e| e.1.as_slice())
                .unwrap_or_default()
            {
                if debug_info {
                    labels.try_push(label.to_debug_label())?;
                }
            }

            let build_label = |label: Label| {
                label
                    .jump()
                    .ok_or(ErrorKind::MissingLabelLocation {
                        name: label.name,
                        index: label.index,
                    })
                    .with_span(span)
            };

            match inst {
                AssemblyInst::Jump { label } => {
                    if debug_info {
                        write!(comment, "label:{label}")?;
                    }
                    let jump = build_label(label)?;
                    storage
                        .encode(Inst::new(inst::Kind::Jump { jump }))
                        .with_span(span)?;
                }
                AssemblyInst::JumpIf { addr, label } => {
                    if debug_info {
                        write!(comment, "label:{label}")?;
                    }
                    let jump = build_label(label)?;
                    storage
                        .encode(Inst::new(inst::Kind::JumpIf { cond: addr, jump }))
                        .with_span(span)?;
                }
                AssemblyInst::JumpIfNot { addr, label } => {
                    if debug_info {
                        write!(comment, "label:{label}")?;
                    }
                    let jump = build_label(label)?;
                    storage
                        .encode(Inst::new(inst::Kind::JumpIfNot { cond: addr, jump }))
                        .with_span(span)?;
                }
                AssemblyInst::IterNext { addr, label, out } => {
                    if debug_info {
                        write!(comment, "label:{label}")?;
                    }
                    let jump = build_label(label)?;
                    storage
                        .encode(Inst::new(inst::Kind::IterNext { addr, jump, out }))
                        .with_span(span)?;
                }
                AssemblyInst::IterRangeNext {
                    cur,
                    end,
                    label,
                    out,
                } => {
                    if debug_info {
                        write!(comment, "label:{label}")?;
                    }
                    let jump = build_label(label)?;
                    storage
                        .encode(Inst::new(inst::Kind::IterRangeNext {
                            cur,
                            end,
                            jump,
                            out,
                        }))
                        .with_span(span)?;
                }
                AssemblyInst::Select {
                    addr,
                    labels,
                    value,
                } => {
                    let mut jumps = Vec::try_with_capacity(labels.len())?;

                    for label in labels {
                        if debug_info {
                            if !comment.is_empty() {
                                write!(comment, ", ")?;
                            }

                            write!(comment, "label:{label}")?;
                        }

                        jumps.try_push(build_label(label)?)?;
                    }

                    let table = self.new_jump_table(jumps)?;
                    storage
                        .encode(Inst::new(inst::Kind::Select { addr, table, value }))
                        .with_span(span)?;
                }
                AssemblyInst::Raw { raw } => {
                    let kind = self.resolve_raw(raw);
                    storage.encode(Inst::new(kind)).with_span(span)?;
                }
            }

            if debug_info {
                if let Some(c) = assembly.comments.get(&pos) {
                    if !comment.is_empty() {
                        comment.try_push_str("; ")?;
                    }

                    comment.try_push_str(c)?;
                }

                let comment = if comment.is_empty() {
                    None
                } else {
                    Some(comment.try_into()?)
                };

                self.debug_mut()?.instructions.try_insert(
                    at,
                    DebugInst::new(location.source_id, span, comment, labels),
                )?;
            }
        }

        Ok(())
    }

    fn new_jump_table(&mut self, jumps: Vec<usize>) -> alloc::Result<usize> {
        if let Some(&table) = self.jump_tables_rev.get(&jumps) {
            return Ok(table);
        }

        let table = self.jump_tables.len();
        self.jump_tables_rev.try_insert(jumps.try_clone()?, table)?;
        self.jump_tables
            .try_push(Arc::copy_from_slice(&jumps[..])?)?;
        Ok(table)
    }
}

/// A set of addresses that should be dropped.
pub(crate) struct DropSet<'a> {
    builder: &'a mut UnitBuilder,
    addresses: Vec<Address>,
}

impl DropSet<'_> {
    /// Construct a new drop set.
    pub(crate) fn push(&mut self, addr: Address) -> alloc::Result<()> {
        self.addresses.try_push(addr)
    }

    pub(crate) fn finish(self) -> alloc::Result<Option<usize>> {
        if self.addresses.is_empty() {
            return Ok(None);
        }

        if let Some(set) = self.builder.drop_sets_rev.get(&self.addresses) {
            return Ok(Some(*set));
        }

        let set = self.builder.drop_sets.len();

        self.builder
            .drop_sets_rev
            .try_insert(self.addresses.try_clone()?, set)?;
        self.builder
            .drop_sets
            .try_push(Arc::copy_from_slice(&self.addresses[..])?)?;
        Ok(Some(set))
    }
}
