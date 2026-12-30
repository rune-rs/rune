use core::cmp::Ordering;
use core::fmt;
use core::mem::replace;
use core::ptr::NonNull;

use crate::alloc::prelude::*;
use crate::alloc::{self, String};
use crate::hash::{Hash, IntoHash, ToTypeHash};
use crate::modules::{cmp, option, result};
use crate::runtime;
use crate::runtime::object::MAX_SHARED_KEYS;
use crate::sync::Arc;
use crate::ItemBuf;

mod fast;
mod ops;
use self::ops::*;

use super::{
    budget, hint_capacity, inst, Address, AnySequence, Args, Awaited, BorrowMut, Bytes, Call,
    ControlFlow, DynArgs, DynGuardedArgs, Format, FormatSpec, Formatter, FromValue, Function,
    FunctionHandler, Future, Generator, GeneratorState, Globals, GuardedArgs, Inline,
    InstArithmeticOp, InstBitwiseOp, InstOp, InstRange, InstShiftOp, InstTarget, InstValue,
    IntoOutput, Object, Output, OwnedTuple, Pair, Panic, Protocol, ProtocolCaller, Range,
    RangeFrom, RangeFull, RangeInclusive, RangeTo, RangeToInclusive, Repr, RttiKind,
    RuntimeContext, Select, SelectFuture, Stack, StoreError, Stream, Type, TypeHash, TypeInfo,
    TypeOf, Unit, UnitConstContext, UnitFn, Value, Vec, VmDiagnostics, VmDiagnosticsObj, VmError,
    VmErrorKind, VmExecution, VmHalt, VmIntegerRepr, VmOutcome, VmRandom, VmSendExecution,
    Worklist,
};

/// Helper to take a value, replacing the old one with empty.
#[inline(always)]
fn take(value: &mut Value) -> Value {
    replace(value, Value::empty())
}

/// Indicating the kind of isolation that is present for a frame.
#[derive(Debug, Clone, Copy)]
pub enum Isolated {
    /// The frame is isolated, once pop it will cause the execution to complete.
    Isolated,
    /// No isolation is present, the vm will continue executing.
    None,
}

impl Isolated {
    #[inline]
    pub(crate) fn new(value: bool) -> Self {
        if value {
            Self::Isolated
        } else {
            Self::None
        }
    }

    #[inline]
    pub(crate) fn then_some<T>(self, value: T) -> Option<T> {
        match self {
            Self::Isolated => Some(value),
            Self::None => None,
        }
    }
}

impl fmt::Display for Isolated {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Isolated => write!(f, "isolated"),
            Self::None => write!(f, "none"),
        }
    }
}

/// The result from a dynamic call. Indicates if the attempted operation is
/// supported.
#[derive(Debug)]
pub(crate) enum CallResultOnly<T> {
    /// Call successful. Return value is on the stack.
    Ok(T),
    /// Call failed because function was missing so the method is unsupported.
    /// Contains target value.
    Unsupported(Value),
}

/// The result from a dynamic call. Indicates if the attempted operation is
/// supported.
#[derive(Debug)]
pub(crate) enum CallResult<T> {
    /// Call successful. Return value is on the stack.
    Ok(T),
    /// A call frame was pushed onto the virtual machine, which needs to be
    /// advanced to produce the result.
    Frame,
    /// Call failed because function was missing so the method is unsupported.
    /// Contains target value.
    Unsupported(Value),
}

const FIELD_CACHE_LEN: usize = 64;
const FIELD_CACHE_MASK: usize = FIELD_CACHE_LEN - 1;

#[derive(Debug, Clone, Copy)]
struct FieldCacheEntry {
    rtti_ptr: usize,
    slot: u32,
    index: u32,
}

impl FieldCacheEntry {
    const EMPTY: Self = Self {
        rtti_ptr: 0,
        slot: 0,
        index: 0,
    };
}

#[derive(Debug)]
struct FieldCache {
    entries: [FieldCacheEntry; FIELD_CACHE_LEN],
}

impl FieldCache {
    const fn new() -> Self {
        Self {
            entries: [FieldCacheEntry::EMPTY; FIELD_CACHE_LEN],
        }
    }

    fn clear(&mut self) {
        self.entries = [FieldCacheEntry::EMPTY; FIELD_CACHE_LEN];
    }

    #[inline(always)]
    fn slot_index(rtti_ptr: usize, slot: usize) -> usize {
        ((rtti_ptr >> 6) ^ slot) & FIELD_CACHE_MASK
    }

    #[inline(always)]
    fn get(&self, rtti_ptr: usize, slot: usize) -> Option<usize> {
        if rtti_ptr == 0 {
            return None;
        }

        let entry = &self.entries[Self::slot_index(rtti_ptr, slot)];

        if entry.rtti_ptr == rtti_ptr && entry.slot as usize == slot {
            Some(entry.index as usize)
        } else {
            None
        }
    }

    #[inline]
    fn insert(&mut self, rtti_ptr: usize, slot: usize, index: usize) {
        if rtti_ptr == 0 {
            return;
        }

        let (Ok(slot_u32), Ok(index_u32)) = (u32::try_from(slot), u32::try_from(index)) else {
            return;
        };

        self.entries[Self::slot_index(rtti_ptr, slot)] = FieldCacheEntry {
            rtti_ptr,
            slot: slot_u32,
            index: index_u32,
        };
    }
}

const ASSOC_CACHE_LEN: usize = 64;
const ASSOC_CACHE_MASK: usize = ASSOC_CACHE_LEN - 1;

struct AssocCacheEntry {
    type_hash: Hash,
    fn_hash: Hash,
    handler: Option<FunctionHandler>,
}

impl AssocCacheEntry {
    const EMPTY: Self = Self {
        type_hash: Hash::EMPTY,
        fn_hash: Hash::EMPTY,
        handler: None,
    };
}

struct AssocFnCache {
    entries: [AssocCacheEntry; ASSOC_CACHE_LEN],
}

impl core::fmt::Debug for AssocFnCache {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AssocFnCache").finish_non_exhaustive()
    }
}

impl AssocFnCache {
    const fn new() -> Self {
        Self {
            entries: [const { AssocCacheEntry::EMPTY }; ASSOC_CACHE_LEN],
        }
    }

    fn clear(&mut self) {
        self.entries = [const { AssocCacheEntry::EMPTY }; ASSOC_CACHE_LEN];
    }

    #[inline(always)]
    fn slot_index(type_hash: Hash, fn_hash: Hash) -> usize {
        ((type_hash.into_inner() ^ fn_hash.into_inner()) as usize) & ASSOC_CACHE_MASK
    }

    #[inline(always)]
    fn get(&self, type_hash: Hash, fn_hash: Hash) -> Option<&FunctionHandler> {
        let entry = &self.entries[Self::slot_index(type_hash, fn_hash)];

        if entry.type_hash == type_hash && entry.fn_hash == fn_hash {
            entry.handler.as_ref()
        } else {
            None
        }
    }

    #[inline]
    fn insert(&mut self, type_hash: Hash, fn_hash: Hash, handler: FunctionHandler) {
        self.entries[Self::slot_index(type_hash, fn_hash)] = AssocCacheEntry {
            type_hash,
            fn_hash,
            handler: Some(handler),
        };
    }
}

/// A stack which references variables indirectly from a slab.
#[derive(Debug)]
pub struct Vm {
    /// Context associated with virtual machine.
    context: Arc<RuntimeContext>,
    /// Unit associated with virtual machine.
    unit: Arc<Unit>,
    /// The current instruction pointer.
    ip: usize,
    /// Whether the active `Vm::run` call has diagnostics attached.
    has_diagnostics: bool,
    /// The current stack.
    stack: Stack,
    /// Frames relative to the stack.
    call_frames: alloc::Vec<CallFrame>,
    /// Storage for static items declared by the unit.
    globals: Globals,
    /// What the hashing done by scripts is keyed with.
    random: VmRandom,
    /// The values which are waiting to be taken apart.
    ///
    /// The machine keeps this for as long as it lives, so that the memory it
    /// grows to hold what it is handed is grown once rather than for every
    /// value it takes apart - see [`Work::dismantle`].
    worklist: Worklist,
    /// Direct-mapped cache of `(rtti_ptr, string_slot) -> field_index`.
    field_cache: FieldCache,
    /// Direct-mapped cache of `(type_hash, method_hash) -> FunctionHandler`.
    assoc_cache: AssocFnCache,
}

impl Vm {
    /// Construct a new virtual machine.
    ///
    /// Constructing a virtual machine is a cheap constant-time operation.
    ///
    /// See [`unit_mut`] and [`context_mut`] documentation for information on
    /// how to re-use existing [`Vm`]'s.
    ///
    /// # Hashing
    ///
    /// The hashing done by scripts is seeded with randomness provided by the
    /// operating system, which makes it hard to come up with keys that collide
    /// on purpose. This needs the `std` feature. Without it the machine still
    /// works, but hashes are predictable, so a host which has a source of
    /// randomness of its own should pass a seed to [`with_seed`].
    ///
    /// Re-using a machine does not start its random state over, so every map it
    /// constructs is still keyed differently.
    ///
    /// [`unit_mut`]: Vm::unit_mut
    /// [`context_mut`]: Vm::context_mut
    /// [`with_seed`]: Vm::with_seed
    pub const fn new(context: Arc<RuntimeContext>, unit: Arc<Unit>) -> Self {
        Self::with_stack(context, unit, Stack::new())
    }

    /// Construct a new virtual machine with a custom stack.
    ///
    /// The virtual machine starts out without any storage for static items. If
    /// the unit declares any, use [`with_globals`] to configure it.
    ///
    /// Hashing is seeded as described in [`Vm::new`], so it is predictable
    /// without the `std` feature unless a seed is passed to [`with_seed`].
    ///
    /// [`with_globals`]: Vm::with_globals
    /// [`with_seed`]: Vm::with_seed
    pub const fn with_stack(context: Arc<RuntimeContext>, unit: Arc<Unit>, stack: Stack) -> Self {
        Self {
            context,
            unit,
            ip: 0,
            has_diagnostics: false,
            stack,
            call_frames: alloc::Vec::new(),
            globals: Globals::empty(),
            random: VmRandom::new(),
            worklist: Worklist::new(),
            field_cache: FieldCache::new(),
            assoc_cache: AssocFnCache::new(),
        }
    }

    /// Write a value into the given output, taking the value which was there
    /// apart over the machine's own worklist.
    #[inline(always)]
    pub(crate) fn store<O>(&mut self, out: Output, o: O) -> Result<(), StoreError<O::Error>>
    where
        O: IntoOutput,
    {
        self.stack.store_with(out, o, &mut self.worklist)
    }

    #[inline(always)]
    fn store_inline(&mut self, out: Output, inline: Inline) -> Result<(), super::StackError> {
        self.stack.store_inline(out, inline, &mut self.worklist)
    }

    /// How much the machine's worklist has grown, which it keeps rather than
    /// growing one for every value it takes apart.
    #[cfg(all(test, not(miri)))]
    pub(crate) fn worklist_capacity(&self) -> usize {
        self.worklist.capacity()
    }

    /// Truncate the stack at the given address, taking the values which are
    /// discarded apart over the machine's own worklist.
    #[inline(always)]
    pub(crate) fn dismantle_to(&mut self, addr: Address) {
        self.stack.dismantle_to(addr, &mut self.worklist);
    }

    /// Clear the stack, taking the values it held apart over the machine's own
    /// worklist.
    #[inline(always)]
    pub(crate) fn dismantle_clear(&mut self) {
        self.stack.dismantle_clear(&mut self.worklist);
    }

    /// Configure the storage used for static items declared by the unit.
    ///
    /// The storage is a handle, so the caller can hold on to a clone of it in
    /// order to read and write static items while this virtual machine runs.
    ///
    /// See [`Globals`] for an example.
    #[inline]
    pub fn with_globals(mut self, globals: Globals) -> Self {
        self.globals = globals;
        self
    }

    /// Seed the hashing done by scripts with the given number, making it
    /// reproducible.
    ///
    /// This decides what `std::ops::hash` returns and the order in which an
    /// `Object`, `HashMap` or `HashSet` is iterated. Two machines with the same
    /// seed which do the same things agree on both, as long as they run the same
    /// build of Rune. By default every machine is seeded randomly, see
    /// [`Vm::new`].
    ///
    /// An [`Object`] is keyed when the first entry is inserted into it. One which
    /// the host fills while no machine is running, such as one deserialized from
    /// JSON, has random keys which the seed does not decide. Use [`Vm::with`] to
    /// fill it as part of the machine.
    ///
    /// Use this before the machine has run. The machines and functions it has
    /// already produced keep the state they have.
    ///
    /// # Security
    ///
    /// Anyone who knows the seed can come up with keys which collide, and if a
    /// script puts those in a map or an object then every operation on it takes
    /// time linear in its size. That time is spent inside of a native function,
    /// so it is not charged to the [budget]. Only use a seed which is known if
    /// the input is trusted. If what is missing is a source of randomness,
    /// generate a seed per machine and keep it secret.
    ///
    /// [budget]: crate::runtime::budget
    ///
    /// # Examples
    ///
    /// ```
    /// use rune::{Context, Vm};
    /// use rune::sync::Arc;
    ///
    /// let context = Context::with_default_modules()?;
    /// let runtime = Arc::try_new(context.runtime()?)?;
    ///
    /// let mut sources = rune::sources! {
    ///     entry => {
    ///         pub fn main() {
    ///             std::ops::hash("Hello World")
    ///         }
    ///     }
    /// };
    ///
    /// let unit = rune::prepare(&mut sources).with_context(&context).build()?;
    /// let unit = Arc::try_new(unit)?;
    ///
    /// let mut a = Vm::new(runtime.clone(), unit.clone()).with_seed(42);
    /// let mut b = Vm::new(runtime, unit).with_seed(42);
    ///
    /// let a: u64 = rune::from_value(a.call(["main"], ())?)?;
    /// let b: u64 = rune::from_value(b.call(["main"], ())?)?;
    /// assert_eq!(a, b);
    /// # Ok::<_, rune::support::Error>(())
    /// ```
    #[inline]
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.random = VmRandom::seeded(seed);
        self
    }

    /// Use a fixed seed for the hashing done by scripts.
    ///
    /// This is the same as calling [`with_seed`] with zero, and the security
    /// considerations described there apply: the seed is known to everyone.
    ///
    /// [`with_seed`]: Vm::with_seed
    #[inline]
    pub fn without_randomness(self) -> Self {
        self.with_seed(0)
    }

    /// Replace the random state, which is how a machine shares the one it has
    /// with the machines it gives rise to.
    #[inline]
    pub(crate) fn with_random(mut self, random: VmRandom) -> Self {
        self.random = random;
        self
    }

    #[inline]
    pub(crate) fn random(&self) -> &VmRandom {
        &self.random
    }

    /// Construct a vm with a default empty [RuntimeContext]. This is useful
    /// when the [Unit] was constructed with an empty
    /// [Context][crate::compile::Context].
    pub fn without_runtime(unit: Arc<Unit>) -> alloc::Result<Self> {
        Ok(Self::new(Arc::try_new(RuntimeContext::default())?, unit))
    }

    /// Test if the virtual machine is the same context and unit as specified.
    pub fn is_same(&self, context: &Arc<RuntimeContext>, unit: &Arc<Unit>) -> bool {
        Arc::ptr_eq(&self.context, context) && Arc::ptr_eq(&self.unit, unit)
    }

    /// Test if the virtual machine is the same context.
    pub fn is_same_context(&self, context: &Arc<RuntimeContext>) -> bool {
        Arc::ptr_eq(&self.context, context)
    }

    /// Test if the virtual machine is the same context.
    pub fn is_same_unit(&self, unit: &Arc<Unit>) -> bool {
        Arc::ptr_eq(&self.unit, unit)
    }

    /// Test if the virtual machine uses the same static item storage.
    pub fn is_same_globals(&self, globals: &Globals) -> bool {
        self.globals.is_same(globals)
    }

    /// Access the storage for static items declared by the unit.
    #[inline]
    pub fn globals(&self) -> &Globals {
        &self.globals
    }

    /// Access the storage for static items declared by the unit mutably.
    ///
    /// Note that this can be used to swap out the [`Globals`] of a running vm,
    /// in the same way [`unit_mut`] swaps out the [`Unit`].
    ///
    /// [`unit_mut`]: Vm::unit_mut
    #[inline]
    pub fn globals_mut(&mut self) -> &mut Globals {
        &mut self.globals
    }

    /// Set  the current instruction pointer.
    #[inline]
    pub fn set_ip(&mut self, ip: usize) {
        self.ip = ip;
    }

    /// Get the stack.
    #[inline]
    pub fn call_frames(&self) -> &[CallFrame] {
        &self.call_frames
    }

    /// Get the stack.
    #[inline]
    pub fn stack(&self) -> &Stack {
        &self.stack
    }

    /// Get the stack mutably.
    #[inline]
    pub fn stack_mut(&mut self) -> &mut Stack {
        &mut self.stack
    }

    /// Access the context related to the virtual machine mutably.
    ///
    /// Note that this can be used to swap out the [`RuntimeContext`] associated
    /// with the running vm. Note that this is only necessary if the underlying
    /// [`Context`] is different or has been modified. In contrast to
    /// constructing a [`new`] vm, this allows for amortised re-use of any
    /// allocations.
    ///
    /// After doing this, it's important to call [`clear`] to clean up any
    /// residual state.
    ///
    /// [`clear`]: Vm::clear
    /// [`Context`]: crate::Context
    /// [`new`]: Vm::new
    #[inline]
    pub fn context_mut(&mut self) -> &mut Arc<RuntimeContext> {
        self.assoc_cache.clear();
        &mut self.context
    }

    /// Access the context related to the virtual machine.
    #[inline]
    pub fn context(&self) -> &Arc<RuntimeContext> {
        &self.context
    }

    /// Access the underlying unit of the virtual machine mutably.
    ///
    /// Note that this can be used to swap out the [`Unit`] of execution in the
    /// running vm. In contrast to constructing a [`new`] vm, this allows for
    /// amortised re-use of any allocations.
    ///
    /// After doing this, it's important to call [`clear`] to clean up any
    /// residual state.
    ///
    /// [`clear`]: Vm::clear
    /// [`new`]: Vm::new
    #[inline]
    pub fn unit_mut(&mut self) -> &mut Arc<Unit> {
        self.field_cache.clear();
        self.assoc_cache.clear();
        &mut self.unit
    }

    /// Access the underlying unit of the virtual machine.
    #[inline]
    pub fn unit(&self) -> &Arc<Unit> {
        &self.unit
    }

    /// Access the current instruction pointer.
    #[inline]
    pub fn ip(&self) -> usize {
        self.ip
    }

    /// Access the last instruction that was executed.
    #[inline]
    pub fn last_ip(&self) -> usize {
        self.unit.instruction_before(self.ip).unwrap_or(self.ip)
    }

    /// Reset this virtual machine, freeing all memory used.
    pub fn clear(&mut self) {
        self.ip = 0;
        self.stack.clear();
        self.call_frames.clear();
        self.field_cache.clear();
        self.assoc_cache.clear();
    }

    /// Look up a function in the virtual machine by its name.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use rune::sync::Arc;
    /// use rune::{Context, Unit, Vm};
    ///
    /// let mut sources = rune::sources! {
    ///     entry => {
    ///         pub fn max(a, b) {
    ///             if a > b {
    ///                 a
    ///             } else {
    ///                 b
    ///             }
    ///         }
    ///     }
    /// };
    ///
    /// let context = Context::with_default_modules()?;
    /// let runtime = Arc::try_new(context.runtime()?)?;
    ///
    /// let unit = rune::prepare(&mut sources).build()?;
    /// let unit = Arc::try_new(unit)?;
    ///
    /// let vm = Vm::new(runtime, unit);
    ///
    /// // Looking up an item from the source.
    /// let dynamic_max = vm.lookup_function(["max"])?;
    ///
    /// let value = dynamic_max.call::<i64>((10, 20))?;
    /// assert_eq!(value, 20);
    ///
    /// // Building an item buffer to lookup an `::std` item.
    /// let item = rune::item!(::std::i64::max);
    /// let max = vm.lookup_function(item)?;
    ///
    /// let value = max.call::<i64>((10, 20))?;
    /// assert_eq!(value, 20);
    /// # Ok::<_, rune::support::Error>(())
    /// ```
    pub fn lookup_function<N>(&self, name: N) -> Result<Function, VmError>
    where
        N: ToTypeHash,
    {
        Ok(self.lookup_function_by_hash(name.to_type_hash())?)
    }

    /// Convert into an execution.
    pub(crate) fn into_execution(self) -> VmExecution<Self> {
        VmExecution::new(self)
    }

    /// Run the given vm to completion.
    ///
    /// # Errors
    ///
    /// If any non-completing outcomes like yielding or awaiting are
    /// encountered, this will error.
    pub fn complete(self) -> Result<Value, VmError> {
        self.into_execution().complete()
    }

    /// Run the given vm to completion with support for async functions.
    pub async fn async_complete(self) -> Result<Value, VmError> {
        self.into_execution().resume().await?.into_complete()
    }

    /// Call the function identified by the given name.
    ///
    /// Computing the function hash from the name can be a bit costly, so it's
    /// worth noting that it can be precalculated:
    ///
    /// ```
    /// use rune::Hash;
    ///
    /// let name = Hash::type_hash(["main"]);
    /// ```
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use rune::sync::Arc;
    /// use rune::{Context, Unit, Vm};
    ///
    /// let unit = Arc::try_new(Unit::default())?;
    /// let mut vm = Vm::without_runtime(unit)?;
    ///
    /// let output = vm.execute(["main"], (33i64,))?.complete()?;
    /// let output: i64 = rune::from_value(output)?;
    ///
    /// println!("output: {}", output);
    /// # Ok::<_, rune::support::Error>(())
    /// ```
    ///
    /// You can use a `Vec<Value>` to provide a variadic collection of
    /// arguments.
    ///
    /// ```no_run
    /// use rune::sync::Arc;
    /// use rune::{Context, Unit, Vm};
    ///
    /// // Normally the unit would be created by compiling some source,
    /// // and since this one is empty it won't do anything.
    /// let unit = Arc::try_new(Unit::default())?;
    /// let mut vm = Vm::without_runtime(unit)?;
    ///
    /// let mut args = Vec::new();
    /// args.push(rune::to_value(1u32)?);
    /// args.push(rune::to_value(String::from("Hello World"))?);
    ///
    /// let output = vm.execute(["main"], args)?.complete()?;
    /// let output: i64 = rune::from_value(output)?;
    ///
    /// println!("output: {}", output);
    /// # Ok::<_, rune::support::Error>(())
    /// ```
    pub fn execute(
        &mut self,
        name: impl ToTypeHash,
        args: impl Args,
    ) -> Result<VmExecution<&mut Self>, VmError> {
        self.set_entrypoint(name, args.count())?;
        args.into_stack(&mut self.stack)?;
        // Set up so that `VmExecution::into_owned`, which cannot fail, has
        // something to share.
        self.random.source()?;
        Ok(VmExecution::new(self))
    }

    /// An `execute` variant that returns an execution which implements
    /// [`Send`], allowing it to be sent and executed on a different thread.
    ///
    /// This is accomplished by preventing values escaping from being
    /// non-exclusively sent with the execution or escaping the execution. We
    /// only support encoding arguments which themselves are `Send`.
    pub fn send_execute(
        mut self,
        name: impl ToTypeHash,
        args: impl Args + Send,
    ) -> Result<VmSendExecution, VmError> {
        // Safety: make sure the stack is clear, preventing any values from
        // being sent along with the virtual machine.
        self.dismantle_clear();

        self.set_entrypoint(name, args.count())?;
        args.into_stack(&mut self.stack)?;
        Ok(VmSendExecution(VmExecution::new(self)))
    }

    /// Call the given function immediately, returning the produced value.
    ///
    /// This function permits for using references since it doesn't defer its
    /// execution.
    pub fn call(
        &mut self,
        name: impl ToTypeHash,
        args: impl GuardedArgs,
    ) -> Result<Value, VmError> {
        self.set_entrypoint(name, args.count())?;

        // Safety: We hold onto the guard until the vm has completed and
        // `VmExecution` will clear the stack before this function returns.
        // Erronously or not.
        let guard = unsafe { args.guarded_into_stack(&mut self.stack)? };

        let value = {
            // Clearing the stack here on panics has safety implications - see
            // above.
            let vm = ClearStack(self);
            VmExecution::new(&mut *vm.0).complete()?
        };

        // Note: this might panic if something in the vm is holding on to a
        // reference of the value. We should prevent it from being possible to
        // take any owned references to values held by this.
        drop(guard);
        Ok(value)
    }

    /// Call the given function immediately, returning the produced value.
    ///
    /// This function permits for using references since it doesn't defer its
    /// execution.
    pub fn call_with_diagnostics(
        &mut self,
        name: impl ToTypeHash,
        args: impl GuardedArgs,
        diagnostics: &mut dyn VmDiagnostics,
    ) -> Result<Value, VmError> {
        self.set_entrypoint(name, args.count())?;

        // Safety: We hold onto the guard until the vm has completed and
        // `VmExecution` will clear the stack before this function returns.
        // Erronously or not.
        let guard = unsafe { args.guarded_into_stack(&mut self.stack)? };

        let value = {
            // Clearing the stack here on panics has safety implications - see
            // above.
            let vm = ClearStack(self);
            VmExecution::new(&mut *vm.0)
                .resume()
                .with_diagnostics(diagnostics)
                .complete()
                .and_then(VmOutcome::into_complete)
        };

        // Note: this might panic if something in the vm is holding on to a
        // reference of the value. We should prevent it from being possible to
        // take any owned references to values held by this.
        drop(guard);
        value
    }

    /// Call the given function immediately asynchronously, returning the
    /// produced value.
    ///
    /// This function permits for using references since it doesn't defer its
    /// execution.
    pub async fn async_call<A, N>(&mut self, name: N, args: A) -> Result<Value, VmError>
    where
        N: ToTypeHash,
        A: GuardedArgs,
    {
        self.set_entrypoint(name, args.count())?;

        // Safety: We hold onto the guard until the vm has completed and
        // `VmExecution` will clear the stack before this function returns.
        // Erronously or not.
        let guard = unsafe { args.guarded_into_stack(&mut self.stack)? };

        let value = {
            // Clearing the stack here on panics has safety implications - see
            // above.
            let vm = ClearStack(self);
            VmExecution::new(&mut *vm.0)
                .resume()
                .await
                .and_then(VmOutcome::into_complete)
        };

        // Note: this might panic if something in the vm is holding on to a
        // reference of the value. We should prevent it from being possible to
        // take any owned references to values held by this.
        drop(guard);
        value
    }

    /// Update the instruction pointer to match the function matching the given
    /// name and check that the number of argument matches.
    fn set_entrypoint<N>(&mut self, name: N, count: usize) -> Result<(), VmErrorKind>
    where
        N: ToTypeHash,
    {
        let hash = name.to_type_hash();

        let Some(info) = self.unit.function(&hash) else {
            return Err(if let Some(item) = name.to_item()? {
                VmErrorKind::MissingEntry { hash, item }
            } else {
                VmErrorKind::MissingEntryHash { hash }
            });
        };

        let offset = match info {
            // NB: we ignore the calling convention.
            // everything is just async when called externally.
            UnitFn::Offset {
                offset,
                args: expected,
                ..
            } => {
                check_args(count, *expected)?;
                *offset
            }
            _ => {
                return Err(VmErrorKind::MissingFunction { hash });
            }
        };

        self.ip = offset;
        self.dismantle_clear();
        self.call_frames.clear();
        Ok(())
    }

    /// Helper function to call an instance function.
    #[inline]
    pub(crate) fn call_instance_fn(
        &mut self,
        isolated: Isolated,
        target: Value,
        hash: impl ToTypeHash,
        args: &mut dyn DynArgs,
        out: Output,
    ) -> Result<CallResult<()>, VmError> {
        let count = args.count().wrapping_add(1);
        let type_hash = target.type_hash();
        let hash = Hash::associated_function(type_hash, hash.to_type_hash());
        self.call_hash_with(isolated, hash, target, args, count, out)
    }

    /// Helper to call a field function.
    #[inline]
    fn call_field_fn(
        &mut self,
        protocol: impl IntoHash,
        target: Value,
        name: impl IntoHash,
        args: &mut dyn DynArgs,
        out: Output,
    ) -> Result<CallResult<()>, VmError> {
        let count = args.count().wrapping_add(1);
        let hash = Hash::field_function(protocol, target.type_hash(), name);
        self.call_hash_with(Isolated::None, hash, target, args, count, out)
    }

    /// Helper to call an index function.
    #[inline]
    fn call_index_fn(
        &mut self,
        protocol: impl IntoHash,
        target: Value,
        index: usize,
        args: &mut dyn DynArgs,
        out: Output,
    ) -> Result<CallResult<()>, VmError> {
        let count = args.count().wrapping_add(1);
        let hash = Hash::index_function(protocol, target.type_hash(), Hash::index(index));
        self.call_hash_with(Isolated::None, hash, target, args, count, out)
    }

    #[inline(always)]
    fn called_function_hook(&self, hash: Hash) -> Result<(), VmError> {
        if !self.has_diagnostics {
            return Ok(());
        }

        self.called_function_hook_slow(hash)
    }

    #[cold]
    #[inline(never)]
    fn called_function_hook_slow(&self, hash: Hash) -> Result<(), VmError> {
        runtime::env::exclusive(|context, _, _, diagnostics| {
            if let Some(diagnostics) = diagnostics {
                diagnostics.function_used(context, hash, self.ip())?;
            }

            Ok(())
        })
    }

    #[inline(never)]
    fn call_hash_with(
        &mut self,
        isolated: Isolated,
        hash: Hash,
        target: Value,
        args: &mut dyn DynArgs,
        count: usize,
        out: Output,
    ) -> Result<CallResult<()>, VmError> {
        if let Some(handler) = self.context.function(&hash) {
            let addr = self.stack.addr();

            self.called_function_hook(hash)?;
            self.stack.push(target)?;
            args.push_to_stack(&mut self.stack)?;

            let result = handler.call(&mut self.stack, addr, count, out);
            self.dismantle_to(addr);
            result?;
            return Ok(CallResult::Ok(()));
        }

        if let Some(UnitFn::Offset {
            offset,
            call,
            args: expected,
            ..
        }) = self.unit.function(&hash)
        {
            check_args(count, *expected)?;

            let addr = self.stack.addr();

            self.called_function_hook(hash)?;
            self.stack.push(target)?;
            args.push_to_stack(&mut self.stack)?;

            let result = self.call_offset_fn(*offset, *call, addr, count, isolated, out);

            if result? {
                self.dismantle_to(addr);
                return Ok(CallResult::Frame);
            } else {
                return Ok(CallResult::Ok(()));
            }
        }

        Ok(CallResult::Unsupported(target))
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn internal_cmp(
        &mut self,
        match_ordering: fn(Ordering) -> bool,
        lhs: Address,
        rhs: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let rhs = self.stack.at(rhs);
        let lhs = self.stack.at(lhs);

        let ordering = match (lhs.as_inline_unchecked(), rhs.as_inline_unchecked()) {
            (Some(lhs), Some(rhs)) => lhs.partial_cmp(rhs)?,
            _ => {
                let lhs = lhs.clone();
                let rhs = rhs.clone();
                Value::partial_cmp_with(&lhs, &rhs, self)?
            }
        };

        self.store(out, || match ordering {
            Some(ordering) => match_ordering(ordering),
            None => false,
        })?;

        Ok(())
    }

    /// Push a new call frame.
    ///
    /// This will cause the `args` number of elements on the stack to be
    /// associated and accessible to the new call frame.
    #[tracing::instrument(skip(self), fields(call_frames = self.call_frames.len(), top = self.stack.top(), stack = self.stack.len(), self.ip))]
    pub(crate) fn push_call_frame(
        &mut self,
        ip: usize,
        addr: Address,
        args: usize,
        isolated: Isolated,
        out: Output,
    ) -> Result<(), VmErrorKind> {
        tracing::trace!("pushing call frame");

        let top = self.stack.swap_top(addr, args)?;
        let ip = replace(&mut self.ip, ip);

        let frame = CallFrame {
            ip,
            top,
            isolated,
            out,
        };

        self.call_frames.try_push(frame)?;
        Ok(())
    }

    /// Take over an unstarted machine as a call frame of this one.
    ///
    /// The values it holds are the arguments of the call which produced it, so
    /// moving them to the top of this stack and opening a frame over them is
    /// exactly the ordinary call this machine would have made had the callee
    /// not been async. This is what keeps awaiting an async call from needing a
    /// nested machine, and therefore from recursing.
    ///
    /// The caller is responsible for having established that the machine shares
    /// this one's unit, context and storage.
    #[tracing::instrument(skip(self, vm), fields(call_frames = self.call_frames.len(), top = self.stack.top(), stack = self.stack.len(), self.ip))]
    pub(crate) fn splice_call(&mut self, mut vm: Vm, out: Output) -> Result<(), VmErrorKind> {
        tracing::trace!("splicing call frame");

        let top = self.stack.push_frame_from(vm.stack_mut())?;
        let ip = replace(&mut self.ip, vm.ip);

        let frame = CallFrame {
            ip,
            top,
            isolated: Isolated::None,
            out,
        };

        self.call_frames.try_push(frame)?;
        Ok(())
    }

    /// Pop a call frame from an internal call, which needs the current stack
    /// pointer to be returned and does not check for context isolation through
    /// [`CallFrame::isolated`].
    #[tracing::instrument(skip(self), fields(call_frames = self.call_frames.len(), top = self.stack.top(), stack = self.stack.len(), self.ip))]
    pub(crate) fn pop_call_frame_from_call(&mut self) -> Result<Option<usize>, VmError> {
        tracing::trace!("popping call frame from call");

        let Some(frame) = self.call_frames.pop() else {
            return Ok(None);
        };

        tracing::trace!(?frame);
        self.stack.pop_stack_top(frame.top, &mut self.worklist);
        Ok(Some(replace(&mut self.ip, frame.ip)))
    }

    /// Pop a call frame and return it.
    #[tracing::instrument(skip(self), fields(call_frames = self.call_frames.len(), top = self.stack.top(), stack = self.stack.len(), self.ip))]
    pub(crate) fn pop_call_frame(&mut self) -> Result<(Isolated, Option<Output>), VmError> {
        tracing::trace!("popping call frame");

        let Some(frame) = self.call_frames.pop() else {
            self.stack.pop_stack_top(0, &mut self.worklist);
            return Ok((Isolated::Isolated, None));
        };

        tracing::trace!(?frame);
        self.stack.pop_stack_top(frame.top, &mut self.worklist);
        self.ip = frame.ip;
        Ok((frame.isolated, Some(frame.out)))
    }

    /// Implementation of getting a string index on an object-like type.
    fn try_object_like_index_get(target: &Value, field: &str) -> Result<Option<Value>, VmError> {
        match target.as_ref() {
            Repr::Dynamic(data) if matches!(data.rtti().kind, RttiKind::Struct) => {
                let Some(value) = data.get_field_ref(field)? else {
                    return Err(VmError::new(VmErrorKind::MissingField {
                        target: data.type_info(),
                        field: field.try_to_owned()?,
                    }));
                };

                Ok(Some(value.clone()))
            }
            Repr::Any(value) => match value.type_hash() {
                Object::HASH => {
                    let target = value.borrow_ref::<Object>()?;

                    let Some(value) = target.get(field) else {
                        return Err(VmError::new(VmErrorKind::MissingField {
                            target: TypeInfo::any::<Object>(),
                            field: field.try_to_owned()?,
                        }));
                    };

                    Ok(Some(value.clone()))
                }
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    /// Implementation of getting a string index on an object-like type.
    fn try_tuple_like_index_get(target: &Value, index: usize) -> Result<Option<Value>, VmError> {
        let result = match target.as_ref() {
            Repr::Inline(target) => match target {
                Inline::Unit => Err(target.type_info()),
                _ => return Ok(None),
            },
            Repr::Dynamic(data) if matches!(data.rtti().kind, RttiKind::Tuple) => {
                match data.get_ref(index)? {
                    Some(value) => Ok(value.clone()),
                    None => Err(data.type_info()),
                }
            }
            Repr::Dynamic(data) => Err(data.type_info()),
            Repr::Any(target) => match target.type_hash() {
                Result::<Value, Value>::HASH => {
                    match (index, &*target.borrow_ref::<Result<Value, Value>>()?) {
                        (0, Ok(value)) => Ok(value.clone()),
                        (0, Err(value)) => Ok(value.clone()),
                        _ => Err(target.type_info()),
                    }
                }
                Option::<Value>::HASH => match (index, &*target.borrow_ref::<Option<Value>>()?) {
                    (0, Some(value)) => Ok(value.clone()),
                    _ => Err(target.type_info()),
                },
                GeneratorState::HASH => match (index, &*target.borrow_ref()?) {
                    (0, GeneratorState::Yielded(value)) => Ok(value.clone()),
                    (0, GeneratorState::Complete(value)) => Ok(value.clone()),
                    _ => Err(target.type_info()),
                },
                runtime::Vec::HASH => {
                    let vec = target.borrow_ref::<runtime::Vec>()?;

                    match vec.get(index) {
                        Some(value) => Ok(value.clone()),
                        None => Err(target.type_info()),
                    }
                }
                runtime::OwnedTuple::HASH => {
                    let tuple = target.borrow_ref::<runtime::OwnedTuple>()?;

                    match tuple.get(index) {
                        Some(value) => Ok(value.clone()),
                        None => Err(target.type_info()),
                    }
                }
                _ => {
                    return Ok(None);
                }
            },
        };

        match result {
            Ok(value) => Ok(Some(value)),
            Err(target) => Err(VmError::new(VmErrorKind::MissingIndexInteger {
                target,
                index: VmIntegerRepr::from(index),
            })),
        }
    }

    /// Implementation of getting a string index on an object-like type.
    fn try_tuple_like_index_set(
        target: &Value,
        index: usize,
        from: &Value,
        worklist: &mut Worklist,
    ) -> Result<bool, VmError> {
        match target.as_ref() {
            Repr::Inline(target) => match target {
                Inline::Unit => Ok(false),
                _ => Ok(false),
            },
            Repr::Dynamic(data) if matches!(data.rtti().kind, RttiKind::Tuple) => {
                if let Some(target) = data.borrow_mut()?.get_mut(index) {
                    worklist.replace(target, from.clone());
                    return Ok(true);
                }

                Ok(false)
            }
            Repr::Dynamic(..) => Ok(false),
            Repr::Any(value) => match value.type_hash() {
                Result::<Value, Value>::HASH => {
                    let mut result = value.borrow_mut::<Result<Value, Value>>()?;

                    let target = match &mut *result {
                        Ok(ok) if index == 0 => ok,
                        Err(err) if index == 1 => err,
                        _ => return Ok(false),
                    };

                    worklist.replace(target, from.clone());
                    Ok(true)
                }
                Option::<Value>::HASH => {
                    let mut option = value.borrow_mut::<Option<Value>>()?;

                    let target = match &mut *option {
                        Some(some) if index == 0 => some,
                        _ => return Ok(false),
                    };

                    worklist.replace(target, from.clone());
                    Ok(true)
                }
                runtime::Vec::HASH => {
                    let mut vec = value.borrow_mut::<runtime::Vec>()?;

                    if let Some(target) = vec.get_mut(index) {
                        worklist.replace(target, from.clone());
                        return Ok(true);
                    }

                    Ok(false)
                }
                runtime::OwnedTuple::HASH => {
                    let mut tuple = value.borrow_mut::<runtime::OwnedTuple>()?;

                    if let Some(target) = tuple.get_mut(index) {
                        worklist.replace(target, from.clone());
                        return Ok(true);
                    }

                    Ok(false)
                }
                _ => Ok(false),
            },
        }
    }

    fn try_object_slot_index_set(
        target: &Value,
        field: &str,
        value: &Value,
        worklist: &mut Worklist,
    ) -> Result<bool, VmErrorKind> {
        match target.as_ref() {
            Repr::Dynamic(data) if matches!(data.rtti().kind, RttiKind::Struct) => {
                if let Some(mut v) = data.get_field_mut(field)? {
                    worklist.replace(&mut v, value.clone());
                    return Ok(true);
                }

                Err(VmErrorKind::MissingField {
                    target: data.type_info(),
                    field: field.try_to_owned()?,
                })
            }
            Repr::Any(target) => match target.type_hash() {
                Object::HASH => {
                    let mut target = target.borrow_mut::<Object>()?;

                    if let Some(target) = target.get_mut(field) {
                        worklist.replace(target, value.clone());
                    } else {
                        let key = field.try_to_owned()?;

                        // Any value which was already there is taken apart
                        // rather than dropped.
                        if let Some(old) = target.insert(key, value.clone())? {
                            worklist.dismantle(old);
                        }
                    }

                    Ok(true)
                }
                _ => Ok(false),
            },
            target => Err(VmErrorKind::MissingField {
                target: target.type_info(),
                field: field.try_to_owned()?,
            }),
        }
    }

    /// Internal implementation of the instance check.
    fn as_op(&mut self, lhs: Address, rhs: Address) -> Result<Value, VmError> {
        let b = self.stack.at(rhs);
        let a = self.stack.at(lhs);

        let Repr::Inline(Inline::Type(ty)) = b.as_ref() else {
            return Err(VmError::new(VmErrorKind::UnsupportedIs {
                value: a.type_info(),
                test_type: b.type_info(),
            }));
        };

        macro_rules! convert {
            ($from:ty, $value:expr) => {
                match ty.into_hash() {
                    f64::HASH => Value::from($value as f64),
                    u64::HASH => Value::from($value as u64),
                    i64::HASH => Value::from($value as i64),
                    _ => {
                        return Err(VmError::new(VmErrorKind::UnsupportedAsTarget {
                            value: TypeInfo::from(<$from as TypeOf>::STATIC_TYPE_INFO),
                        }));
                    }
                }
            };
        }

        let value = match a.as_ref() {
            Repr::Inline(Inline::Unsigned(a)) => convert!(u64, *a),
            Repr::Inline(Inline::Signed(a)) => convert!(i64, *a),
            Repr::Inline(Inline::Float(a)) => convert!(f64, *a),
            value => {
                return Err(VmError::new(VmErrorKind::UnsupportedAs {
                    value: value.type_info(),
                }));
            }
        };

        Ok(value)
    }

    /// Internal implementation of the instance check.
    fn test_is_instance(&mut self, lhs: Address, rhs: Address) -> Result<bool, VmError> {
        let b = self.stack.at(rhs);
        let a = self.stack.at(lhs);

        let Some(Inline::Type(ty)) = b.as_inline() else {
            return Err(VmError::new(VmErrorKind::UnsupportedIs {
                value: a.type_info(),
                test_type: b.type_info(),
            }));
        };

        Ok(a.type_hash() == ty.into_hash())
    }

    fn internal_bool(
        &mut self,
        bool_op: impl FnOnce(bool, bool) -> bool,
        op: &'static str,
        lhs: Address,
        rhs: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let rhs = self.stack.at(rhs);
        let lhs = self.stack.at(lhs);

        let inline = match (lhs.as_ref(), rhs.as_ref()) {
            (Repr::Inline(Inline::Bool(lhs)), Repr::Inline(Inline::Bool(rhs))) => {
                let value = bool_op(*lhs, *rhs);
                Inline::Bool(value)
            }
            (lhs, rhs) => {
                return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                    op,
                    lhs: lhs.type_info(),
                    rhs: rhs.type_info(),
                }));
            }
        };

        self.store(out, inline)?;
        Ok(())
    }

    /// Construct a future from calling an async function.
    fn call_generator_fn(
        &mut self,
        offset: usize,
        addr: Address,
        args: usize,
        out: Output,
    ) -> Result<(), VmErrorKind> {
        let values = self.stack.slice_at_mut(addr, args)?;

        if let Some(at) = out.as_addr() {
            let stack = values.iter_mut().map(take).try_collect::<Stack>()?;
            let mut vm = Self::with_stack(self.context.clone(), self.unit.clone(), stack)
                .with_globals(self.globals.clone())
                .with_random(self.random.share()?);
            vm.ip = offset;
            let value = Value::try_from(Generator::new(vm))?;
            self.worklist.replace(self.stack.at_mut(at)?, value);
        } else {
            for value in values.iter_mut() {
                self.worklist.take(value);
            }
        }

        Ok(())
    }

    /// Construct a stream from calling a function.
    fn call_stream_fn(
        &mut self,
        offset: usize,
        addr: Address,
        args: usize,
        out: Output,
    ) -> Result<(), VmErrorKind> {
        let values = self.stack.slice_at_mut(addr, args)?;

        if let Some(at) = out.as_addr() {
            let stack = values.iter_mut().map(take).try_collect::<Stack>()?;
            let mut vm = Self::with_stack(self.context.clone(), self.unit.clone(), stack)
                .with_globals(self.globals.clone())
                .with_random(self.random.share()?);
            vm.ip = offset;
            let value = Value::try_from(Stream::new(vm))?;
            self.worklist.replace(self.stack.at_mut(at)?, value);
        } else {
            for value in values.iter_mut() {
                self.worklist.take(value);
            }
        }

        Ok(())
    }

    /// Construct a future from calling a function.
    fn call_async_fn(
        &mut self,
        offset: usize,
        addr: Address,
        args: usize,
        out: Output,
    ) -> Result<(), VmErrorKind> {
        let values = self.stack.slice_at_mut(addr, args)?;

        if let Some(at) = out.as_addr() {
            let stack = values.iter_mut().map(take).try_collect::<Stack>()?;
            let mut vm = Self::with_stack(self.context.clone(), self.unit.clone(), stack)
                .with_globals(self.globals.clone())
                .with_random(self.random.share()?);
            vm.ip = offset;
            let future = Future::from_execution(vm.into_execution())?;
            let value = Value::try_from(future)?;
            self.worklist.replace(self.stack.at_mut(at)?, value);
        } else {
            for value in values.iter_mut() {
                self.worklist.take(value);
            }
        }

        Ok(())
    }

    /// Helper function to call the function at the given offset.
    #[cfg_attr(feature = "bench", inline(never))]
    fn call_offset_fn(
        &mut self,
        offset: usize,
        call: Call,
        addr: Address,
        args: usize,
        isolated: Isolated,
        out: Output,
    ) -> Result<bool, VmErrorKind> {
        let moved = match call {
            Call::Async => {
                self.call_async_fn(offset, addr, args, out)?;
                false
            }
            Call::Immediate => {
                self.push_call_frame(offset, addr, args, isolated, out)?;
                true
            }
            Call::Stream => {
                self.call_stream_fn(offset, addr, args, out)?;
                false
            }
            Call::Generator => {
                self.call_generator_fn(offset, addr, args, out)?;
                false
            }
        };

        Ok(moved)
    }

    /// Execute a fallback operation.
    #[cfg_attr(feature = "bench", inline(never))]
    fn target_fallback_assign(
        &mut self,
        fallback: TargetFallback,
        protocol: &Protocol,
    ) -> Result<(), VmError> {
        match fallback {
            TargetFallback::Value(lhs, rhs) => {
                let mut args = DynGuardedArgs::new((rhs.clone(),));

                if let CallResult::Unsupported(lhs) = self.call_instance_fn(
                    Isolated::None,
                    lhs,
                    protocol.hash,
                    &mut args,
                    Output::discard(),
                )? {
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: lhs.type_info(),
                        rhs: rhs.type_info(),
                    }));
                };
            }
            TargetFallback::Field(lhs, hash, slot, rhs) => {
                let mut args = DynGuardedArgs::new((rhs,));

                if let CallResult::Unsupported(lhs) =
                    self.call_field_fn(protocol, lhs.clone(), hash, &mut args, Output::discard())?
                {
                    let Some(field) = self.unit.lookup_string(slot) else {
                        return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
                    };

                    return Err(VmError::new(VmErrorKind::UnsupportedObjectSlotIndexGet {
                        target: lhs.type_info(),
                        field: field.clone(),
                    }));
                }
            }
            TargetFallback::Index(lhs, index, rhs) => {
                let mut args = DynGuardedArgs::new((rhs,));

                if let CallResult::Unsupported(lhs) = self.call_index_fn(
                    protocol.hash,
                    lhs.clone(),
                    index,
                    &mut args,
                    Output::discard(),
                )? {
                    return Err(VmError::new(VmErrorKind::UnsupportedTupleIndexGet {
                        target: lhs.type_info(),
                        index,
                    }));
                }
            }
        }

        Ok(())
    }

    /// Await the value at the given address.
    ///
    /// Returns `None` if the future was an async call which had yet to run, in
    /// which case it has been spliced into this machine as a call frame and
    /// there is nothing to suspend on - see [`Vm::splice_call`].
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_await(&mut self, addr: Address, out: Output) -> Result<Option<Future>, VmError> {
        let mut future = self.stack.at(addr).clone().into_future()?;

        let Some(vm) = future.take_unstarted_vm() else {
            return Ok(Some(future));
        };

        // A machine which does not agree with this one on what it is running
        // has to stay a machine of its own, since a call frame carries none of
        // that with it.
        if !Arc::ptr_eq(vm.context(), &self.context)
            || !Arc::ptr_eq(vm.unit(), &self.unit)
            || !vm.globals().is_same(&self.globals)
        {
            return Ok(Some(Future::from_execution(vm.into_execution())?));
        }

        self.splice_call(vm, out)?;
        Ok(None)
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_select(
        &mut self,
        addr: Address,
        table: usize,
        value: Output,
    ) -> Result<Option<Select>, VmError> {
        let Some(branches) = self.unit.lookup_jump_table(table) else {
            return Err(VmError::new(VmErrorKind::MissingJumpTable { table }));
        };

        let futures = futures_util::stream::FuturesUnordered::new();

        for (&branch_ip, value) in branches
            .iter()
            .zip(self.stack.slice_at(addr, branches.len())?)
        {
            let future = value.clone().into_mut::<Future>()?;

            if !future.is_completed() {
                futures.push(SelectFuture::new(self.unit.translate(branch_ip)?, future));
            }
        }

        if futures.is_empty() {
            self.store(value, ())?;
            return Ok(None);
        }

        Ok(Some(Select::new(futures)))
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_store(&mut self, value: InstValue, out: Output) -> Result<(), VmError> {
        self.store(out, value.into_value())?;
        Ok(())
    }

    /// Copy a value from a position relative to the top of the stack, to the
    /// top of the stack.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_copy(&mut self, addr: Address, out: Output) -> Result<(), VmError> {
        self.stack.copy(addr, out, &mut self.worklist)?;
        Ok(())
    }

    /// Move a value from a position relative to the top of the stack, to the
    /// top of the stack.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_move(&mut self, addr: Address, out: Output) -> Result<(), VmError> {
        let value = self.stack.at(addr).clone();
        let value = value.move_()?;
        self.store(out, value)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_drop(&mut self, set: usize) -> Result<(), VmError> {
        let Some(addresses) = self.unit.lookup_drop_set(set) else {
            return Err(VmError::new(VmErrorKind::MissingDropSet { set }));
        };

        let frame = self.stack.frame_mut();
        let mut oob = None;

        for &addr in addresses {
            let Some(slot) = frame.get_mut(addr.offset()) else {
                oob = Some(addr);
                break;
            };

            if !slot.is_inline() {
                // Taking the value apart over the worklist the machine keeps
                // rather than leaving it to its destructor, which would grow
                // one of its own for it.
                self.worklist.dismantle(Value::take(slot));
            }
        }

        if let Some(addr) = oob {
            self.stack.at_mut(addr)?;
        }

        Ok(())
    }

    /// Swap two values on the stack.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_swap(&mut self, a: Address, b: Address) -> Result<(), VmError> {
        self.stack.swap(a, b)?;
        Ok(())
    }

    /// Perform a jump operation.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_jump(&mut self, jump: usize) -> Result<(), VmError> {
        self.ip = self.unit.translate(jump)?;
        Ok(())
    }

    /// Perform a conditional jump operation.
    #[cfg_attr(feature = "bench", inline(never))]
    #[cfg_attr(not(feature = "bench"), inline)]
    fn op_jump_if(&mut self, cond: Address, jump: usize) -> Result<(), VmErrorKind> {
        if matches!(
            self.stack.at(cond).as_ref(),
            Repr::Inline(Inline::Bool(true))
        ) {
            self.ip = self.unit.translate(jump)?;
        }

        Ok(())
    }

    /// pop-and-jump-if-not instruction.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_jump_if_not(&mut self, cond: Address, jump: usize) -> Result<(), VmErrorKind> {
        if matches!(
            self.stack.at(cond).as_ref(),
            Repr::Inline(Inline::Bool(false))
        ) {
            self.ip = self.unit.translate(jump)?;
        }

        Ok(())
    }

    /// Construct a new vec.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_vec(&mut self, addr: Address, count: usize, out: Output) -> Result<(), VmError> {
        let vec = self.stack.slice_at_mut(addr, count)?;
        let vec = vec
            .iter_mut()
            .map(take)
            .try_collect::<alloc::Vec<Value>>()?;
        self.store(out, Vec::from(vec))?;
        Ok(())
    }

    /// Construct a new tuple.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_tuple(&mut self, addr: Address, count: usize, out: Output) -> Result<(), VmError> {
        let tuple = self.stack.slice_at_mut(addr, count)?;

        let tuple = tuple
            .iter_mut()
            .map(take)
            .try_collect::<alloc::Vec<Value>>()?;

        self.store(out, || OwnedTuple::try_from(tuple))?;
        Ok(())
    }

    /// Construct a new tuple with a fixed number of arguments.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_tuple_n(&mut self, addr: &[Address], out: Output) -> Result<(), VmError> {
        let mut tuple = alloc::Vec::<Value>::try_with_capacity(addr.len())?;

        for &arg in addr {
            let value = self.stack.at(arg).clone();
            tuple.try_push(value)?;
        }

        self.store(out, || OwnedTuple::try_from(tuple))?;
        Ok(())
    }

    /// Push the tuple that is on top of the stack.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_environment(&mut self, addr: Address, count: usize, out: Output) -> Result<(), VmError> {
        let tuple = self.stack.at(addr).clone();
        let tuple = tuple.borrow_tuple_ref()?;

        if tuple.len() != count {
            return Err(VmError::new(VmErrorKind::BadEnvironmentCount {
                expected: count,
                actual: tuple.len(),
            }));
        }

        if let Some(addr) = out.as_addr() {
            let out = self.stack.slice_at_mut(addr, count)?;

            for (value, out) in tuple.iter().zip(out.iter_mut()) {
                self.worklist.replace(out, value.clone());
            }
        }

        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_allocate(&mut self, size: usize) -> Result<(), VmError> {
        self.stack.resize(size)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_not(&mut self, addr: Address, out: Output) -> Result<(), VmError> {
        self.unary(addr, out, &Protocol::NOT, |inline| match *inline {
            Inline::Bool(value) => Ok(Some(Inline::Bool(!value))),
            Inline::Unsigned(value) => Ok(Some(Inline::Unsigned(!value))),
            Inline::Signed(value) => Ok(Some(Inline::Signed(!value))),
            _ => Ok(None),
        })
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_neg(&mut self, addr: Address, out: Output) -> Result<(), VmError> {
        self.unary(addr, out, &Protocol::NEG, |inline| match *inline {
            Inline::Signed(value) => {
                let value = value.checked_neg().ok_or(VmErrorKind::Overflow)?;
                Ok(Some(Inline::Signed(value)))
            }
            Inline::Float(value) => Ok(Some(Inline::Float(-value))),
            _ => Ok(None),
        })
    }

    fn unary(
        &mut self,
        operand: Address,
        out: Output,
        protocol: &'static Protocol,
        op: impl FnOnce(&Inline) -> Result<Option<Inline>, VmErrorKind>,
    ) -> Result<(), VmError> {
        let operand = self.stack.at(operand);

        'fallback: {
            let store = match operand.as_ref() {
                Repr::Inline(inline) => op(inline).map_err(VmError::new)?,
                Repr::Any(..) => break 'fallback,
                _ => None,
            };

            let Some(store) = store else {
                return Err(VmError::new(VmErrorKind::UnsupportedUnaryOperation {
                    op: protocol.name,
                    operand: operand.type_info(),
                }));
            };

            self.store(out, store)?;
            return Ok(());
        };

        let operand = operand.clone();

        if let CallResult::Unsupported(operand) =
            self.call_instance_fn(Isolated::None, operand, protocol, &mut (), out)?
        {
            return Err(VmError::new(VmErrorKind::UnsupportedUnaryOperation {
                op: protocol.name,
                operand: operand.type_info(),
            }));
        }

        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_op(
        &mut self,
        op: InstOp,
        lhs: Address,
        rhs: Address,
        out: Output,
    ) -> Result<(), VmError> {
        match op {
            InstOp::Lt => {
                self.internal_cmp(|o| matches!(o, Ordering::Less), lhs, rhs, out)?;
            }
            InstOp::Le => {
                self.internal_cmp(
                    |o| matches!(o, Ordering::Less | Ordering::Equal),
                    lhs,
                    rhs,
                    out,
                )?;
            }
            InstOp::Gt => {
                self.internal_cmp(|o| matches!(o, Ordering::Greater), lhs, rhs, out)?;
            }
            InstOp::Ge => {
                self.internal_cmp(
                    |o| matches!(o, Ordering::Greater | Ordering::Equal),
                    lhs,
                    rhs,
                    out,
                )?;
            }
            InstOp::Eq => {
                let rhs = self.stack.at(rhs);
                let lhs = self.stack.at(lhs);

                let test = if let (Some(lhs), Some(rhs)) = (lhs.as_inline(), rhs.as_inline()) {
                    lhs.partial_eq(rhs)?
                } else {
                    let lhs = lhs.clone();
                    let rhs = rhs.clone();
                    Value::partial_eq_with(&lhs, &rhs, self)?
                };

                self.store(out, test)?;
            }
            InstOp::Neq => {
                let rhs = self.stack.at(rhs);
                let lhs = self.stack.at(lhs);

                let test = if let (Some(lhs), Some(rhs)) = (lhs.as_inline(), rhs.as_inline()) {
                    lhs.partial_eq(rhs)?
                } else {
                    let lhs = lhs.clone();
                    let rhs = rhs.clone();
                    Value::partial_eq_with(&lhs, &rhs, self)?
                };

                self.store(out, !test)?;
            }
            InstOp::And => {
                self.internal_bool(|a, b| a && b, "&&", lhs, rhs, out)?;
            }
            InstOp::Or => {
                self.internal_bool(|a, b| a || b, "||", lhs, rhs, out)?;
            }
            InstOp::As => {
                let value = self.as_op(lhs, rhs)?;
                self.store(out, value)?;
            }
            InstOp::Is => {
                let is_instance = self.test_is_instance(lhs, rhs)?;
                self.store(out, is_instance)?;
            }
            InstOp::IsNot => {
                let is_instance = self.test_is_instance(lhs, rhs)?;
                self.store(out, !is_instance)?;
            }
        }

        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_arithmetic(
        &mut self,
        op: InstArithmeticOp,
        lhs: Address,
        rhs: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let lhs = self.stack.at(lhs);
        let rhs = self.stack.at(rhs);

        'fallback: {
            let inline = match (lhs.as_ref(), rhs.as_ref()) {
                (Repr::Inline(Inline::Float(lhs)), Repr::Inline(Inline::Float(rhs))) => {
                    Inline::Float(eval_arithmetic_f64(op, *lhs, *rhs))
                }
                (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(Inline::Signed(rhs))) => {
                    let value = eval_arithmetic_i64(op, *lhs, *rhs)
                        .ok_or_else(|| arithmetic_error(op, i128::from(*rhs)))?;
                    Inline::Signed(value)
                }
                (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(Inline::Unsigned(rhs))) => {
                    let value = eval_arithmetic_u64(op, *lhs, *rhs)
                        .ok_or_else(|| arithmetic_error(op, i128::from(*rhs)))?;
                    Inline::Unsigned(value)
                }
                (Repr::Inline(lhs), Repr::Inline(rhs)) => match (lhs, rhs) {
                    (Inline::Unsigned(lhs), rhs) => {
                        let rhs = rhs.as_integer()?;
                        let value = eval_arithmetic_u64(op, *lhs, rhs)
                            .ok_or_else(|| arithmetic_error(op, i128::from(rhs)))?;
                        Inline::Unsigned(value)
                    }
                    (Inline::Signed(lhs), rhs) => {
                        let rhs = rhs.as_integer()?;
                        let value = eval_arithmetic_i64(op, *lhs, rhs)
                            .ok_or_else(|| arithmetic_error(op, i128::from(rhs)))?;
                        Inline::Signed(value)
                    }
                    (lhs, rhs) => {
                        let protocol = arithmetic_protocol(op);
                        return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                            op: protocol.name,
                            lhs: lhs.type_info(),
                            rhs: rhs.type_info(),
                        }));
                    }
                },
                (Repr::Any(..), ..) => {
                    break 'fallback;
                }
                (lhs, rhs) => {
                    let protocol = arithmetic_protocol(op);
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: lhs.type_info(),
                        rhs: rhs.type_info(),
                    }));
                }
            };

            self.store(out, inline)?;
            return Ok(());
        }

        let protocol = arithmetic_protocol(op);
        let lhs = lhs.clone();
        let rhs = rhs.clone();

        let mut args = DynGuardedArgs::new((rhs.clone(),));

        if let CallResult::Unsupported(lhs) =
            self.call_instance_fn(Isolated::None, lhs, &protocol, &mut args, out)?
        {
            return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                op: protocol.name,
                lhs: lhs.type_info(),
                rhs: rhs.type_info(),
            }));
        }

        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_bitwise(
        &mut self,
        op: InstBitwiseOp,
        lhs: Address,
        rhs: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let lhs = self.stack.at(lhs);
        let rhs = self.stack.at(rhs);

        'fallback: {
            let inline = match (lhs.as_ref(), rhs.as_ref()) {
                (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(rhs)) => {
                    let rhs = rhs.as_integer()?;
                    Inline::Unsigned(eval_bitwise_u64(op, *lhs, rhs))
                }
                (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(rhs)) => {
                    let rhs = rhs.as_integer()?;
                    Inline::Signed(eval_bitwise_i64(op, *lhs, rhs))
                }
                (Repr::Inline(Inline::Bool(lhs)), Repr::Inline(Inline::Bool(rhs))) => {
                    Inline::Bool(eval_bitwise_bool(op, *lhs, *rhs))
                }
                (Repr::Any(_), _) => {
                    break 'fallback;
                }
                (lhs, rhs) => {
                    let protocol = bitwise_protocol(op);
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: lhs.type_info(),
                        rhs: rhs.type_info(),
                    }));
                }
            };

            self.store(out, inline)?;
            return Ok(());
        };

        let protocol = bitwise_protocol(op);
        let lhs = lhs.clone();
        let rhs = rhs.clone();

        let mut args = DynGuardedArgs::new((&rhs,));

        if let CallResult::Unsupported(lhs) =
            self.call_instance_fn(Isolated::None, lhs, &protocol, &mut args, out)?
        {
            return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                op: protocol.name,
                lhs: lhs.type_info(),
                rhs: rhs.type_info(),
            }));
        }

        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_shift(
        &mut self,
        op: InstShiftOp,
        lhs: Address,
        rhs: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let (lhs, rhs) = 'fallback: {
            let inline = {
                match self.stack.pair(lhs, rhs)? {
                    Pair::Same(value) => match value.as_mut() {
                        Repr::Inline(Inline::Unsigned(value)) => {
                            let shift =
                                u32::try_from(*value).ok().ok_or_else(|| shift_error(op))?;
                            let value =
                                eval_shift_u64(op, *value, shift).ok_or_else(|| shift_error(op))?;
                            Inline::Unsigned(value)
                        }
                        Repr::Inline(Inline::Signed(value)) => {
                            let shift =
                                u32::try_from(*value).ok().ok_or_else(|| shift_error(op))?;
                            let value =
                                eval_shift_i64(op, *value, shift).ok_or_else(|| shift_error(op))?;
                            Inline::Signed(value)
                        }
                        Repr::Any(..) => break 'fallback (value.clone(), value.clone()),
                        value => {
                            let protocol = shift_protocol(op);
                            return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                                op: protocol.name,
                                lhs: value.type_info(),
                                rhs: value.type_info(),
                            }));
                        }
                    },
                    Pair::Pair(lhs, rhs) => match (lhs.as_mut(), rhs.as_ref()) {
                        (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(rhs)) => {
                            let rhs = rhs.as_integer()?;
                            let value =
                                eval_shift_u64(op, *lhs, rhs).ok_or_else(|| shift_error(op))?;
                            Inline::Unsigned(value)
                        }
                        (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(rhs)) => {
                            let rhs = rhs.as_integer()?;
                            let value =
                                eval_shift_i64(op, *lhs, rhs).ok_or_else(|| shift_error(op))?;
                            Inline::Signed(value)
                        }
                        (Repr::Any(..), _) => {
                            break 'fallback (lhs.clone(), rhs.clone());
                        }
                        (lhs, rhs) => {
                            let protocol = shift_protocol(op);
                            return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                                op: protocol.name,
                                lhs: lhs.type_info(),
                                rhs: rhs.type_info(),
                            }));
                        }
                    },
                }
            };

            self.store(out, inline)?;
            return Ok(());
        };

        let protocol = shift_protocol(op);
        let mut args = DynGuardedArgs::new((rhs.clone(),));

        if let CallResult::Unsupported(lhs) =
            self.call_instance_fn(Isolated::None, lhs, &protocol, &mut args, out)?
        {
            return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                op: protocol.name,
                lhs: lhs.type_info(),
                rhs: rhs.type_info(),
            }));
        }

        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_assign_arithmetic(
        &mut self,
        op: InstArithmeticOp,
        target: InstTarget,
        rhs: Address,
    ) -> Result<(), VmError> {
        match target {
            InstTarget::Address(addr) => match self.stack.pair(addr, rhs)? {
                Pair::Pair(lhs, rhs) => match (lhs.as_mut(), rhs.as_ref()) {
                    (Repr::Inline(Inline::Float(lhs)), Repr::Inline(Inline::Float(rhs))) => {
                        if matches!(op, InstArithmeticOp::Add) {
                            *lhs += *rhs;
                        } else if matches!(op, InstArithmeticOp::Sub) {
                            *lhs -= *rhs;
                        } else {
                            *lhs = eval_arithmetic_f64(op, *lhs, *rhs);
                        }
                        return Ok(());
                    }
                    (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(Inline::Signed(rhs))) => {
                        let out = if matches!(op, InstArithmeticOp::Add) {
                            lhs.checked_add(*rhs)
                        } else if matches!(op, InstArithmeticOp::Sub) {
                            lhs.checked_sub(*rhs)
                        } else {
                            eval_arithmetic_i64(op, *lhs, *rhs)
                        }
                        .ok_or_else(|| arithmetic_error(op, i128::from(*rhs)))?;
                        *lhs = out;
                        return Ok(());
                    }
                    (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(Inline::Unsigned(rhs))) => {
                        let out = if matches!(op, InstArithmeticOp::Add) {
                            lhs.checked_add(*rhs)
                        } else if matches!(op, InstArithmeticOp::Sub) {
                            lhs.checked_sub(*rhs)
                        } else {
                            eval_arithmetic_u64(op, *lhs, *rhs)
                        }
                        .ok_or_else(|| arithmetic_error(op, i128::from(*rhs)))?;
                        *lhs = out;
                        return Ok(());
                    }
                    _ => {}
                },
                Pair::Same(value) => match value.as_mut() {
                    Repr::Inline(Inline::Float(value)) => {
                        *value = eval_arithmetic_f64(op, *value, *value);
                        return Ok(());
                    }
                    Repr::Inline(Inline::Signed(value)) => {
                        let out = eval_arithmetic_i64(op, *value, *value)
                            .ok_or_else(|| arithmetic_error(op, i128::from(*value)))?;
                        *value = out;
                        return Ok(());
                    }
                    Repr::Inline(Inline::Unsigned(value)) => {
                        let out = eval_arithmetic_u64(op, *value, *value)
                            .ok_or_else(|| arithmetic_error(op, i128::from(*value)))?;
                        *value = out;
                        return Ok(());
                    }
                    _ => {}
                },
            },
            InstTarget::Field(lhs_addr, slot) => {
                if let (Repr::Dynamic(data), Repr::Inline(rhs_inline)) = (
                    self.stack.at(lhs_addr).as_ref(),
                    self.stack.at(rhs).as_ref(),
                ) {
                    let rtti = data.rtti();

                    if matches!(rtti.kind, RttiKind::Struct) {
                        let rtti_ptr = Arc::as_ptr(rtti) as usize;

                        if let Some(index) = self.field_cache.get(rtti_ptr, slot) {
                            if data.try_assign_arithmetic_at(index, op, *rhs_inline)? {
                                return Ok(());
                            }
                        }
                    }
                }
            }
            InstTarget::TupleField(..) => {}
        }

        self.op_assign_arithmetic_slow(op, target, rhs)
    }

    #[cold]
    #[inline(never)]
    fn op_assign_arithmetic_slow(
        &mut self,
        op: InstArithmeticOp,
        target: InstTarget,
        rhs: Address,
    ) -> Result<(), VmError> {
        let fallback = match target_value(
            &mut self.stack,
            &self.unit,
            &mut self.field_cache,
            target,
            rhs,
        )? {
            TargetValue::Same(value) => match value.as_mut() {
                Repr::Inline(Inline::Float(value)) => {
                    *value = eval_arithmetic_f64(op, *value, *value);
                    return Ok(());
                }
                Repr::Inline(Inline::Signed(value)) => {
                    let out = eval_arithmetic_i64(op, *value, *value)
                        .ok_or_else(|| arithmetic_error(op, i128::from(*value)))?;
                    *value = out;
                    return Ok(());
                }
                Repr::Inline(Inline::Unsigned(value)) => {
                    let out = eval_arithmetic_u64(op, *value, *value)
                        .ok_or_else(|| arithmetic_error(op, i128::from(*value)))?;
                    *value = out;
                    return Ok(());
                }
                Repr::Any(..) => TargetFallback::Value(value.clone(), value.clone()),
                value => {
                    let protocol = assign_arithmetic_protocol(op);
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: value.type_info(),
                        rhs: value.type_info(),
                    }));
                }
            },
            TargetValue::Pair(mut lhs, rhs) => match (lhs.as_mut(), rhs.as_ref()) {
                (Repr::Inline(Inline::Float(lhs)), Repr::Inline(Inline::Float(rhs))) => {
                    if matches!(op, InstArithmeticOp::Add) {
                        *lhs += *rhs;
                    } else if matches!(op, InstArithmeticOp::Sub) {
                        *lhs -= *rhs;
                    } else {
                        *lhs = eval_arithmetic_f64(op, *lhs, *rhs);
                    }
                    return Ok(());
                }
                (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(Inline::Signed(rhs))) => {
                    let out = if matches!(op, InstArithmeticOp::Add) {
                        lhs.checked_add(*rhs)
                    } else if matches!(op, InstArithmeticOp::Sub) {
                        lhs.checked_sub(*rhs)
                    } else {
                        eval_arithmetic_i64(op, *lhs, *rhs)
                    }
                    .ok_or_else(|| arithmetic_error(op, i128::from(*rhs)))?;
                    *lhs = out;
                    return Ok(());
                }
                (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(Inline::Unsigned(rhs))) => {
                    let out = if matches!(op, InstArithmeticOp::Add) {
                        lhs.checked_add(*rhs)
                    } else if matches!(op, InstArithmeticOp::Sub) {
                        lhs.checked_sub(*rhs)
                    } else {
                        eval_arithmetic_u64(op, *lhs, *rhs)
                    }
                    .ok_or_else(|| arithmetic_error(op, i128::from(*rhs)))?;
                    *lhs = out;
                    return Ok(());
                }
                (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(rhs)) => {
                    let rhs = rhs.as_integer()?;
                    let out = eval_arithmetic_i64(op, *lhs, rhs)
                        .ok_or_else(|| arithmetic_error(op, i128::from(rhs)))?;
                    *lhs = out;
                    return Ok(());
                }
                (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(rhs)) => {
                    let rhs = rhs.as_integer()?;
                    let out = eval_arithmetic_u64(op, *lhs, rhs)
                        .ok_or_else(|| arithmetic_error(op, i128::from(rhs)))?;
                    *lhs = out;
                    return Ok(());
                }
                (Repr::Any(..), _) => TargetFallback::Value(lhs.clone(), rhs.clone()),
                (lhs, rhs) => {
                    let protocol = assign_arithmetic_protocol(op);
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: lhs.type_info(),
                        rhs: rhs.type_info(),
                    }));
                }
            },
            TargetValue::Fallback(fallback) => fallback,
        };

        let protocol = assign_arithmetic_protocol(op);
        self.target_fallback_assign(fallback, &protocol)
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_assign_bitwise(
        &mut self,
        op: InstBitwiseOp,
        target: InstTarget,
        rhs: Address,
    ) -> Result<(), VmError> {
        let fallback = match target_value(
            &mut self.stack,
            &self.unit,
            &mut self.field_cache,
            target,
            rhs,
        )? {
            TargetValue::Same(value) => match value.as_mut() {
                Repr::Inline(Inline::Unsigned(value)) => {
                    *value = eval_bitwise_u64(op, *value, *value);
                    return Ok(());
                }
                Repr::Inline(Inline::Signed(value)) => {
                    *value = eval_bitwise_i64(op, *value, *value);
                    return Ok(());
                }
                Repr::Inline(Inline::Bool(value)) => {
                    *value = eval_bitwise_bool(op, *value, *value);
                    return Ok(());
                }
                Repr::Any(..) => TargetFallback::Value(value.clone(), value.clone()),
                value => {
                    let protocol = assign_bitwise_protocol(op);
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: value.type_info(),
                        rhs: value.type_info(),
                    }));
                }
            },
            TargetValue::Pair(mut lhs, rhs) => match (lhs.as_mut(), rhs.as_ref()) {
                (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(rhs)) => {
                    let rhs = rhs.as_integer()?;
                    *lhs = eval_bitwise_u64(op, *lhs, rhs);
                    return Ok(());
                }
                (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(rhs)) => {
                    let rhs = rhs.as_integer()?;
                    *lhs = eval_bitwise_i64(op, *lhs, rhs);
                    return Ok(());
                }
                (Repr::Inline(Inline::Bool(lhs)), Repr::Inline(Inline::Bool(rhs))) => {
                    *lhs = eval_bitwise_bool(op, *lhs, *rhs);
                    return Ok(());
                }
                (Repr::Any(..), ..) => TargetFallback::Value(lhs.clone(), rhs.clone()),
                (lhs, rhs) => {
                    let protocol = assign_bitwise_protocol(op);
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: lhs.type_info(),
                        rhs: rhs.type_info(),
                    }));
                }
            },
            TargetValue::Fallback(fallback) => fallback,
        };

        let protocol = assign_bitwise_protocol(op);
        self.target_fallback_assign(fallback, &protocol)
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_assign_shift(
        &mut self,
        op: InstShiftOp,
        target: InstTarget,
        rhs: Address,
    ) -> Result<(), VmError> {
        let fallback = match target_value(
            &mut self.stack,
            &self.unit,
            &mut self.field_cache,
            target,
            rhs,
        )? {
            TargetValue::Same(value) => match value.as_mut() {
                Repr::Inline(Inline::Unsigned(value)) => {
                    let shift = u32::try_from(*value).ok().ok_or_else(|| shift_error(op))?;
                    let out = eval_shift_u64(op, *value, shift).ok_or_else(|| shift_error(op))?;
                    *value = out;
                    return Ok(());
                }
                Repr::Inline(Inline::Signed(value)) => {
                    let shift = u32::try_from(*value).ok().ok_or_else(|| shift_error(op))?;
                    let out = eval_shift_i64(op, *value, shift).ok_or_else(|| shift_error(op))?;
                    *value = out;
                    return Ok(());
                }
                Repr::Any(..) => TargetFallback::Value(value.clone(), value.clone()),
                value => {
                    let protocol = assign_shift_protocol(op);
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: value.type_info(),
                        rhs: value.type_info(),
                    }));
                }
            },
            TargetValue::Pair(mut lhs, rhs) => match (lhs.as_mut(), rhs.as_ref()) {
                (Repr::Inline(Inline::Unsigned(lhs)), Repr::Inline(rhs)) => {
                    let rhs = rhs.as_integer()?;
                    let out = eval_shift_u64(op, *lhs, rhs).ok_or_else(|| shift_error(op))?;
                    *lhs = out;
                    return Ok(());
                }
                (Repr::Inline(Inline::Signed(lhs)), Repr::Inline(rhs)) => {
                    let rhs = rhs.as_integer()?;
                    let out = eval_shift_i64(op, *lhs, rhs).ok_or_else(|| shift_error(op))?;
                    *lhs = out;
                    return Ok(());
                }
                (Repr::Any(..), _) => TargetFallback::Value(lhs.clone(), rhs.clone()),
                (lhs, rhs) => {
                    let protocol = assign_shift_protocol(op);
                    return Err(VmError::new(VmErrorKind::UnsupportedBinaryOperation {
                        op: protocol.name,
                        lhs: lhs.type_info(),
                        rhs: rhs.type_info(),
                    }));
                }
            },
            TargetValue::Fallback(fallback) => fallback,
        };

        let protocol = assign_shift_protocol(op);
        self.target_fallback_assign(fallback, &protocol)
    }

    /// Perform an index set operation.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_index_set(
        &mut self,
        target: Address,
        index: Address,
        value: Address,
    ) -> Result<(), VmError> {
        let target = self.stack.at(target);
        let index = self.stack.at(index);
        let value = self.stack.at(value);

        if let Some(field) = index.try_borrow_ref::<String>()? {
            if Self::try_object_slot_index_set(target, &field, value, &mut self.worklist)? {
                return Ok(());
            }
        }

        let target = target.clone();
        let index = index.clone();
        let value = value.clone();

        let mut args = DynGuardedArgs::new((&index, &value));

        if let CallResult::Unsupported(target) = self.call_instance_fn(
            Isolated::None,
            target,
            &Protocol::INDEX_SET,
            &mut args,
            Output::discard(),
        )? {
            return Err(VmError::new(VmErrorKind::UnsupportedIndexSet {
                target: target.type_info(),
                index: index.type_info(),
                value: value.type_info(),
            }));
        }

        Ok(())
    }

    #[inline]
    #[tracing::instrument(skip(self, return_value))]
    fn op_return_internal(&mut self, return_value: Value) -> Result<Option<Output>, VmError> {
        let (exit, out) = self.pop_call_frame()?;

        let out = if let Some(out) = out {
            self.store(out, return_value)?;
            out
        } else {
            let addr = self.stack.addr();
            self.stack.push(return_value)?;
            addr.output()
        };

        Ok(exit.then_some(out))
    }

    /// The error for calling a function which neither the unit nor the
    /// context has, naming it when a declaration source declared it.
    #[cold]
    fn missing_function(&self, hash: Hash) -> VmError {
        let Some(item) = self.unit.debug_info().and_then(|d| d.declared(hash)) else {
            return VmError::new(VmErrorKind::MissingFunction { hash });
        };

        match item.try_clone() {
            Ok(item) => VmError::new(VmErrorKind::MissingDeclaredFunction { item, hash }),
            Err(error) => VmError::from(error),
        }
    }

    fn lookup_function_by_hash(&self, hash: Hash) -> Result<Function, VmErrorKind> {
        let Some(info) = self.unit.function(&hash) else {
            let Some(handler) = self.context.function(&hash) else {
                if let Some(item) = self.unit.debug_info().and_then(|d| d.declared(hash)) {
                    return Err(VmErrorKind::MissingDeclaredFunction {
                        item: item.try_clone()?,
                        hash,
                    });
                }

                return Err(VmErrorKind::MissingContextFunction { hash });
            };

            return Ok(Function::from_handler(
                handler.clone(),
                self.random.source()?.clone(),
                hash,
            ));
        };

        let f = match info {
            UnitFn::Offset {
                offset, call, args, ..
            } => Function::from_vm_offset(
                self.context.clone(),
                self.unit.clone(),
                self.globals.clone(),
                self.random.source()?.clone(),
                *offset,
                *call,
                *args,
                hash,
            ),
            UnitFn::EmptyStruct { hash } => {
                let Some(rtti) = self.unit.lookup_rtti(hash) else {
                    return Err(VmErrorKind::MissingRtti { hash: *hash });
                };

                Function::from_unit_struct(rtti.clone())
            }
            UnitFn::TupleStruct { hash, args } => {
                let Some(rtti) = self.unit.lookup_rtti(hash) else {
                    return Err(VmErrorKind::MissingRtti { hash: *hash });
                };

                Function::from_tuple_struct(rtti.clone(), *args)
            }
        };

        Ok(f)
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_return(&mut self, addr: Address) -> Result<Option<Output>, VmError> {
        let return_value = match self.stack.at_mut(addr) {
            Ok(slot) => Value::take(slot),
            Err(_) => Value::empty(),
        };
        self.op_return_internal(return_value)
    }

    #[cfg_attr(feature = "bench", inline(never))]
    #[tracing::instrument(skip(self))]
    fn op_return_unit(&mut self) -> Result<Option<Output>, VmError> {
        let (exit, out) = self.pop_call_frame()?;

        let out = if let Some(out) = out {
            self.store(out, ())?;
            out
        } else {
            let addr = self.stack.addr();
            self.stack.push(())?;
            addr.output()
        };

        Ok(exit.then_some(out))
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_load_instance_fn(
        &mut self,
        addr: Address,
        hash: Hash,
        out: Output,
    ) -> Result<(), VmError> {
        let instance = self.stack.at(addr);
        let ty = instance.type_hash();
        let hash = Hash::associated_function(ty, hash);
        self.store(out, || Type::new(hash))?;
        Ok(())
    }

    /// Perform an index get operation.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_index_get(
        &mut self,
        target: Address,
        index: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let value = 'store: {
            let index = self.stack.at(index);
            let target = self.stack.at(target);

            if let (Repr::Any(any), Repr::Inline(inline)) = (target.as_ref(), index.as_ref()) {
                let idx = match inline {
                    Inline::Signed(i) if *i >= 0 => usize::try_from(*i).ok(),
                    Inline::Unsigned(i) => usize::try_from(*i).ok(),
                    _ => None,
                };

                if let Some(idx) = idx {
                    if let Ok(Some(Some(value))) =
                        any.with_ref::<runtime::Vec, _>(|vec| vec.get(idx).cloned())
                    {
                        break 'store value;
                    }
                }
            }

            match index.as_ref() {
                Repr::Inline(inline) => {
                    let index = inline.as_integer::<usize>()?;

                    if let Some(value) = Self::try_tuple_like_index_get(target, index)? {
                        break 'store value;
                    }
                }
                Repr::Any(value) => {
                    if let Some(index) = value.try_borrow_ref::<String>()? {
                        if let Some(value) =
                            Self::try_object_like_index_get(target, index.as_str())?
                        {
                            break 'store value;
                        }
                    }
                }
                _ => {}
            }

            let target = target.clone();
            let index = index.clone();

            let mut args = DynGuardedArgs::new((&index,));

            if let CallResult::Unsupported(target) =
                self.call_instance_fn(Isolated::None, target, &Protocol::INDEX_GET, &mut args, out)?
            {
                return Err(VmError::new(VmErrorKind::UnsupportedIndexGet {
                    target: target.type_info(),
                    index: index.type_info(),
                }));
            }

            return Ok(());
        };

        self.store(out, value)?;
        Ok(())
    }

    /// Perform an index get operation specialized for tuples.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_tuple_index_set(
        &mut self,
        target: Address,
        index: usize,
        value: Address,
    ) -> Result<(), VmError> {
        let value = self.stack.at(value);
        let target = self.stack.at(target);

        if Self::try_tuple_like_index_set(target, index, value, &mut self.worklist)? {
            return Ok(());
        }

        Err(VmError::new(VmErrorKind::UnsupportedTupleIndexSet {
            target: target.type_info(),
        }))
    }

    /// Perform an index get operation specialized for tuples, with the index
    /// counted from the end.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_tuple_index_get_back_at(
        &mut self,
        addr: Address,
        index: usize,
        out: Output,
    ) -> Result<(), VmError> {
        let target = self.stack.at(addr);

        let value = match target.as_ref() {
            Repr::Any(any) => match any.type_hash() {
                runtime::Vec::HASH => any
                    .borrow_ref::<runtime::Vec>()?
                    .iter()
                    .nth_back(index)
                    .cloned(),
                runtime::OwnedTuple::HASH => any
                    .borrow_ref::<runtime::OwnedTuple>()?
                    .iter()
                    .nth_back(index)
                    .cloned(),
                _ => None,
            },
            _ => None,
        };

        let Some(value) = value else {
            return Err(VmError::new(VmErrorKind::UnsupportedTupleIndexGet {
                target: target.type_info(),
                index,
            }));
        };

        self.store(out, value)?;
        Ok(())
    }

    /// Perform an index get operation specialized for tuples.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_tuple_index_get_at(
        &mut self,
        addr: Address,
        index: usize,
        out: Output,
    ) -> Result<(), VmError> {
        let value = self.stack.at(addr);

        if let Some(value) = Self::try_tuple_like_index_get(value, index)? {
            self.store(out, value)?;
            return Ok(());
        }

        let value = value.clone();

        if let CallResult::Unsupported(value) =
            self.call_index_fn(&Protocol::GET, value, index, &mut (), out)?
        {
            return Err(VmError::new(VmErrorKind::UnsupportedTupleIndexGet {
                target: value.type_info(),
                index,
            }));
        }

        Ok(())
    }

    /// Perform a specialized index set operation on an object.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_object_index_set(
        &mut self,
        target: Address,
        slot: usize,
        value: Address,
    ) -> Result<(), VmError> {
        let target = self.stack.at(target);
        let value = self.stack.at(value);

        if let Repr::Dynamic(data) = target.as_ref() {
            let rtti = data.rtti();

            if matches!(rtti.kind, RttiKind::Struct) {
                let rtti_ptr = Arc::as_ptr(rtti) as usize;

                if let Some(index) = self.field_cache.get(rtti_ptr, slot) {
                    let v = if let Repr::Inline(inline) = value.as_ref() {
                        Value::from(*inline)
                    } else {
                        value.clone()
                    };

                    if data.set_at(index, v, &mut self.worklist)? {
                        return Ok(());
                    }
                }

                let Some(field) = self.unit.lookup_string(slot) else {
                    return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
                };

                if let Some(&index) = rtti.fields.get(field.as_str()) {
                    if self
                        .unit
                        .lookup_rtti(&rtti.hash)
                        .is_some_and(|u| Arc::ptr_eq(u, rtti))
                    {
                        self.field_cache.insert(rtti_ptr, slot, index);
                    }

                    let v = if let Repr::Inline(inline) = value.as_ref() {
                        Value::from(*inline)
                    } else {
                        value.clone()
                    };

                    if data.set_at(index, v, &mut self.worklist)? {
                        return Ok(());
                    }
                }

                return Err(VmError::new(VmErrorKind::MissingField {
                    target: data.type_info(),
                    field: field.as_str().try_to_owned()?,
                }));
            }
        }

        let Some(field) = self.unit.lookup_string(slot) else {
            return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
        };

        if let Repr::Any(any) = target.as_ref() {
            if any.type_hash() == Object::HASH {
                let mut object = any.borrow_mut::<Object>()?;

                let position =
                    object_position(&object, &self.unit, &mut self.field_cache, slot, field);

                let old = match position {
                    Some(position) => object.get_at_mut(position),
                    None => object.get_mut(field.as_str()),
                };

                if let Some(old) = old {
                    self.worklist.replace(old, value.clone());
                } else {
                    object.insert(field.as_str().try_to_owned()?, value.clone())?;
                }

                return Ok(());
            }
        }

        if Self::try_object_slot_index_set(target, field, value, &mut self.worklist)? {
            return Ok(());
        }

        let target = target.clone();
        let value = value.clone();

        let hash = field.hash();

        let mut args = DynGuardedArgs::new((value,));

        let result =
            self.call_field_fn(&Protocol::SET, target, hash, &mut args, Output::discard())?;

        if let CallResult::Unsupported(target) = result {
            let Some(field) = self.unit.lookup_string(slot) else {
                return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
            };

            return Err(VmError::new(VmErrorKind::UnsupportedObjectSlotIndexSet {
                target: target.type_info(),
                field: field.clone(),
            }));
        };

        Ok(())
    }

    /// Perform a specialized index get operation on an object.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_object_index_get_at(
        &mut self,
        addr: Address,
        slot: usize,
        out: Output,
    ) -> Result<(), VmError> {
        let target = self.stack.at(addr);

        if let Repr::Dynamic(data) = target.as_ref() {
            let rtti = data.rtti();

            if matches!(rtti.kind, RttiKind::Struct) {
                let rtti_ptr = Arc::as_ptr(rtti) as usize;

                if let Some(index) = self.field_cache.get(rtti_ptr, slot) {
                    if let Some(value) = data.get_clone(index)? {
                        self.store(out, value)?;
                        return Ok(());
                    }
                }

                let Some(field) = self.unit.lookup_string(slot) else {
                    return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
                };

                let Some(&index) = rtti.fields.get(field.as_str()) else {
                    return Err(VmError::new(VmErrorKind::ObjectIndexMissing { slot }));
                };

                if self
                    .unit
                    .lookup_rtti(&rtti.hash)
                    .is_some_and(|u| Arc::ptr_eq(u, rtti))
                {
                    self.field_cache.insert(rtti_ptr, slot, index);
                }

                let Some(value) = data.get_clone(index)? else {
                    return Err(VmError::new(VmErrorKind::ObjectIndexMissing { slot }));
                };

                self.store(out, value)?;
                return Ok(());
            }
        }

        let Some(index) = self.unit.lookup_string(slot) else {
            return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
        };

        match target.as_ref() {
            Repr::Any(value) if value.type_hash() == Object::HASH => {
                let object = value.borrow_ref::<Object>()?;

                let value = match object_position(
                    &object,
                    &self.unit,
                    &mut self.field_cache,
                    slot,
                    index,
                ) {
                    Some(position) => object.get_at(position),
                    None => object.get(index.as_str()),
                };

                let Some(value) = value else {
                    return Err(VmError::new(VmErrorKind::ObjectIndexMissing { slot }));
                };

                let value = value.clone();
                self.store(out, value)?;
                return Ok(());
            }
            Repr::Any(..) => {}
            target => {
                return Err(VmError::new(VmErrorKind::UnsupportedObjectSlotIndexGet {
                    target: target.type_info(),
                    field: index.clone(),
                }));
            }
        }

        let target = target.clone();

        if let CallResult::Unsupported(target) =
            self.call_field_fn(&Protocol::GET, target, index.hash(), &mut (), out)?
        {
            let Some(field) = self.unit.lookup_string(slot) else {
                return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
            };

            return Err(VmError::new(VmErrorKind::UnsupportedObjectSlotIndexGet {
                target: target.type_info(),
                field: field.clone(),
            }));
        }

        Ok(())
    }

    /// Operation to allocate an object.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_object(&mut self, addr: Address, slot: usize, out: Output) -> Result<(), VmError> {
        let Some(keys) = self.unit.lookup_object_keys(slot) else {
            return Err(VmError::new(VmErrorKind::MissingStaticObjectKeys { slot }));
        };

        let object = if keys.is_empty() {
            Object::new()
        } else if keys.len() <= MAX_SHARED_KEYS {
            let values = self.stack.slice_at_mut(addr, keys.len())?;
            Object::with_keys(keys.clone(), slot, values)?
        } else {
            let mut object = Object::with_capacity(keys.len())?;
            let values = self.stack.slice_at_mut(addr, keys.len())?;

            for (key, value) in keys.iter().zip(values) {
                object.insert(key.try_clone()?, take(value))?;
            }

            object
        };

        self.store(out, object)?;
        Ok(())
    }

    /// Operation to allocate an object.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_range(&mut self, range: InstRange, out: Output) -> Result<(), VmError> {
        let value = match range {
            InstRange::RangeFrom { start } => {
                let s = self.stack.at(start).clone();
                Value::new(RangeFrom::new(s.clone()))?
            }
            InstRange::RangeFull => Value::new(RangeFull::new())?,
            InstRange::RangeInclusive { start, end } => {
                let s = self.stack.at(start).clone();
                let e = self.stack.at(end).clone();
                Value::new(RangeInclusive::new(s.clone(), e.clone()))?
            }
            InstRange::RangeToInclusive { end } => {
                let e = self.stack.at(end).clone();
                Value::new(RangeToInclusive::new(e.clone()))?
            }
            InstRange::RangeTo { end } => {
                let e = self.stack.at(end).clone();
                Value::new(RangeTo::new(e.clone()))?
            }
            InstRange::Range { start, end } => {
                let s = self.stack.at(start).clone();
                let e = self.stack.at(end).clone();
                Value::new(Range::new(s.clone(), e.clone()))?
            }
        };

        self.store(out, value)?;
        Ok(())
    }

    /// Operation to allocate an object struct.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_struct(&mut self, addr: Address, hash: Hash, out: Output) -> Result<(), VmError> {
        let Some(rtti) = self.unit.lookup_rtti(&hash) else {
            return Err(VmError::new(VmErrorKind::MissingRtti { hash }));
        };

        let values = self.stack.slice_at_mut(addr, rtti.fields.len())?;
        let value = AnySequence::new(rtti.clone(), values.iter_mut().map(take))?;
        self.store(out, value)?;
        Ok(())
    }

    /// Operation to allocate a constant value from an array of values.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_const_construct(
        &mut self,
        addr: Address,
        hash: Hash,
        count: usize,
        out: Output,
    ) -> Result<(), VmError> {
        let values = self.stack.slice_at_mut(addr, count)?;

        let Some(construct) = self.context.construct(&hash) else {
            return Err(VmError::new(VmErrorKind::MissingConstantConstructor {
                hash,
            }));
        };

        let value = construct.runtime_construct(values)?;
        self.store(out, value)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_string(&mut self, slot: usize, out: Output) -> Result<(), VmError> {
        let Some(string) = self.unit.lookup_string(slot) else {
            return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
        };

        // The string is borrowed from the unit, so the stack and the worklist
        // are reached as the separate fields they are.
        self.stack
            .store_with(out, string.as_str(), &mut self.worklist)?;
        Ok(())
    }

    /// Resolve the name of a static slot from debug information, if it's
    /// available, so that diagnostics can refer to it by name.
    fn global_name(&self, slot: usize) -> Option<ItemBuf> {
        let debug = self.unit.debug_info()?;
        debug.global(slot)?.path.try_clone().ok()
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_global_get(&mut self, slot: usize, out: Output) -> Result<(), VmError> {
        let value = match self.globals.try_get_at(slot) {
            Ok(Some(value)) => value,
            Ok(None) => {
                // The slot exists but has never been assigned, so evaluate the
                // initializer declared for it, if it has one.
                let Some(init) = self.unit.global_init(slot) else {
                    return Err(VmError::new(VmErrorKind::UninitializedGlobal {
                        slot,
                        name: self.global_name(slot),
                    }));
                };

                let cx = UnitConstContext {
                    context: &*self.context,
                    unit: &*self.unit,
                };

                let value = init.to_value_with(&cx)?;
                self.globals.set_at(slot, value.clone()).map_err(|_| {
                    VmError::new(VmErrorKind::BadGlobalSlot {
                        slot,
                        name: self.global_name(slot),
                    })
                })?;
                value
            }
            Err(..) => {
                let name = self.global_name(slot);

                return Err(VmError::new(if self.globals.is_configured() {
                    VmErrorKind::BadGlobalSlot { slot, name }
                } else {
                    VmErrorKind::MissingGlobals { slot, name }
                }));
            }
        };

        self.store(out, value)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_global_set(&mut self, slot: usize, value: Address) -> Result<(), VmError> {
        let value = self.stack.at(value).clone();

        self.globals.set_at(slot, value).map_err(|_| {
            let name = self.global_name(slot);

            VmError::new(if self.globals.is_configured() {
                VmErrorKind::BadGlobalSlot { slot, name }
            } else {
                VmErrorKind::MissingGlobals { slot, name }
            })
        })?;

        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_bytes(&mut self, slot: usize, out: Output) -> Result<(), VmError> {
        let Some(bytes) = self.unit.lookup_bytes(slot) else {
            return Err(VmError::new(VmErrorKind::MissingStaticBytes { slot }));
        };

        // As above, the bytes are borrowed from the unit.
        self.stack.store_with(out, bytes, &mut self.worklist)?;
        Ok(())
    }

    /// Optimize operation to perform string concatenation.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_string_concat(
        &mut self,
        addr: Address,
        len: usize,
        size_hint: usize,
        out: Output,
    ) -> Result<(), VmError> {
        let values = self.stack.slice_at(addr, len)?;
        let values = values.iter().cloned().try_collect::<alloc::Vec<_>>()?;

        // The hint is read from the unit, which is not always this
        // compiler's own estimate - a `.rnc` is loaded from disk.
        let mut s = String::try_with_capacity(hint_capacity(size_hint))?;

        Formatter::format_with(&mut s, |f| {
            for value in values {
                value.display_fmt_with(f, &mut *self)?;
            }

            Ok::<_, VmError>(())
        })?;

        self.store(out, s)?;
        Ok(())
    }

    /// Push a format specification onto the stack.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_format(&mut self, addr: Address, spec: FormatSpec, out: Output) -> Result<(), VmError> {
        let value = self.stack.at(addr).clone();
        self.store(out, || Format { value, spec })?;
        Ok(())
    }

    /// Perform the try operation on the given stack location.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_try(&mut self, addr: Address, out: Output) -> Result<Option<Output>, VmError> {
        let result = 'out: {
            let value = {
                let value = self.stack.at(addr);

                if let Repr::Any(value) = value.as_ref() {
                    match value.type_hash() {
                        Result::<Value, Value>::HASH => {
                            let result = value.borrow_ref::<Result<Value, Value>>()?;
                            break 'out result::result_try(&result)?;
                        }
                        Option::<Value>::HASH => {
                            let option = value.borrow_ref::<Option<Value>>()?;
                            break 'out option::option_try(&option)?;
                        }
                        _ => {}
                    }
                }

                value.clone()
            };

            match self.try_call_protocol_fn(&Protocol::TRY, value, &mut ())? {
                CallResultOnly::Ok(value) => ControlFlow::from_value(value)?,
                CallResultOnly::Unsupported(target) => {
                    return Err(VmError::new(VmErrorKind::UnsupportedTryOperand {
                        actual: target.type_info(),
                    }));
                }
            }
        };

        match result {
            ControlFlow::Continue(value) => {
                self.store(out, value)?;
                Ok(None)
            }
            ControlFlow::Break(error) => Ok(self.op_return_internal(error)?),
        }
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_eq_character(&mut self, addr: Address, value: char, out: Output) -> Result<(), VmError> {
        let v = self.stack.at(addr);

        let is_match = match v.as_inline() {
            Some(Inline::Char(actual)) => *actual == value,
            _ => false,
        };

        self.store(out, is_match)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_eq_unsigned(&mut self, addr: Address, value: u64, out: Output) -> Result<(), VmError> {
        let v = self.stack.at(addr);

        let is_match = match v.as_inline() {
            Some(Inline::Unsigned(actual)) => *actual == value,
            _ => false,
        };

        self.store(out, is_match)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_eq_signed(&mut self, addr: Address, value: i64, out: Output) -> Result<(), VmError> {
        let is_match = match self.stack.at(addr).as_inline() {
            Some(Inline::Signed(actual)) => *actual == value,
            _ => false,
        };

        self.store(out, is_match)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_eq_bool(&mut self, addr: Address, value: bool, out: Output) -> Result<(), VmError> {
        let v = self.stack.at(addr);

        let is_match = match v.as_inline() {
            Some(Inline::Bool(actual)) => *actual == value,
            _ => false,
        };

        self.store(out, is_match)?;
        Ok(())
    }

    /// Test if the top of stack is equal to the string at the given static
    /// string slot.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_eq_string(&mut self, addr: Address, slot: usize, out: Output) -> Result<(), VmError> {
        let v = self.stack.at(addr);

        let is_match = 'out: {
            let Some(actual) = v.try_borrow_ref::<String>()? else {
                break 'out false;
            };

            let Some(string) = self.unit.lookup_string(slot) else {
                return Err(VmError::new(VmErrorKind::MissingStaticString { slot }));
            };

            actual.as_str() == string.as_str()
        };

        self.store(out, is_match)?;
        Ok(())
    }

    /// Test if the top of stack is equal to the string at the given static
    /// bytes slot.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_eq_bytes(&mut self, addr: Address, slot: usize, out: Output) -> Result<(), VmError> {
        let v = self.stack.at(addr);

        let is_match = 'out: {
            let Some(value) = v.try_borrow_ref::<Bytes>()? else {
                break 'out false;
            };

            let Some(bytes) = self.unit.lookup_bytes(slot) else {
                return Err(VmError::new(VmErrorKind::MissingStaticBytes { slot }));
            };

            value.as_slice() == bytes
        };

        self.store(out, is_match)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_match_type(
        &mut self,
        hash: Hash,
        variant_hash: Hash,
        addr: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let value = self.stack.at(addr);

        let type_hash = value.type_hash();

        let is_match = 'out: {
            if type_hash != hash {
                break 'out false;
            }

            // No variant to check.
            if variant_hash == Hash::EMPTY {
                break 'out true;
            }

            match value.as_ref() {
                Repr::Inline(Inline::Ordering(ordering)) => {
                    break 'out cmp::ordering_is_variant(*ordering, variant_hash);
                }
                Repr::Dynamic(value) => {
                    break 'out value.rtti().is(hash, variant_hash);
                }
                Repr::Any(any) => match hash {
                    Result::<Value, Value>::HASH => {
                        let result = any.borrow_ref::<Result<Value, Value>>()?;
                        break 'out result::is_variant(&result, variant_hash);
                    }
                    Option::<Value>::HASH => {
                        let option = any.borrow_ref::<Option<Value>>()?;
                        break 'out option::is_variant(&option, variant_hash);
                    }
                    _ => {}
                },
                _ => break 'out true,
            }

            let value = value.clone();

            match self.try_call_protocol_fn(
                &Protocol::IS_VARIANT,
                value,
                &mut Some((variant_hash,)),
            )? {
                CallResultOnly::Ok(value) => bool::from_value(value)?,
                CallResultOnly::Unsupported(..) => false,
            }
        };

        self.store(out, is_match)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_match_sequence(
        &mut self,
        hash: Hash,
        len: usize,
        exact: bool,
        addr: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let value = self.stack.at(addr);

        let type_hash = value.type_hash();

        let is_match = 'out: {
            if type_hash != hash {
                break 'out false;
            }

            let actual = match value.as_ref() {
                Repr::Inline(Inline::Unit) => 0,
                Repr::Any(any) => match type_hash {
                    runtime::Vec::HASH => any.borrow_ref::<runtime::Vec>()?.len(),
                    runtime::OwnedTuple::HASH => any.borrow_ref::<runtime::OwnedTuple>()?.len(),
                    _ => break 'out false,
                },
                _ => break 'out false,
            };

            actual >= len && (!exact || actual == len)
        };

        self.store(out, is_match)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_match_object(
        &mut self,
        slot: usize,
        exact: bool,
        addr: Address,
        out: Output,
    ) -> Result<(), VmError> {
        let is_match = 'is_match: {
            let Some(object) = self.stack.at(addr).try_borrow_ref::<Object>()? else {
                break 'is_match false;
            };

            let Some(keys) = self.unit.lookup_object_keys(slot) else {
                return Err(VmError::new(VmErrorKind::MissingStaticObjectKeys { slot }));
            };

            if object.len() < keys.len() || (exact && object.len() != keys.len()) {
                break 'is_match false;
            }

            for key in keys.iter() {
                if !object.contains_key(key.as_str()) {
                    break 'is_match false;
                }
            }

            true
        };

        self.store(out, is_match)?;
        Ok(())
    }

    /// Load a function as a value onto the stack.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_load_fn(&mut self, hash: Hash, out: Output) -> Result<(), VmError> {
        let function = self.lookup_function_by_hash(hash)?;
        self.store(out, function)?;
        Ok(())
    }

    /// Construct a closure on the top of the stack.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_closure(
        &mut self,
        hash: Hash,
        addr: Address,
        count: usize,
        out: Output,
    ) -> Result<(), VmError> {
        let Some(UnitFn::Offset {
            offset,
            call,
            args,
            captures: Some(captures),
        }) = self.unit.function(&hash)
        else {
            return Err(VmError::new(VmErrorKind::MissingFunction { hash }));
        };

        if *captures != count {
            return Err(VmError::new(VmErrorKind::BadEnvironmentCount {
                expected: *captures,
                actual: count,
            }));
        }

        let environment = self.stack.slice_at(addr, count)?;
        let environment = environment
            .iter()
            .cloned()
            .try_collect::<alloc::Vec<Value>>()?;
        let environment = environment.try_into_boxed_slice()?;

        let function = Function::from_vm_closure(
            self.context.clone(),
            self.unit.clone(),
            self.globals.clone(),
            self.random.source()?.clone(),
            *offset,
            *call,
            *args,
            environment,
            hash,
        );

        self.store(out, function)?;
        Ok(())
    }

    /// Implementation of a function call.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_call(
        &mut self,
        hash: Hash,
        addr: Address,
        args: usize,
        out: Output,
    ) -> Result<(), VmError> {
        let Some(info) = self.unit.function(&hash) else {
            let Some(handler) = self.context.function(&hash) else {
                return Err(self.missing_function(hash));
            };

            handler.call(&mut self.stack, addr, args, out)?;
            return Ok(());
        };

        match info {
            UnitFn::Offset {
                offset,
                call,
                args: expected,
                ..
            } => {
                check_args(args, *expected)?;
                self.call_offset_fn(*offset, *call, addr, args, Isolated::None, out)?;
            }
            UnitFn::EmptyStruct { hash } => {
                check_args(args, 0)?;

                let Some(rtti) = self.unit.lookup_rtti(hash) else {
                    return Err(VmError::new(VmErrorKind::MissingRtti { hash: *hash }));
                };

                // As above, the type information is borrowed from the unit.
                self.stack.store_with(
                    out,
                    || Value::empty_struct(rtti.clone()),
                    &mut self.worklist,
                )?;
            }
            UnitFn::TupleStruct {
                hash,
                args: expected,
            } => {
                check_args(args, *expected)?;

                let Some(rtti) = self.unit.lookup_rtti(hash) else {
                    return Err(VmError::new(VmErrorKind::MissingRtti { hash: *hash }));
                };

                let tuple = self.stack.slice_at_mut(addr, args)?;
                let data = tuple.iter_mut().map(take);
                let value = AnySequence::new(rtti.clone(), data)?;
                self.store(out, value)?;
            }
        }

        Ok(())
    }

    /// Call a function at the given offset with the given number of arguments.
    #[cfg_attr(feature = "bench", inline(never))]
    fn op_call_offset(
        &mut self,
        offset: usize,
        call: Call,
        addr: Address,
        args: usize,
        out: Output,
    ) -> Result<(), VmError> {
        self.call_offset_fn(offset, call, addr, args, Isolated::None, out)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_call_associated(
        &mut self,
        fn_hash: Hash,
        addr: Address,
        args: usize,
        out: Output,
    ) -> Result<(), VmError> {
        let instance = self.stack.at(addr);
        let type_hash = instance.type_hash();

        if !self.has_diagnostics {
            if let Some(handler) = self.assoc_cache.get(type_hash, fn_hash) {
                handler.call(&mut self.stack, addr, args, out)?;
                return Ok(());
            }
        }

        let hash = Hash::associated_function(type_hash, fn_hash);

        if let Some(handler) = self.context.function(&hash) {
            self.called_function_hook(hash)?;
            self.assoc_cache.insert(type_hash, fn_hash, handler.clone());
            handler.call(&mut self.stack, addr, args, out)?;
            return Ok(());
        }

        if let Some(UnitFn::Offset {
            offset,
            call,
            args: expected,
            ..
        }) = self.unit.function(&hash)
        {
            self.called_function_hook(hash)?;
            check_args(args, *expected)?;
            self.call_offset_fn(*offset, *call, addr, args, Isolated::None, out)?;
            return Ok(());
        }

        Err(VmError::new(VmErrorKind::MissingInstanceFunction {
            instance: instance.type_info(),
            hash,
        }))
    }

    #[cfg_attr(feature = "bench", inline(never))]
    #[tracing::instrument(skip(self))]
    fn op_call_fn(
        &mut self,
        function: Address,
        addr: Address,
        args: usize,
        out: Output,
    ) -> Result<Option<VmHalt>, VmError> {
        let function = self.stack.at(function);

        match function.as_ref() {
            Repr::Inline(Inline::Type(ty)) => {
                self.op_call(ty.into_hash(), addr, args, out)?;
                Ok(None)
            }
            Repr::Any(value) if value.type_hash() == Function::HASH => {
                let value = value.clone();
                let f = value.borrow_ref::<Function>()?;
                f.call_with_vm(self, addr, args, out)
            }
            value => Err(VmError::new(VmErrorKind::UnsupportedCallFn {
                actual: value.type_info(),
            })),
        }
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_iter_next(&mut self, addr: Address, jump: usize, out: Output) -> Result<(), VmError> {
        let value = self.stack.at(addr);

        let some = match value.as_ref() {
            Repr::Any(value) => match value.type_hash() {
                Option::<Value>::HASH => {
                    let option = value.borrow_ref::<Option<Value>>()?;

                    let Some(some) = &*option else {
                        self.ip = self.unit.translate(jump)?;
                        return Ok(());
                    };

                    some.clone()
                }
                _ => {
                    return Err(VmError::new(VmErrorKind::UnsupportedIterNextOperand {
                        actual: value.type_info(),
                    }));
                }
            },
            actual => {
                return Err(VmError::new(VmErrorKind::UnsupportedIterNextOperand {
                    actual: actual.type_info(),
                }));
            }
        };

        self.store(out, some)?;
        Ok(())
    }

    #[cfg_attr(feature = "bench", inline(never))]
    fn op_iter_range_next(
        &mut self,
        cur: Address,
        end: Address,
        jump: usize,
        out: Output,
    ) -> Result<(), VmError> {
        match (self.stack.at(cur).as_ref(), self.stack.at(end).as_ref()) {
            (Repr::Inline(Inline::Signed(c)), Repr::Inline(Inline::Signed(e))) => {
                let (c, e) = (*c, *e);

                if c >= e {
                    self.ip = self.unit.translate(jump)?;
                    return Ok(());
                }

                if let Repr::Inline(Inline::Signed(slot)) = self.stack.at_mut(cur)?.as_mut() {
                    *slot = c.wrapping_add(1);
                }

                self.store_inline(out, Inline::Signed(c))?;
                Ok(())
            }
            (Repr::Inline(Inline::Unsigned(c)), Repr::Inline(Inline::Unsigned(e))) => {
                let (c, e) = (*c, *e);

                if c >= e {
                    self.ip = self.unit.translate(jump)?;
                    return Ok(());
                }

                if let Repr::Inline(Inline::Unsigned(slot)) = self.stack.at_mut(cur)?.as_mut() {
                    *slot = c.wrapping_add(1);
                }

                self.store_inline(out, Inline::Unsigned(c))?;
                Ok(())
            }
            (Repr::Inline(Inline::Signed(c)), Repr::Inline(Inline::Unsigned(e))) => {
                let c = *c;
                let Ok(e) = i64::try_from(*e) else {
                    return self.op_iter_range_next_slow(cur, end, jump, out);
                };

                *self.stack.at_mut(end)? = Value::from(e);

                if c >= e {
                    self.ip = self.unit.translate(jump)?;
                    return Ok(());
                }

                if let Repr::Inline(Inline::Signed(slot)) = self.stack.at_mut(cur)?.as_mut() {
                    *slot = c.wrapping_add(1);
                }

                self.store_inline(out, Inline::Signed(c))?;
                Ok(())
            }
            _ => self.op_iter_range_next_slow(cur, end, jump, out),
        }
    }

    #[cold]
    #[inline(never)]
    fn op_iter_range_next_slow(
        &mut self,
        cur: Address,
        end: Address,
        jump: usize,
        out: Output,
    ) -> Result<(), VmError> {
        match (self.stack.at(cur).as_ref(), self.stack.at(end).as_ref()) {
            (Repr::Inline(Inline::Signed(c)), Repr::Inline(end_val)) => {
                let c = *c;
                let e = end_val.as_integer::<i64>()?;
                *self.stack.at_mut(end)? = Value::from(e);

                if c >= e {
                    self.ip = self.unit.translate(jump)?;
                    return Ok(());
                }

                if let Repr::Inline(Inline::Signed(slot)) = self.stack.at_mut(cur)?.as_mut() {
                    *slot = c.wrapping_add(1);
                }

                self.store(out, c)?;
                Ok(())
            }
            (Repr::Inline(Inline::Unsigned(c)), Repr::Inline(end_val)) => {
                let c = *c;
                let e = end_val.as_integer::<u64>()?;
                *self.stack.at_mut(end)? = Value::from(e);

                if c >= e {
                    self.ip = self.unit.translate(jump)?;
                    return Ok(());
                }

                if let Repr::Inline(Inline::Unsigned(slot)) = self.stack.at_mut(cur)?.as_mut() {
                    *slot = c.wrapping_add(1);
                }

                self.store(out, c)?;
                Ok(())
            }
            (Repr::Inline(Inline::Char(c)), Repr::Inline(Inline::Char(e))) => {
                let (c, e) = (*c, *e);

                if c >= e {
                    self.ip = self.unit.translate(jump)?;
                    return Ok(());
                }

                let next = (c..e).nth(1).unwrap_or(e);

                if let Repr::Inline(Inline::Char(slot)) = self.stack.at_mut(cur)?.as_mut() {
                    *slot = next;
                }

                self.store(out, c)?;
                Ok(())
            }
            (start, end) => Err(VmError::new(VmErrorKind::UnsupportedIterRange {
                start: start.type_info(),
                end: end.type_info(),
            })),
        }
    }

    /// Call the provided closure within the context of this virtual machine.
    ///
    /// This allows for calling protocol function helpers like
    /// [Value::display_fmt] which requires access to a virtual machine.
    ///
    /// ```no_run
    /// use rune::{Value, Vm};
    /// use rune::runtime::{Formatter, VmError};
    ///
    /// fn use_with(vm: &Vm, output: &Value, f: &mut Formatter) -> Result<(), VmError> {
    ///     vm.with(|| output.display_fmt(f))?;
    ///     Ok(())
    /// }
    /// ```
    pub fn with<F, T>(&self, f: F) -> T
    where
        F: FnOnce() -> T,
    {
        let _guard = runtime::env::Guard::new(
            self.context.clone(),
            self.unit.clone(),
            self.globals.clone(),
            &self.random,
            None,
        );
        f()
    }

    /// Evaluate a single instruction.
    pub(crate) fn run(
        &mut self,
        diagnostics: Option<&mut dyn VmDiagnostics>,
    ) -> Result<VmHalt, VmError> {
        let mut vm_diagnostics_obj;

        let diagnostics = match diagnostics {
            Some(diagnostics) => {
                vm_diagnostics_obj = VmDiagnosticsObj::new(diagnostics);
                Some(NonNull::from(&mut vm_diagnostics_obj))
            }
            None => None,
        };

        let prev_has_diagnostics = self.has_diagnostics;
        self.has_diagnostics = diagnostics.is_some();

        // NB: kept outside of the machine, since the environment refers to it
        // while the machine is being mutated.
        let random = self.random.share()?;
        let unit = self.unit.clone();
        let code = unit.instructions().as_bytes();

        // NB: set up environment so that native function can access context and
        // unit.
        let _guard = runtime::env::Guard::new(
            self.context.clone(),
            unit.clone(),
            self.globals.clone(),
            &random,
            diagnostics,
        );

        let result = if budget::is_active() {
            self.run_loop::<true>(code)
        } else {
            self.run_loop::<false>(code)
        };
        self.has_diagnostics = prev_has_diagnostics;
        result
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    fn run_loop<const BUDGETED: bool>(&mut self, code: &[u8]) -> Result<VmHalt, VmError> {
        loop {
            // Most instructions only touch the current call frame, so they are
            // run without storing the instruction pointer or looking the frame
            // up again in between. Anything which `fast` turns down has not had
            // an effect yet, and is run from the start by its handler below.
            let (op_ip, op) = {
                let mut ip = self.ip;
                let frame = self.stack.frame_mut();

                loop {
                    if BUDGETED && !budget::take() {
                        self.ip = ip;
                        return Ok(VmHalt::Limited);
                    }

                    let Some((inst, &op_byte)) = code.get(ip..).and_then(|c| Some((c, c.first()?)))
                    else {
                        self.ip = ip;
                        return Err(VmError::new(VmErrorKind::IpOutOfBounds {
                            ip,
                            length: code.len(),
                        }));
                    };

                    let Some(op) = inst::OpCode::from_u8(op_byte) else {
                        self.ip = ip;
                        return Err(super::unit::BadInstruction { ip }.into());
                    };

                    let next = match op {
                        inst::OpCode::Add => {
                            fast::arithmetic(InstArithmeticOp::Add, inst, ip, frame)
                        }
                        inst::OpCode::Sub => {
                            fast::arithmetic(InstArithmeticOp::Sub, inst, ip, frame)
                        }
                        inst::OpCode::Mul => {
                            fast::arithmetic(InstArithmeticOp::Mul, inst, ip, frame)
                        }
                        inst::OpCode::Div => {
                            fast::arithmetic(InstArithmeticOp::Div, inst, ip, frame)
                        }
                        inst::OpCode::AssignArithmetic => {
                            fast::assign_arithmetic(inst, ip, frame, &self.field_cache, &self.unit)
                        }
                        inst::OpCode::ObjectIndexGetAt => {
                            fast::field_get(inst, ip, frame, &self.field_cache, &self.unit)
                        }
                        inst::OpCode::ObjectIndexSet => {
                            fast::field_set(inst, ip, frame, &self.field_cache, &mut self.worklist)
                        }
                        inst::OpCode::IterRangeNext => {
                            fast::iter_range_next(inst, code.len(), ip, frame)
                        }
                        inst::OpCode::Jump => fast::jump(inst, code.len(), ip),
                        inst::OpCode::JumpIf => fast::jump_if(true, inst, code.len(), ip, frame),
                        inst::OpCode::JumpIfNot => {
                            fast::jump_if(false, inst, code.len(), ip, frame)
                        }
                        _ => None,
                    };

                    let Some(next) = next else {
                        self.ip = ip;
                        break (ip, op);
                    };

                    ip = next;
                }
            };

            macro_rules! decode_body {
                ($body:ty) => {{
                    decode_body_at::<$body>(code, op_ip, &mut self.ip, op)?
                }};
            }

            match op {
                inst::OpCode::Allocate => {
                    let [size] = read_fixed::<1>(code, &mut self.ip)?;
                    let size = size as usize;
                    self.op_allocate(size)?;
                }
                inst::OpCode::Not => {
                    let body = decode_body!(inst::body::Not);
                    self.op_not(body.addr, body.out)?;
                }
                inst::OpCode::Neg => {
                    let body = decode_body!(inst::body::Neg);
                    self.op_neg(body.addr, body.out)?;
                }
                inst::OpCode::Closure => {
                    let body = decode_body!(inst::body::Closure);
                    self.op_closure(body.hash, body.addr, body.count, body.out)?;
                }
                inst::OpCode::Call => {
                    let body = decode_body!(inst::body::Call);
                    self.op_call(body.hash, body.addr, body.args, body.out)?;
                }
                inst::OpCode::CallOffset => {
                    let body = decode_body!(inst::body::CallOffset);
                    self.op_call_offset(body.offset, body.call, body.addr, body.args, body.out)?;
                }
                inst::OpCode::CallAssociated => {
                    let body = decode_body!(inst::body::CallAssociated);
                    self.op_call_associated(body.hash, body.addr, body.args, body.out)?;
                }
                inst::OpCode::CallFn => {
                    let body = decode_body!(inst::body::CallFn);
                    if let Some(reason) =
                        self.op_call_fn(body.function, body.addr, body.args, body.out)?
                    {
                        return Ok(reason);
                    }
                }
                inst::OpCode::LoadInstanceFn => {
                    let body = decode_body!(inst::body::LoadInstanceFn);
                    self.op_load_instance_fn(body.addr, body.hash, body.out)?;
                }
                inst::OpCode::IndexGet => {
                    let [t, i, o] = read_fixed::<3>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_index_get(Address::from_u32(t), Address::from_u32(i), out)?;
                }
                inst::OpCode::TupleIndexSet => {
                    let body = decode_body!(inst::body::TupleIndexSet);
                    self.op_tuple_index_set(body.target, body.index, body.value)?;
                }
                inst::OpCode::TupleIndexGetAt => {
                    let body = decode_body!(inst::body::TupleIndexGetAt);
                    self.op_tuple_index_get_at(body.addr, body.index, body.out)?;
                }
                inst::OpCode::TupleIndexGetBackAt => {
                    let body = decode_body!(inst::body::TupleIndexGetBackAt);
                    self.op_tuple_index_get_back_at(body.addr, body.index, body.out)?;
                }
                inst::OpCode::ObjectIndexSet => {
                    let [target, slot, value] = read_fixed::<3>(code, &mut self.ip)?;
                    self.op_object_index_set(
                        Address::from_u32(target),
                        slot as usize,
                        Address::from_u32(value),
                    )?;
                }
                inst::OpCode::ObjectIndexGetAt => {
                    let [addr, slot, o] = read_fixed::<3>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_object_index_get_at(Address::from_u32(addr), slot as usize, out)?;
                }
                inst::OpCode::IndexSet => {
                    let body = decode_body!(inst::body::IndexSet);
                    self.op_index_set(body.target, body.index, body.value)?;
                }
                inst::OpCode::Return => {
                    let [addr] = read_fixed::<1>(code, &mut self.ip)?;
                    let addr = Address::from_u32(addr);
                    if let Some(out) = self.op_return(addr)? {
                        return Ok(VmHalt::Exited(out.as_addr()));
                    }
                }
                inst::OpCode::ReturnUnit => {
                    self.ip = op_ip + 1;
                    if let Some(out) = self.op_return_unit()? {
                        return Ok(VmHalt::Exited(out.as_addr()));
                    }
                }
                inst::OpCode::Await => {
                    let body = decode_body!(inst::body::Await);
                    if let Some(future) = self.op_await(body.addr, body.out)? {
                        return Ok(VmHalt::Awaited(Awaited::Future(future, body.out)));
                    }
                }
                inst::OpCode::Select => {
                    let body = decode_body!(inst::body::Select);
                    if let Some(select) = self.op_select(body.addr, body.table, body.value)? {
                        return Ok(VmHalt::Awaited(Awaited::Select(select, body.value)));
                    }
                }
                inst::OpCode::LoadFn => {
                    let body = decode_body!(inst::body::LoadFn);
                    self.op_load_fn(body.hash, body.out)?;
                }
                inst::OpCode::Store => {
                    let body = decode_body!(inst::body::Store);
                    self.op_store(body.value, body.out)?;
                }
                inst::OpCode::Copy => {
                    let [addr, o] = read_fixed::<2>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_copy(Address::from_u32(addr), out)?;
                }
                inst::OpCode::Move => {
                    let [addr, o] = read_fixed::<2>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_move(Address::from_u32(addr), out)?;
                }
                inst::OpCode::Drop => {
                    let [set] = read_fixed::<1>(code, &mut self.ip)?;
                    let set = set as usize;
                    self.op_drop(set)?;
                }
                inst::OpCode::Swap => {
                    let [a, b] = read_fixed::<2>(code, &mut self.ip)?;
                    self.op_swap(Address::from_u32(a), Address::from_u32(b))?;
                }
                inst::OpCode::Jump => {
                    let [jump] = read_fixed::<1>(code, &mut self.ip)?;
                    let jump = jump as usize;
                    self.op_jump(jump)?;
                }
                inst::OpCode::JumpIf => {
                    let [cond, jump] = read_fixed::<2>(code, &mut self.ip)?;
                    self.op_jump_if(Address::from_u32(cond), jump as usize)?;
                }
                inst::OpCode::JumpIfNot => {
                    let [cond, jump] = read_fixed::<2>(code, &mut self.ip)?;
                    self.op_jump_if_not(Address::from_u32(cond), jump as usize)?;
                }
                inst::OpCode::Vec => {
                    let body = decode_body!(inst::body::Vec);
                    self.op_vec(body.addr, body.count, body.out)?;
                }
                inst::OpCode::Tuple => {
                    let body = decode_body!(inst::body::Tuple);
                    self.op_tuple(body.addr, body.count, body.out)?;
                }
                inst::OpCode::Tuple1 => {
                    let body = decode_body!(inst::body::Tuple1);
                    self.op_tuple_n(&body.addr[..], body.out)?;
                }
                inst::OpCode::Tuple2 => {
                    let body = decode_body!(inst::body::Tuple2);
                    self.op_tuple_n(&body.addr[..], body.out)?;
                }
                inst::OpCode::Tuple3 => {
                    let body = decode_body!(inst::body::Tuple3);
                    self.op_tuple_n(&body.addr[..], body.out)?;
                }
                inst::OpCode::Tuple4 => {
                    let body = decode_body!(inst::body::Tuple4);
                    self.op_tuple_n(&body.addr[..], body.out)?;
                }
                inst::OpCode::Environment => {
                    let body = decode_body!(inst::body::Environment);
                    self.op_environment(body.addr, body.count, body.out)?;
                }
                inst::OpCode::Object => {
                    let body = decode_body!(inst::body::Object);
                    self.op_object(body.addr, body.slot, body.out)?;
                }
                inst::OpCode::Range => {
                    let body = decode_body!(inst::body::Range);
                    self.op_range(body.range, body.out)?;
                }
                inst::OpCode::Struct => {
                    let body = decode_body!(inst::body::Struct);
                    self.op_struct(body.addr, body.hash, body.out)?;
                }
                inst::OpCode::ConstConstruct => {
                    let body = decode_body!(inst::body::ConstConstruct);
                    self.op_const_construct(body.addr, body.hash, body.count, body.out)?;
                }
                inst::OpCode::String => {
                    let body = decode_body!(inst::body::String);
                    self.op_string(body.slot, body.out)?;
                }
                inst::OpCode::GlobalGet => {
                    let body = decode_body!(inst::body::GlobalGet);
                    self.op_global_get(body.slot, body.out)?;
                }
                inst::OpCode::GlobalSet => {
                    let body = decode_body!(inst::body::GlobalSet);
                    self.op_global_set(body.slot, body.value)?;
                }
                inst::OpCode::Bytes => {
                    let body = decode_body!(inst::body::Bytes);
                    self.op_bytes(body.slot, body.out)?;
                }
                inst::OpCode::StringConcat => {
                    let body = decode_body!(inst::body::StringConcat);
                    self.op_string_concat(body.addr, body.len, body.size_hint, body.out)?;
                }
                inst::OpCode::Format => {
                    let body = decode_body!(inst::body::Format);
                    self.op_format(body.addr, body.spec, body.out)?;
                }
                inst::OpCode::Try => {
                    let body = decode_body!(inst::body::Try);
                    if let Some(out) = self.op_try(body.addr, body.out)? {
                        return Ok(VmHalt::Exited(out.as_addr()));
                    }
                }
                inst::OpCode::EqChar => {
                    let body = decode_body!(inst::body::EqChar);
                    self.op_eq_character(body.addr, body.value, body.out)?;
                }
                inst::OpCode::EqUnsigned => {
                    let body = decode_body!(inst::body::EqUnsigned);
                    self.op_eq_unsigned(body.addr, body.value, body.out)?;
                }
                inst::OpCode::EqSigned => {
                    let body = decode_body!(inst::body::EqSigned);
                    self.op_eq_signed(body.addr, body.value, body.out)?;
                }
                inst::OpCode::EqBool => {
                    let body = decode_body!(inst::body::EqBool);
                    self.op_eq_bool(body.addr, body.value, body.out)?;
                }
                inst::OpCode::EqString => {
                    let body = decode_body!(inst::body::EqString);
                    self.op_eq_string(body.addr, body.slot, body.out)?;
                }
                inst::OpCode::EqBytes => {
                    let body = decode_body!(inst::body::EqBytes);
                    self.op_eq_bytes(body.addr, body.slot, body.out)?;
                }
                inst::OpCode::MatchType => {
                    let body = decode_body!(inst::body::MatchType);
                    self.op_match_type(body.hash, body.variant_hash, body.addr, body.out)?;
                }
                inst::OpCode::MatchSequence => {
                    let body = decode_body!(inst::body::MatchSequence);
                    self.op_match_sequence(body.hash, body.len, body.exact, body.addr, body.out)?;
                }
                inst::OpCode::MatchObject => {
                    let body = decode_body!(inst::body::MatchObject);
                    self.op_match_object(body.slot, body.exact, body.addr, body.out)?;
                }
                inst::OpCode::Yield => {
                    let body = decode_body!(inst::body::Yield);
                    return Ok(VmHalt::Yielded(Some(body.addr), body.out));
                }
                inst::OpCode::YieldUnit => {
                    let body = decode_body!(inst::body::YieldUnit);
                    return Ok(VmHalt::Yielded(None, body.out));
                }
                inst::OpCode::Op => {
                    let body = decode_body!(inst::body::Op);
                    self.op_op(body.op, body.a, body.b, body.out)?;
                }
                inst::OpCode::Arithmetic => {
                    let body = decode_body!(inst::body::Arithmetic);
                    self.op_arithmetic(body.op, body.a, body.b, body.out)?;
                }
                inst::OpCode::Bitwise => {
                    let body = decode_body!(inst::body::Bitwise);
                    self.op_bitwise(body.op, body.a, body.b, body.out)?;
                }
                inst::OpCode::Shift => {
                    let body = decode_body!(inst::body::Shift);
                    self.op_shift(body.op, body.a, body.b, body.out)?;
                }
                inst::OpCode::AssignArithmetic => {
                    let body = decode_body!(inst::body::AssignArithmetic);
                    self.op_assign_arithmetic(body.op, body.target, body.rhs)?;
                }
                inst::OpCode::AssignBitwise => {
                    let body = decode_body!(inst::body::AssignBitwise);
                    self.op_assign_bitwise(body.op, body.target, body.rhs)?;
                }
                inst::OpCode::AssignShift => {
                    let body = decode_body!(inst::body::AssignShift);
                    self.op_assign_shift(body.op, body.target, body.rhs)?;
                }
                inst::OpCode::IterNext => {
                    let [addr, jump, o] = read_fixed::<3>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_iter_next(Address::from_u32(addr), jump as usize, out)?;
                }
                inst::OpCode::IterRangeNext => {
                    let [cur, end, jump, o] = read_fixed::<4>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_iter_range_next(
                        Address::from_u32(cur),
                        Address::from_u32(end),
                        jump as usize,
                        out,
                    )?;
                }
                inst::OpCode::Add => {
                    let [a, b, o] = read_fixed::<3>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_arithmetic(
                        InstArithmeticOp::Add,
                        Address::from_u32(a),
                        Address::from_u32(b),
                        out,
                    )?;
                }
                inst::OpCode::Sub => {
                    let [a, b, o] = read_fixed::<3>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_arithmetic(
                        InstArithmeticOp::Sub,
                        Address::from_u32(a),
                        Address::from_u32(b),
                        out,
                    )?;
                }
                inst::OpCode::Mul => {
                    let [a, b, o] = read_fixed::<3>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_arithmetic(
                        InstArithmeticOp::Mul,
                        Address::from_u32(a),
                        Address::from_u32(b),
                        out,
                    )?;
                }
                inst::OpCode::Div => {
                    let [a, b, o] = read_fixed::<3>(code, &mut self.ip)?;
                    let out = decode_output_raw(o, op_ip)?;
                    self.op_arithmetic(
                        InstArithmeticOp::Div,
                        Address::from_u32(a),
                        Address::from_u32(b),
                        out,
                    )?;
                }
                inst::OpCode::Panic => {
                    let body = decode_body!(inst::body::Panic);
                    return Err(VmError::new(VmErrorKind::Panic {
                        reason: Panic::from(body.reason),
                    }));
                }
            }
        }
    }
}

impl TryClone for Vm {
    fn try_clone(&self) -> alloc::Result<Self> {
        Ok(Self {
            context: self.context.clone(),
            unit: self.unit.clone(),
            ip: self.ip,
            has_diagnostics: false,
            stack: self.stack.try_clone()?,
            call_frames: self.call_frames.try_clone()?,
            globals: self.globals.clone(),
            // A machine which has run shares its state with its copies, so that
            // they do not key their tables the same way.
            random: self.random.clone(),
            // What is waiting to be taken apart belongs to the machine which
            // was taking it apart, not to a copy of it.
            worklist: Worklist::new(),
            field_cache: FieldCache::new(),
            assoc_cache: AssocFnCache::new(),
        })
    }
}

impl AsMut<Vm> for Vm {
    #[inline]
    fn as_mut(&mut self) -> &mut Vm {
        self
    }
}

impl AsRef<Vm> for Vm {
    #[inline]
    fn as_ref(&self) -> &Vm {
        self
    }
}

/// A call frame.
///
/// This is used to store the return point after an instruction has been run.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct CallFrame {
    /// The stored instruction pointer.
    pub ip: usize,
    /// The top of the stack at the time of the call to ensure stack isolation
    /// across function calls.
    ///
    /// I.e. a function should not be able to manipulate the size of any other
    /// stack than its own.
    pub top: usize,
    /// Indicates that the call frame is isolated and should force an exit into
    /// the vm execution context.
    pub isolated: Isolated,
    /// Keep the value produced from the call frame.
    pub out: Output,
}

impl TryClone for CallFrame {
    #[inline]
    fn try_clone(&self) -> alloc::Result<Self> {
        Ok(*self)
    }
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn read_fixed<const N: usize>(
    code: &[u8],
    ip: &mut usize,
) -> Result<[u32; N], super::unit::BadInstruction> {
    let Some((words, next)) = code
        .get(*ip..)
        .and_then(|inst| read_operands::<N>(inst, *ip))
    else {
        return Err(super::unit::BadInstruction { ip: *ip });
    };

    *ip = next;
    Ok(words)
}

/// Read the `N` words of operands which follow the opcode of the instruction
/// that `inst` starts with, and the position of the instruction after it.
///
/// The words are read out of the bytecode as they are. Copying the operands out
/// as bytes first has them loaded and put back together one byte at a time.
#[cfg_attr(not(debug_assertions), inline(always))]
fn read_operands<const N: usize>(inst: &[u8], ip: usize) -> Option<([u32; N], usize)> {
    let (_, operands) = inst.split_first()?;
    let (words, _) = operands.as_chunks::<4>();
    let words = words.first_chunk::<N>()?;

    // The position cannot wrap around while the operands are in bounds, and is
    // checked against the bytecode before anything is read from it.
    let next = ip.wrapping_add(1 + N * 4);
    Some((words.map(u32::from_ne_bytes), next))
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn decode_output_raw(raw: u32, ip: usize) -> Result<Output, super::unit::BadInstruction> {
    if raw == u32::MAX {
        return Ok(Output::discard());
    }

    Output::try_keep(raw as usize).ok_or(super::unit::BadInstruction { ip })
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn decode_body_at<B>(
    code: &[u8],
    op_ip: usize,
    ip: &mut usize,
    #[allow(unused_variables)] op: inst::OpCode,
) -> Result<B, super::unit::BadInstruction>
where
    B: inst::InstBody + core::fmt::Debug,
{
    let tail = code
        .get(op_ip + 1..)
        .ok_or(super::unit::BadInstruction { ip: op_ip })?;
    let mut cursor = super::unit::codec::ByteReader::new(tail);
    let start_remaining = cursor.remaining();
    *ip = op_ip + 1;
    let body = B::decode_body(&mut cursor).map_err(|_| super::unit::BadInstruction { ip: *ip })?;
    let inst_len = start_remaining.wrapping_sub(cursor.remaining());
    tracing::trace!(ip = ?*ip, ?op, ?body);
    *ip = ip.wrapping_add(inst_len);
    Ok(body)
}

/// Clear stack on drop.
struct ClearStack<'a>(&'a mut Vm);

impl Drop for ClearStack<'_> {
    fn drop(&mut self) {
        self.0.stack.clear();
    }
}

/// Check that arguments matches expected or raise the appropriate error.
#[inline(always)]
fn check_args(args: usize, expected: usize) -> Result<(), VmErrorKind> {
    if args != expected {
        return Err(VmErrorKind::BadArgumentCount {
            actual: args,
            expected,
        });
    }

    Ok(())
}

enum TargetFallback {
    Value(Value, Value),
    Field(Value, Hash, usize, Value),
    Index(Value, usize, Value),
}

enum TargetValue<'a> {
    /// Resolved internal target to mutable value.
    Same(&'a mut Value),
    /// Resolved internal target to mutable value.
    Pair(BorrowMut<'a, Value>, &'a Value),
    /// Fallback to a different kind of operation.
    Fallback(TargetFallback),
}

#[inline]
fn target_value<'a>(
    stack: &'a mut Stack,
    unit: &Unit,
    field_cache: &mut FieldCache,
    target: InstTarget,
    rhs: Address,
) -> Result<TargetValue<'a>, VmErrorKind> {
    match target {
        InstTarget::Address(addr) => match stack.pair(addr, rhs)? {
            Pair::Same(value) => Ok(TargetValue::Same(value)),
            Pair::Pair(lhs, rhs) => Ok(TargetValue::Pair(BorrowMut::from_ref(lhs), rhs)),
        },
        InstTarget::TupleField(lhs, index) => {
            let lhs = stack.at(lhs);
            let rhs = stack.at(rhs);

            if let Some(value) = try_tuple_like_index_get_mut(lhs, index)? {
                Ok(TargetValue::Pair(value, rhs))
            } else {
                Ok(TargetValue::Fallback(TargetFallback::Index(
                    lhs.clone(),
                    index,
                    rhs.clone(),
                )))
            }
        }
        InstTarget::Field(lhs, slot) => {
            let rhs = stack.at(rhs);
            let lhs = stack.at(lhs);

            if let Repr::Dynamic(data) = lhs.as_ref() {
                let rtti = data.rtti();

                if matches!(rtti.kind, RttiKind::Struct) {
                    let rtti_ptr = Arc::as_ptr(rtti) as usize;

                    if let Some(index) = field_cache.get(rtti_ptr, slot) {
                        if let Some(value) = data.get_mut(index)? {
                            return Ok(TargetValue::Pair(value, rhs));
                        }
                    }

                    let Some(field) = unit.lookup_string(slot) else {
                        return Err(VmErrorKind::MissingStaticString { slot });
                    };

                    if let Some(&index) = rtti.fields.get(field.as_str()) {
                        if unit
                            .lookup_rtti(&rtti.hash)
                            .is_some_and(|u| Arc::ptr_eq(u, rtti))
                        {
                            field_cache.insert(rtti_ptr, slot, index);
                        }

                        if let Some(value) = data.get_mut(index)? {
                            return Ok(TargetValue::Pair(value, rhs));
                        }
                    }

                    return Err(VmErrorKind::MissingField {
                        target: data.type_info(),
                        field: field.as_str().try_to_owned()?,
                    });
                }
            }

            let Some(field) = unit.lookup_string(slot) else {
                return Err(VmErrorKind::MissingStaticString { slot });
            };

            if let Repr::Any(any) = lhs.as_ref() {
                if any.type_hash() == Object::HASH {
                    let object = any.borrow_mut::<Object>()?;
                    let position = object_position(&object, unit, field_cache, slot, field);

                    let value = BorrowMut::try_map(object, |object| match position {
                        Some(position) => object.get_at_mut(position),
                        None => object.get_mut(field.as_str()),
                    });

                    let Ok(value) = value else {
                        return Err(VmErrorKind::MissingField {
                            target: any.type_info(),
                            field: field.as_str().try_to_owned()?,
                        });
                    };

                    return Ok(TargetValue::Pair(value, rhs));
                }
            }

            if let Some(value) = try_object_like_index_get_mut(lhs, field)? {
                Ok(TargetValue::Pair(value, rhs))
            } else {
                Ok(TargetValue::Fallback(TargetFallback::Field(
                    lhs.clone(),
                    field.hash(),
                    slot,
                    rhs.clone(),
                )))
            }
        }
    }
}

/// Implementation of getting a mutable value out of a tuple-like value.
fn try_tuple_like_index_get_mut(
    target: &Value,
    index: usize,
) -> Result<Option<BorrowMut<'_, Value>>, VmErrorKind> {
    match target.as_ref() {
        Repr::Dynamic(data) if matches!(data.rtti().kind, RttiKind::Tuple) => {
            let Some(value) = data.get_mut(index)? else {
                return Err(VmErrorKind::MissingIndexInteger {
                    target: data.type_info(),
                    index: VmIntegerRepr::from(index),
                });
            };

            Ok(Some(value))
        }
        Repr::Dynamic(data) => Err(VmErrorKind::MissingIndexInteger {
            target: data.type_info(),
            index: VmIntegerRepr::from(index),
        }),
        Repr::Any(value) => match value.type_hash() {
            Result::<Value, Value>::HASH => {
                let result = BorrowMut::try_map(
                    value.borrow_mut::<Result<Value, Value>>()?,
                    |value| match (index, value) {
                        (0, Ok(value)) => Some(value),
                        (0, Err(value)) => Some(value),
                        _ => None,
                    },
                );

                if let Ok(value) = result {
                    return Ok(Some(value));
                }

                Err(VmErrorKind::MissingIndexInteger {
                    target: TypeInfo::any::<Result<Value, Value>>(),
                    index: VmIntegerRepr::from(index),
                })
            }
            Option::<Value>::HASH => {
                let result =
                    BorrowMut::try_map(value.borrow_mut::<Option<Value>>()?, |value| {
                        match (index, value) {
                            (0, Some(value)) => Some(value),
                            _ => None,
                        }
                    });

                if let Ok(value) = result {
                    return Ok(Some(value));
                }

                Err(VmErrorKind::MissingIndexInteger {
                    target: TypeInfo::any::<Option<Value>>(),
                    index: VmIntegerRepr::from(index),
                })
            }
            GeneratorState::HASH => {
                let result = BorrowMut::try_map(value.borrow_mut::<GeneratorState>()?, |value| {
                    match (index, value) {
                        (0, GeneratorState::Yielded(value)) => Some(value),
                        (0, GeneratorState::Complete(value)) => Some(value),
                        _ => None,
                    }
                });

                if let Ok(value) = result {
                    return Ok(Some(value));
                }

                Err(VmErrorKind::MissingIndexInteger {
                    target: TypeInfo::any::<GeneratorState>(),
                    index: VmIntegerRepr::from(index),
                })
            }
            runtime::Vec::HASH => {
                let vec = value.borrow_mut::<runtime::Vec>()?;
                let result = BorrowMut::try_map(vec, |vec| vec.get_mut(index));

                if let Ok(value) = result {
                    return Ok(Some(value));
                }

                Err(VmErrorKind::MissingIndexInteger {
                    target: TypeInfo::any::<runtime::Vec>(),
                    index: VmIntegerRepr::from(index),
                })
            }
            runtime::OwnedTuple::HASH => {
                let tuple = value.borrow_mut::<runtime::OwnedTuple>()?;
                let result = BorrowMut::try_map(tuple, |tuple| tuple.get_mut(index));

                if let Ok(value) = result {
                    return Ok(Some(value));
                }

                Err(VmErrorKind::MissingIndexInteger {
                    target: TypeInfo::any::<runtime::OwnedTuple>(),
                    index: VmIntegerRepr::from(index),
                })
            }
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

/// Find where a field of an object is among the keys it shares with others.
///
/// The position is only remembered for keys which belong to the unit, since
/// those stay where they are for as long as the cache is in use. Others might
/// be freed, and have something else end up at the same address.
fn object_position(
    object: &Object,
    unit: &Unit,
    cache: &mut FieldCache,
    slot: usize,
    field: &str,
) -> Option<usize> {
    let (keys, keys_slot) = object.shared_keys()?;
    let keys_ptr = keys_ptr(keys);

    if let Some(position) = cache.get(keys_ptr, slot) {
        return Some(position);
    }

    let position = object.position(field)?;

    if unit
        .lookup_object_keys(keys_slot)
        .is_some_and(|k| Arc::ptr_eq(k, keys))
    {
        cache.insert(keys_ptr, slot, position);
    }

    Some(position)
}

#[inline(always)]
fn keys_ptr(keys: &Arc<[String]>) -> usize {
    Arc::as_ptr(keys).cast::<()>() as usize
}

/// Implementation of getting a mutable string index on an object-like type.
fn try_object_like_index_get_mut<'a>(
    target: &'a Value,
    field: &str,
) -> Result<Option<BorrowMut<'a, Value>>, VmErrorKind> {
    match target.as_ref() {
        Repr::Inline(value) => Err(VmErrorKind::MissingField {
            target: value.type_info(),
            field: field.try_to_owned()?,
        }),
        Repr::Dynamic(data) if matches!(data.rtti().kind, RttiKind::Struct) => {
            Ok(data.get_field_mut(field)?)
        }
        Repr::Dynamic(data) => Err(VmErrorKind::MissingField {
            target: data.type_info(),
            field: field.try_to_owned()?,
        }),
        Repr::Any(value) => match value.type_hash() {
            Object::HASH => {
                let object = value.borrow_mut::<Object>()?;

                let Ok(value) = BorrowMut::try_map(object, |object| object.get_mut(field)) else {
                    return Err(VmErrorKind::MissingField {
                        target: value.type_info(),
                        field: field.try_to_owned()?,
                    });
                };

                Ok(Some(value))
            }
            _ => Ok(None),
        },
    }
}
