//! Single-pass constant compilation and evaluation.
//!
//! After indexing finishes, every `const`, `const {}`, `static` initializer,
//! and `const fn` is lowered and assembled once into a single immutable
//! [`Unit`]. Every constant evaluation then runs against that shared
//! `Arc<Unit>` using ordinary VM instructions and runtime handlers.
//!
//! Lazy memoization and cycle detection require no special VM opcodes or state:
//! - Each script `const` and `const {}` item allocates two internal global
//!   slots in the const unit: `state_slot` (`0 = uninit`, `1 = evaluating`,
//!   `2 = done`) and `value_slot` (a frozen [`ConstValueBuf`] wrapper). Its
//!   body is encoded as an anonymous function reached via `CallOffset`, wrapped
//!   in a small 0-arg function under the constant's hash so early `return` or
//!   `ReturnUnit` always freezes and caches the result before returning, and
//!   every read materializes a fresh [`Value`] to prevent mutable aliasing.
//! - Internal [`FunctionHandler`]s are registered on a dedicated const-only
//!   [`RuntimeContext`]: [`CONST_CYCLE_HASH`] (raises
//!   [`VmErrorKind::ConstCycle`]), [`CONST_FREEZE_HASH`] / [`CONST_THAW_HASH`]
//!   (freeze and materialize cached constants by value), and
//!   [`MATCH_CONST_HASH`] (reuses [`ConstValue::validate_pattern`] and
//!   [`ConstValue::pattern_eq`] for pattern matching inside const code).
//! - The const [`RuntimeContext`] is constructed only from pure standard
//!   modules (via [`Context::const_eval`]) plus those internal handlers. It
//!   never inherits the compilation [`Context`], preventing host functions or
//!   I/O from running during constant evaluation.
//! - Both `Arc<Unit>` and `Arc<RuntimeContext>` are immutable (`Send + Sync`);
//!   mutable evaluation state lives solely in [`Globals`].

use crate::alloc::prelude::*;
use crate::alloc::{self, Vec};
use crate::ast::{Span, Spanned};
use crate::compile::v2;
use crate::compile::{self, meta, Context, ErrorKind, ItemMeta, Location, UnitBuilder, WithSpan};
use crate::hash_in;
use crate::hir;
use crate::indexing::{self, FunctionAst, Indexed};
use crate::query::{Query, Used};
use crate::runtime::debug::{DebugArgs, DebugSignature};
use crate::runtime::unit::DefaultStorage;
use crate::runtime::{
    budget, inst, Address, Call, ConstValueBuf, FunctionHandler, Globals, Inline, InstValue,
    Memory, Output, Repr, RuntimeContext, Unit, Value, Vm, VmError, VmErrorKind, VmHaltInfo,
};
use crate::sync::Arc;
use crate::{Any, Hash, SourceId};

const CONST_STATE_UNINIT: i64 = 0;
const CONST_STATE_EVALUATING: i64 = 1;
const CONST_STATE_DONE: i64 = 2;

const CONST_CYCLE_HASH: Hash = hash_in!(crate, ::__rune_internal::const_cycle);
const CONST_FREEZE_HASH: Hash = hash_in!(crate, ::__rune_internal::const_freeze);
const CONST_THAW_HASH: Hash = hash_in!(crate, ::__rune_internal::const_thaw);
pub(crate) const MATCH_CONST_HASH: Hash = hash_in!(crate, ::__rune_internal::match_const);

#[derive(Any)]
#[rune(crate, item = ::__rune_internal)]
struct FrozenConst {
    value: ConstValueBuf,
}

enum ConstWork {
    Expr(indexing::ConstExpr),
    Block(indexing::ConstBlock),
    StaticInit(indexing::ConstExpr),
    Fn(indexing::Function),
}

enum EvalKind {
    Const {
        state_slot: usize,
        value_slot: usize,
    },
    Static,
}

/// Lower, assemble, and evaluate every indexed constant item in one pass.
pub(crate) fn build(
    q: &mut Query<'_, '_>,
    const_unit_out: Option<&mut Option<Arc<Unit>>>,
) -> alloc::Result<()> {
    let debug_info = const_unit_out.is_some() && q.options.debug_info;

    if q.inner.indexed_consts.is_empty() {
        return Ok(());
    }

    let const_items = core::mem::take(&mut q.inner.indexed_consts);
    let type_items = core::mem::take(&mut q.inner.indexed_types);

    let mut const_unit_builder = UnitBuilder::default();
    let mut storage = DefaultStorage::default();

    for (location, item) in type_items {
        match q.query_indexed_meta(&location, item, Used::Unused) {
            Ok(Some(meta)) => {
                let location = meta.item_meta.location;

                if let Err(error) = const_unit_builder.insert_meta(
                    &location.span,
                    &meta,
                    q.pool,
                    q.inner,
                    debug_info,
                ) {
                    q.diagnostics.error(location.source_id, error)?;
                }
            }
            // Types already queried during indexing (e.g. types with `impl`
            // blocks defining constants) are already in `q.inner.meta`.
            Ok(None) => {
                if let Some(meta) = q.inner.meta.get(&(item, Hash::EMPTY)).filter(|m| {
                    matches!(m.kind, meta::Kind::Struct { .. } | meta::Kind::Enum { .. })
                }) {
                    let location = meta.item_meta.location;

                    if let Err(error) = const_unit_builder.insert_meta(
                        &location.span,
                        meta,
                        q.pool,
                        q.inner,
                        debug_info,
                    ) {
                        q.diagnostics.error(location.source_id, error)?;
                    }
                }
            }
            Err(error) => {
                q.diagnostics.error(location.source_id, error)?;
            }
        }
    }

    let mut work = Vec::new();
    let mut eval_entries = Vec::new();
    let mut const_state_slots = Vec::new();

    for (location, item) in const_items {
        let entry = match q.remove_indexed(&location, item) {
            Ok(Some(entry)) => entry,
            Ok(None) => continue,
            Err(error) => {
                q.diagnostics.error(location.source_id, error)?;
                continue;
            }
        };

        let item_meta = entry.item_meta;
        let hash = q.pool.item_type_hash(item_meta.item);
        let source = match q.source_meta(&item_meta) {
            Ok(source) => source,
            Err(error) => {
                q.diagnostics
                    .error(item_meta.location.source_id, compile::Error::from(error))?;
                continue;
            }
        };

        let kind = match entry.indexed {
            Indexed::ConstExpr(c) => {
                let state_slot = const_unit_builder.alloc_global(Some(ConstValueBuf::from(
                    Inline::Signed(CONST_STATE_UNINIT),
                )))?;
                let value_slot =
                    const_unit_builder.alloc_global(Some(ConstValueBuf::from(Inline::Unit)))?;

                q.inner.const_items.try_push(item_meta)?;
                const_state_slots.try_push(state_slot)?;
                work.try_push((
                    item_meta,
                    ConstWork::Expr(c),
                    Some((state_slot, value_slot)),
                ))?;
                eval_entries.try_push((
                    item_meta,
                    EvalKind::Const {
                        state_slot,
                        value_slot,
                    },
                ))?;
                meta::Kind::Const
            }
            Indexed::ConstBlock(c) => {
                let state_slot = const_unit_builder.alloc_global(Some(ConstValueBuf::from(
                    Inline::Signed(CONST_STATE_UNINIT),
                )))?;
                let value_slot =
                    const_unit_builder.alloc_global(Some(ConstValueBuf::from(Inline::Unit)))?;

                q.inner.const_items.try_push(item_meta)?;
                const_state_slots.try_push(state_slot)?;
                work.try_push((
                    item_meta,
                    ConstWork::Block(c),
                    Some((state_slot, value_slot)),
                ))?;
                eval_entries.try_push((
                    item_meta,
                    EvalKind::Const {
                        state_slot,
                        value_slot,
                    },
                ))?;
                meta::Kind::Const
            }
            Indexed::Static(s) => {
                let Some(c) = s.init else {
                    continue;
                };

                work.try_push((item_meta, ConstWork::StaticInit(c), None))?;
                eval_entries.try_push((item_meta, EvalKind::Static))?;
                meta::Kind::Static
            }
            Indexed::ConstFn(f) => {
                let fn_clone = f.try_clone()?;
                q.inner.const_items.try_push(item_meta)?;
                q.inner
                    .const_fns
                    .try_insert(item_meta.item, (item_meta, f))?;
                work.try_push((item_meta, ConstWork::Fn(fn_clone), None))?;
                meta::Kind::ConstFn
            }
            _ => continue,
        };

        let meta = meta::Meta {
            context: false,
            hash,
            item_meta,
            kind,
            source: Some(source),
            parameters: Hash::EMPTY,
        };

        if let Err(error) = q.insert_meta(meta).with_span(&item_meta.location.span) {
            q.diagnostics
                .error(item_meta.location.source_id, compile::Error::from(error))?;
        }
    }

    for (item_meta, item_work, slots) in work {
        let source_id = item_meta.location.source_id;
        q.inner.const_building = Some(item_meta.item);
        let result = assemble_item(
            q,
            &mut const_unit_builder,
            &mut storage,
            item_meta,
            item_work,
            slots,
            debug_info,
        );
        q.inner.const_building = None;

        if let Err(error) = result {
            q.diagnostics.error(source_id, error)?;
        }
    }

    if q.diagnostics.has_error() || (eval_entries.is_empty() && const_unit_out.is_none()) {
        return Ok(());
    }

    let unit = Arc::try_new(const_unit_builder.into_const_unit(storage, debug_info))?;

    if let Some(out) = const_unit_out {
        *out = Some(unit.clone());
    }

    if eval_entries.is_empty() {
        return Ok(());
    }
    let runtime = match runtime_context() {
        Ok(runtime) => runtime,
        Err(error) => {
            q.diagnostics.error(SourceId::empty(), error)?;
            return Ok(());
        }
    };
    let globals = Globals::new(unit.clone())?;
    let budget = q.options.const_budget;
    let max_const_depth = q.options.max_depth.min(q.options.max_const_depth);
    let max_const_size = q.options.max_const_size;

    for (item_meta, kind) in eval_entries {
        let hash = q.pool.item_type_hash(item_meta.item);
        let span = item_meta.location.span;
        let source_id = item_meta.location.source_id;

        match kind {
            EvalKind::Const {
                state_slot,
                value_slot,
            } => {
                if !is_const_state(&globals, state_slot, CONST_STATE_DONE) {
                    let mut vm =
                        Vm::new(runtime.clone(), unit.clone()).with_globals(globals.clone());
                    if let Err(error) = budget::with(budget, || vm.call(hash, ())).call() {
                        reset_evaluating_slots(&globals, &const_state_slots);
                        let err = map_vm_error(q, span, budget, error);
                        q.diagnostics.error(source_id, err)?;
                        continue;
                    }
                }

                let Some(frozen_value) = globals.get_at(value_slot) else {
                    q.diagnostics.error(
                        source_id,
                        compile::Error::msg(span, "missing cached constant value"),
                    )?;
                    continue;
                };

                let const_value = match frozen_value.borrow_ref::<FrozenConst>() {
                    Ok(frozen) => frozen.value.try_clone()?,
                    Err(error) => {
                        q.diagnostics.error(
                            source_id,
                            compile::Error::new(span, ErrorKind::from(VmError::from(error))),
                        )?;
                        continue;
                    }
                };

                q.inner
                    .constants
                    .try_insert(hash, const_value.try_clone()?)?;

                if let Err(error) = q.unit.insert_const(span, hash, const_value) {
                    q.diagnostics.error(source_id, error)?;
                }
            }
            EvalKind::Static => {
                let mut vm = Vm::new(runtime.clone(), unit.clone()).with_globals(globals.clone());
                let value = match budget::with(budget, || vm.call(hash, ())).call() {
                    Ok(value) => value,
                    Err(error) => {
                        reset_evaluating_slots(&globals, &const_state_slots);
                        let err = map_vm_error(q, span, budget, error);
                        q.diagnostics.error(source_id, err)?;
                        continue;
                    }
                };

                let const_value = match ConstValueBuf::from_value_ref_with(
                    &value,
                    max_const_depth,
                    max_const_size,
                )
                .with_span(span)
                {
                    Ok(value) => value,
                    Err(error) => {
                        q.diagnostics
                            .error(source_id, compile::Error::from(error))?;
                        continue;
                    }
                };

                q.inner
                    .static_inits
                    .try_insert(hash, const_value.try_clone()?)?;

                let item = q.pool.item(item_meta.item);
                q.unit
                    .insert_global(hash, item, Some(const_value), q.options.debug_info)?;
            }
        }
    }

    Ok(())
}

fn build_runtime_context() -> compile::Result<Arc<RuntimeContext>> {
    let context =
        Context::const_eval().map_err(|error| compile::Error::msg(Span::empty(), error))?;
    let mut runtime = context.runtime()?;

    runtime.insert_function(
        CONST_CYCLE_HASH,
        FunctionHandler::new(|_, _, _, _| Err(VmError::new(VmErrorKind::ConstCycle)))?,
    )?;
    runtime.insert_function(
        CONST_FREEZE_HASH,
        FunctionHandler::new(handle_const_freeze)?,
    )?;
    runtime.insert_function(CONST_THAW_HASH, FunctionHandler::new(handle_const_thaw)?)?;
    runtime.insert_function(MATCH_CONST_HASH, FunctionHandler::new(handle_match_const)?)?;

    Ok(Arc::try_new(runtime)?)
}

#[cfg(feature = "std")]
fn runtime_context() -> compile::Result<Arc<RuntimeContext>> {
    static RUNTIME: std::sync::OnceLock<Arc<RuntimeContext>> = std::sync::OnceLock::new();

    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime.clone());
    }

    let runtime = build_runtime_context()?;
    let _ = RUNTIME.set(runtime.clone());
    Ok(RUNTIME.get().cloned().unwrap_or(runtime))
}

#[cfg(not(feature = "std"))]
fn runtime_context() -> compile::Result<Arc<RuntimeContext>> {
    build_runtime_context()
}

fn is_const_state(globals: &Globals, slot: usize, expected: i64) -> bool {
    matches!(
        globals.get_at(slot).as_ref().map(Value::as_ref),
        Some(Repr::Inline(Inline::Signed(state))) if *state == expected
    )
}

/// Reset any slots left in the `Evaluating` state after a failed evaluation so
/// subsequent evaluations can report the real error instead of a false cycle.
/// Completed (`Done`) entries remain cached.
fn reset_evaluating_slots(globals: &Globals, const_state_slots: &[usize]) {
    for &slot in const_state_slots {
        if is_const_state(globals, slot, CONST_STATE_EVALUATING) {
            let _ = globals.set_at(slot, Value::from(CONST_STATE_UNINIT));
        }
    }
}

fn assemble_item(
    q: &mut Query<'_, '_>,
    unit: &mut UnitBuilder,
    storage: &mut DefaultStorage,
    item_meta: ItemMeta,
    item_work: ConstWork,
    slots: Option<(usize, usize)>,
    debug_info: bool,
) -> compile::Result<()> {
    let location = item_meta.location;
    let hash = q.pool.item_type_hash(item_meta.item);
    let arena = hir::Arena::new();

    match item_work {
        ConstWork::Expr(indexing::ConstExpr::Node(node))
        | ConstWork::StaticInit(indexing::ConstExpr::Node(node)) => {
            let (hir, exprs) = {
                let mut hir_cx = hir::Ctxt::with_const(&arena, q.borrow(), location.source_id)?;
                let hir = node.parse(|p| hir::lowering2::expr(&mut hir_cx, p))?;
                (hir, hir_cx.take_exprs())
            };

            let (fn_debug, body_debug) = if debug_info {
                let item = q.pool.item(item_meta.item).try_to_owned()?;
                let body_debug = if slots.is_some() {
                    let mut body_item = item.try_clone()?;
                    body_item.push("body")?;
                    Some((
                        hash.with_function_parameters(Hash::ident("body")),
                        DebugSignature::new(body_item, DebugArgs::EmptyArgs),
                    ))
                } else {
                    None
                };
                (
                    Some(DebugSignature::new(item, DebugArgs::EmptyArgs)),
                    body_debug,
                )
            } else {
                (None, None)
            };

            assemble_body(
                q,
                unit,
                storage,
                location,
                hash,
                slots,
                fn_debug,
                body_debug,
                &hir,
                &exprs,
                |cx| {
                    v2::assemble::const_expr(cx, &hir)?;
                    Ok(0)
                },
            )
        }
        ConstWork::Block(indexing::ConstBlock::Node(node)) => {
            let (hir, exprs) = {
                let mut hir_cx = hir::Ctxt::with_const(&arena, q.borrow(), location.source_id)?;
                let hir = node.parse(|p| hir::lowering2::block(&mut hir_cx, None, p))?;
                (hir, hir_cx.take_exprs())
            };

            let (fn_debug, body_debug) = if debug_info {
                let item = q.pool.item(item_meta.item).try_to_owned()?;
                let mut body_item = item.try_clone()?;
                body_item.push("body")?;
                (
                    Some(DebugSignature::new(item, DebugArgs::EmptyArgs)),
                    Some((
                        hash.with_function_parameters(Hash::ident("body")),
                        DebugSignature::new(body_item, DebugArgs::EmptyArgs),
                    )),
                )
            } else {
                (None, None)
            };

            assemble_body(
                q,
                unit,
                storage,
                location,
                hash,
                slots,
                fn_debug,
                body_debug,
                &hir,
                &exprs,
                |cx| {
                    v2::assemble::const_block(cx, &hir)?;
                    Ok(0)
                },
            )
        }
        ConstWork::Fn(f) => {
            let args = q.args;
            let fn_debug = if debug_info {
                let debug_args = compile::format_ast_args(q.sources, location, false, &f.args)?;
                let item = q.pool.item(item_meta.item).try_to_owned()?;
                Some(DebugSignature::new(item, DebugArgs::Named(debug_args)))
            } else {
                None
            };
            let (hir, exprs) = {
                let mut hir_cx = hir::Ctxt::with_const(&arena, q.borrow(), location.source_id)?;
                let hir = match &f.ast {
                    FunctionAst::Bare(node) => {
                        node.parse(|p| hir::lowering2::bare(&mut hir_cx, p, args))?
                    }
                    FunctionAst::Node(node, _) => node.parse(|p| {
                        hir::lowering2::item_fn(&mut hir_cx, p, f.impl_item.is_some())
                    })?,
                };
                (hir, hir_cx.take_exprs())
            };

            assemble_body(
                q,
                unit,
                storage,
                location,
                hash,
                None,
                fn_debug,
                None,
                &hir,
                &exprs,
                |cx| {
                    v2::assemble::fn_from_item_fn(cx, &hir)?;
                    Ok(hir.args.len())
                },
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn assemble_body<'hir>(
    q: &mut Query<'_, '_>,
    unit: &mut UnitBuilder,
    storage: &mut DefaultStorage,
    location: Location,
    hash: Hash,
    slots: Option<(usize, usize)>,
    fn_debug: Option<DebugSignature>,
    body_debug: Option<(Hash, DebugSignature)>,
    span: &'hir dyn Spanned,
    exprs: &'hir hir::Exprs<'hir>,
    f: impl FnOnce(&mut v2::Ctxt<'_, 'hir, '_>) -> compile::Result<usize>,
) -> compile::Result<()> {
    let options = q.options;
    let mut asm = unit.new_assembly(location);

    let (args, size) = {
        let mut q = q.with_unit(unit);
        let mut scopes = v2::Scopes::new(location.source_id)?;

        let mut cx = v2::Ctxt {
            source_id: location.source_id,
            q: q.borrow(),
            asm: &mut asm,
            exprs,
            scopes: &mut scopes,
            contexts: try_vec![span],
            breaks: v2::Breaks::new(),
            options,
            select_branches: Vec::new(),
            drop: Vec::new(),
            const_eval: true,
        };

        let args = f(&mut cx)?;
        (args, cx.scopes.size())
    };

    if let Some((state_slot, value_slot)) = slots {
        let body_offset = unit.add_const_body(location, asm, storage, size, body_debug)?;
        let max_const_depth = options.max_depth.min(options.max_const_depth);
        let max_const_size = options.max_const_size;
        let wrapper = build_const_wrapper(
            unit,
            location,
            state_slot,
            value_slot,
            body_offset,
            max_const_depth,
            max_const_size,
        )?;
        unit.new_const_function(location, hash, 0, wrapper, storage, 3, fn_debug)
    } else {
        unit.new_const_function(location, hash, args, asm, storage, size, fn_debug)
    }
}

/// Build the 0-arg memoizing wrapper registered under a script constant's hash.
///
/// The constant body is invoked via `CallOffset` so early `return` or
/// `ReturnUnit` inside the body always returns here, caches its result in
/// `value_slot`, and transitions `state_slot` from `Evaluating` (`1`) to
/// `Done` (`2`).
fn build_const_wrapper(
    unit: &mut UnitBuilder,
    location: Location,
    state_slot: usize,
    value_slot: usize,
    body_offset: usize,
    max_const_depth: usize,
    max_const_size: usize,
) -> compile::Result<compile::Assembly> {
    let span = &location.span;
    let mut asm = unit.new_assembly(location);
    let r0 = Address::new(0);
    let r1 = Address::new(1);
    let r2 = Address::new(2);

    let l_eval = asm.new_label("const_eval");
    let l_cached = asm.new_label("const_cached");
    let l_thaw = asm.new_label("const_thaw");

    asm.push(
        inst::Kind::GlobalGet {
            slot: state_slot,
            out: r0.output(),
        },
        span,
    )?;
    asm.push(
        inst::Kind::EqSigned {
            addr: r0,
            value: CONST_STATE_DONE,
            out: r1.output(),
        },
        span,
    )?;
    asm.jump_if(r1, &l_cached, span)?;

    asm.push(
        inst::Kind::EqSigned {
            addr: r0,
            value: CONST_STATE_EVALUATING,
            out: r1.output(),
        },
        span,
    )?;
    asm.jump_if_not(r1, &l_eval, span)?;

    asm.push(
        inst::Kind::Call {
            hash: CONST_CYCLE_HASH,
            addr: Address::ZERO,
            args: 0,
            out: Output::discard(),
        },
        span,
    )?;

    asm.label(&l_eval)?;
    asm.push(
        inst::Kind::Store {
            value: InstValue::Integer(CONST_STATE_EVALUATING),
            out: r0.output(),
        },
        span,
    )?;
    asm.push(
        inst::Kind::GlobalSet {
            slot: state_slot,
            value: r0,
        },
        span,
    )?;
    asm.push(
        inst::Kind::CallOffset {
            offset: body_offset,
            call: Call::Immediate,
            addr: Address::ZERO,
            args: 0,
            out: r0.output(),
        },
        span,
    )?;
    asm.push(
        inst::Kind::Store {
            value: InstValue::Unsigned(u64::try_from(max_const_depth).unwrap_or(u64::MAX)),
            out: r1.output(),
        },
        span,
    )?;
    asm.push(
        inst::Kind::Store {
            value: InstValue::Unsigned(u64::try_from(max_const_size).unwrap_or(u64::MAX)),
            out: r2.output(),
        },
        span,
    )?;
    asm.push(
        inst::Kind::Call {
            hash: CONST_FREEZE_HASH,
            addr: r0,
            args: 3,
            out: r0.output(),
        },
        span,
    )?;
    asm.push(
        inst::Kind::GlobalSet {
            slot: value_slot,
            value: r0,
        },
        span,
    )?;
    asm.push(
        inst::Kind::Store {
            value: InstValue::Integer(CONST_STATE_DONE),
            out: r1.output(),
        },
        span,
    )?;
    asm.push(
        inst::Kind::GlobalSet {
            slot: state_slot,
            value: r1,
        },
        span,
    )?;
    asm.jump(&l_thaw, span)?;

    asm.label(&l_cached)?;
    asm.push(
        inst::Kind::GlobalGet {
            slot: value_slot,
            out: r0.output(),
        },
        span,
    )?;

    asm.label(&l_thaw)?;
    asm.push(
        inst::Kind::Call {
            hash: CONST_THAW_HASH,
            addr: r0,
            args: 1,
            out: r0.output(),
        },
        span,
    )?;
    asm.push(inst::Kind::Return { addr: r0 }, span)?;

    Ok(asm)
}

fn parse_limit(value: &Value) -> Result<usize, VmError> {
    match value.as_ref() {
        Repr::Inline(Inline::Unsigned(n)) => Ok(usize::try_from(*n).unwrap_or(usize::MAX)),
        _ => Err(VmError::new(VmErrorKind::ExpectedType {
            expected: Inline::Unsigned(0).type_info(),
            actual: value.type_info(),
        })),
    }
}

fn handle_const_freeze(
    memory: &mut dyn Memory,
    addr: Address,
    args: usize,
    out: Output,
) -> Result<(), VmError> {
    let [value, max_depth, max_size] = memory.slice_at(addr, args)? else {
        return Err(VmError::new(VmErrorKind::BadArgumentCount {
            actual: args,
            expected: 3,
        }));
    };

    let max_depth = parse_limit(max_depth)?;
    let max_size = parse_limit(max_size)?;
    let const_value = ConstValueBuf::from_value_ref_with(value, max_depth, max_size)?;
    memory.store(out, Value::new(FrozenConst { value: const_value })?)?;
    Ok(())
}

fn handle_const_thaw(
    memory: &mut dyn Memory,
    addr: Address,
    args: usize,
    out: Output,
) -> Result<(), VmError> {
    let [arg] = memory.slice_at(addr, args)? else {
        return Err(VmError::new(VmErrorKind::BadArgumentCount {
            actual: args,
            expected: 1,
        }));
    };

    let frozen = arg.borrow_ref::<FrozenConst>()?;
    let value = frozen.value.to_value_in_env()?;
    // `out` can alias `addr`, so release the borrow before storing into `out`.
    drop(frozen);
    memory.store(out, value)?;
    Ok(())
}

fn handle_match_const(
    memory: &mut dyn Memory,
    addr: Address,
    args: usize,
    out: Output,
) -> Result<(), VmError> {
    let [actual, expected, max_depth, max_size] = memory.slice_at(addr, args)? else {
        return Err(VmError::new(VmErrorKind::BadArgumentCount {
            actual: args,
            expected: 4,
        }));
    };

    let max_depth = parse_limit(max_depth)?;
    let max_size = parse_limit(max_size)?;
    let expected = ConstValueBuf::from_value_ref_with(expected, max_depth, max_size)?;
    if !expected.validate_pattern_in_env()? {
        return Err(VmError::new(VmErrorKind::UnsupportedConstPattern));
    }

    let matched = match ConstValueBuf::from_value_ref_with(actual, max_depth, max_size) {
        Ok(actual) => expected.pattern_eq(&actual),
        Err(error) => match error.into_vm_error_kind() {
            VmErrorKind::ConstNotSupported { .. }
            | VmErrorKind::MaxConstDepth { .. }
            | VmErrorKind::MaxConstSize { .. } => false,
            kind => return Err(VmError::new(kind)),
        },
    };

    memory.store(out, matched)?;
    Ok(())
}

fn map_vm_error(q: &Query<'_, '_>, span: Span, budget: usize, error: VmError) -> compile::Error {
    match error.into_kind() {
        VmErrorKind::Halted {
            halt: VmHaltInfo::Limited,
        } => compile::Error::new(span, ErrorKind::ConstBudgetExceeded { budget }),
        VmErrorKind::ConstCycle => compile::Error::new(span, ErrorKind::ConstCycle),
        VmErrorKind::UnsupportedConstPattern => {
            compile::Error::msg(span, "Unsupported constant value in pattern")
        }
        VmErrorKind::MissingFunction { hash } => {
            let kind = match q.pool.item_for_hash(hash) {
                Some(item) => match item.try_to_owned() {
                    Ok(item) => ErrorKind::NotConstFn { item },
                    Err(error) => ErrorKind::from(error),
                },
                None => ErrorKind::from(VmError::new(VmErrorKind::MissingFunction { hash })),
            };

            compile::Error::new(span, kind)
        }
        kind => compile::Error::new(span, ErrorKind::from(VmError::new(kind))),
    }
}
