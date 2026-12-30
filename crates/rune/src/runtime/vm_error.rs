use core::convert::Infallible;
use core::fmt;

use rust_alloc::boxed::Box;

use crate::alloc::error::CustomError;
use crate::alloc::{self, String};
use crate::runtime::unit::{BadInstruction, BadJump};
use crate::sync::Arc;
use crate::{vm_error, Any, Hash, Item, ItemBuf};

use super::vm_execution::VmExecutionState;
use super::{
    AccessError, AnyObjError, AnyObjErrorKind, AnySequenceTakeError, BoxedPanic, CallFrame,
    DynArgsUsed, ExecutionState, Isolated, Panic, Protocol, SliceError, StackError, StaticString,
    StoreError, StoreErrorKind, TypeInfo, TypeOf, Unit, Vm, VmHaltInfo,
};

macro_rules! from_new {
    (
        $($ty:ty { $($from:ty),* $(,)? })*
    ) => {
        $($(
            impl From<$from> for $ty {
                #[inline]
                fn from(error: $from) -> Self {
                    Self::new(error)
                }
            }
        )*)*
    }
}

vm_error!(VmError);

/// A virtual machine error which includes tracing information.
pub struct VmError {
    inner: Box<VmErrorInner>,
}

impl VmError {
    #[inline]
    pub(crate) fn new<E>(error: E) -> Self
    where
        VmErrorKind: From<E>,
    {
        Self {
            inner: Box::new(VmErrorInner {
                error: VmErrorAt {
                    #[cfg(feature = "emit")]
                    index: 0,
                    kind: VmErrorKind::from(error),
                },
                chain: rust_alloc::vec::Vec::new(),
                stacktrace: rust_alloc::vec::Vec::new(),
            }),
        }
    }

    /// Construct an error containing a panic.
    #[inline]
    pub fn panic<D>(message: D) -> Self
    where
        D: 'static + BoxedPanic,
    {
        Self::from(Panic::custom(message))
    }

    /// Construct an expectation error. The actual type received is `actual`,
    /// but we expected `E`.
    #[inline]
    pub fn expected<E>(actual: TypeInfo) -> Self
    where
        E: ?Sized + TypeOf,
    {
        Self::from(VmErrorKind::expected::<E>(actual))
    }

    /// Get the location where the error happened.
    #[inline]
    pub fn at(&self) -> &VmErrorAt {
        &self.inner.error
    }

    /// Get the top-level error.
    #[inline]
    pub fn error(&self) -> &VmErrorAt {
        &self.inner.error
    }

    /// Get the full backtrace of errors and their corresponding instructions.
    #[inline]
    pub fn chain(&self) -> &[VmErrorAt] {
        &self.inner.chain
    }

    /// Get the full backtrace of errors and their corresponding instructions.
    #[inline]
    pub fn stacktrace(&self) -> &[VmErrorLocation] {
        &self.inner.stacktrace
    }

    /// Construct an overflow error.
    #[inline]
    pub fn overflow() -> Self {
        Self::from(VmErrorKind::Overflow)
    }

    /// Get the first error location.
    #[inline]
    pub fn first_location(&self) -> Option<&VmErrorLocation> {
        self.inner.stacktrace.first()
    }

    #[inline]
    pub(crate) fn into_kind(self) -> VmErrorKind {
        self.inner.error.kind
    }

    /// Record where the machine is if the result is an error.
    ///
    /// The `states` are what the execution has to restore in the machine once
    /// the functions which are running return.
    pub(crate) fn with_vm<T>(
        result: Result<T, Self>,
        vm: &Vm,
        states: &[VmExecutionState],
    ) -> Result<T, Self> {
        match result {
            Ok(ok) => Ok(ok),
            Err(mut err) => {
                err.push_locations(vm, states);
                Err(err)
            }
        }
    }

    /// Push one location for each unit which is running, innermost first.
    fn push_locations(&mut self, vm: &Vm, states: &[VmExecutionState]) {
        let frames = vm.call_frames();

        let mut unit = vm.unit();
        let mut ip = vm.last_ip();
        let mut end = frames.len();

        // Every state was pushed together with an isolated frame. The outermost
        // frame might be isolated without one, so pair them up from the inside.
        let isolated = frames
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, frame)| matches!(frame.isolated, Isolated::Isolated));

        for ((at, frame), state) in isolated.zip(states.iter().rev()) {
            // Only the context or the globals differ, so this is still the same
            // unit.
            let Some(caller) = &state.unit else {
                continue;
            };

            self.inner.stacktrace.push(VmErrorLocation {
                unit: unit.clone(),
                ip,
                frames: frames
                    .get(at.saturating_add(1)..end)
                    .unwrap_or_default()
                    .to_vec(),
            });

            unit = caller;
            // The frame has the instruction to return to.
            ip = unit.instruction_before(frame.ip).unwrap_or(frame.ip);
            end = at;
        }

        self.inner.stacktrace.push(VmErrorLocation {
            unit: unit.clone(),
            ip,
            frames: frames.get(..end).unwrap_or_default().to_vec(),
        });
    }

    /// Add auxilliary errors if appropriate.
    #[inline]
    pub(crate) fn with_error<E>(mut self, error: E) -> Self
    where
        VmErrorKind: From<E>,
    {
        #[cfg(feature = "emit")]
        let index = self.inner.stacktrace.len();

        self.inner.chain.push(VmErrorAt {
            #[cfg(feature = "emit")]
            index,
            kind: VmErrorKind::from(error),
        });

        self
    }
}

impl fmt::Display for VmError {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.error.fmt(f)
    }
}

impl fmt::Debug for VmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VmError")
            .field("error", &self.inner.error)
            .field("chain", &self.inner.chain)
            .field("stacktrace", &self.inner.stacktrace)
            .finish()
    }
}

impl core::error::Error for VmError {}

/// A single unit producing errors.
///
/// An error which happens in a function from another unit has one location for
/// each unit, starting with the one in which it happened.
#[derive(Debug)]
#[non_exhaustive]
pub struct VmErrorLocation {
    /// Associated unit.
    pub unit: Arc<Unit>,
    /// The instruction which failed, or which called into the unit of the
    /// previous location.
    pub ip: usize,
    /// The call frames below the instruction which belong to the unit.
    pub frames: rust_alloc::vec::Vec<CallFrame>,
}

#[derive(Debug)]
#[non_exhaustive]
pub struct VmErrorAt {
    /// Index into the backtrace which contains information of what caused this error.
    #[cfg(feature = "emit")]
    index: usize,
    /// The kind of error.
    kind: VmErrorKind,
}

impl VmErrorAt {
    /// Get the instruction which caused the error.
    #[cfg(feature = "emit")]
    pub(crate) fn index(&self) -> usize {
        self.index
    }

    #[cfg(feature = "emit")]
    pub(crate) fn kind(&self) -> &VmErrorKind {
        &self.kind
    }
}

impl fmt::Display for VmErrorAt {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.kind.fmt(f)
    }
}

#[non_exhaustive]
pub(crate) struct VmErrorInner {
    pub(crate) error: VmErrorAt,
    pub(crate) chain: rust_alloc::vec::Vec<VmErrorAt>,
    pub(crate) stacktrace: rust_alloc::vec::Vec<VmErrorLocation>,
}

/// A result produced by the virtual machine.
#[deprecated = "Use `Result<T, VmError>` directly instead."]
pub type VmResult<T> = Result<T, VmError>;

impl<E> From<E> for VmError
where
    VmErrorKind: From<E>,
{
    #[inline]
    fn from(error: E) -> Self {
        Self::new(error)
    }
}

impl<E> From<CustomError<E>> for VmError
where
    VmError: From<E>,
{
    #[inline]
    fn from(error: CustomError<E>) -> Self {
        match error {
            CustomError::Custom(error) => Self::from(error),
            CustomError::Error(error) => VmError::new(error),
        }
    }
}

impl<const N: usize> From<[VmErrorKind; N]> for VmError {
    fn from(kinds: [VmErrorKind; N]) -> Self {
        let mut it = kinds.into_iter();

        let Some(first) = it.next() else {
            return VmError::panic("Cannot construct an empty collection of errors");
        };

        let mut chain = rust_alloc::vec::Vec::with_capacity(it.len());

        for kind in it {
            chain.push(VmErrorAt {
                #[cfg(feature = "emit")]
                index: 0,
                kind,
            });
        }

        Self {
            inner: Box::new(VmErrorInner {
                error: VmErrorAt {
                    #[cfg(feature = "emit")]
                    index: 0,
                    kind: first,
                },
                chain,
                stacktrace: rust_alloc::vec::Vec::new(),
            }),
        }
    }
}

impl From<Panic> for VmErrorKind {
    #[inline]
    fn from(reason: Panic) -> Self {
        VmErrorKind::Panic { reason }
    }
}

impl From<ExpectedType> for VmErrorKind {
    #[inline]
    fn from(expected: ExpectedType) -> Self {
        VmErrorKind::ExpectedType {
            expected: expected.expected,
            actual: expected.actual,
        }
    }
}

/// A expected error.
pub struct ExpectedType {
    pub(crate) expected: TypeInfo,
    pub(crate) actual: TypeInfo,
}

impl ExpectedType {
    /// Construct an expected error.
    pub(crate) fn new<T>(actual: TypeInfo) -> Self
    where
        T: ?Sized + TypeOf,
    {
        Self {
            expected: T::type_info(),
            actual,
        }
    }
}

vm_error!(RuntimeError);

/// An opaque simple runtime error.
#[cfg_attr(test, derive(PartialEq))]
pub struct RuntimeError {
    error: Box<VmErrorKind>,
}

impl RuntimeError {
    #[inline]
    pub(crate) fn new<E>(error: E) -> Self
    where
        VmErrorKind: From<E>,
    {
        Self {
            error: Box::new(VmErrorKind::from(error)),
        }
    }

    #[inline]
    pub(crate) fn into_vm_error_kind(self) -> VmErrorKind {
        *self.error
    }

    /// Construct an error containing a panic.
    #[inline]
    pub fn panic<D>(message: D) -> Self
    where
        D: 'static + BoxedPanic,
    {
        Self::new(Panic::custom(message))
    }

    /// Bad argument count.
    pub fn bad_argument_count(actual: usize, expected: usize) -> Self {
        Self::new(VmErrorKind::BadArgumentCount { actual, expected })
    }

    /// Construct an expected error.
    pub fn expected<T>(actual: TypeInfo) -> Self
    where
        T: ?Sized + TypeOf,
    {
        Self::new(VmErrorKind::ExpectedType {
            expected: T::type_info(),
            actual,
        })
    }

    /// Construct an expected error from any.
    pub(crate) fn expected_any<T>(actual: TypeInfo) -> Self
    where
        T: Any,
    {
        Self::new(VmErrorKind::ExpectedType {
            expected: TypeInfo::any::<T>(),
            actual,
        })
    }

    /// Construct an expected any error.
    pub(crate) fn expected_any_obj(actual: TypeInfo) -> Self {
        Self::new(VmErrorKind::ExpectedAny { actual })
    }

    /// Indicate that a constant constructor is missing.
    pub(crate) fn missing_constant_constructor(hash: Hash) -> Self {
        Self::new(VmErrorKind::MissingConstantConstructor { hash })
    }

    pub(crate) fn expected_empty(actual: TypeInfo) -> Self {
        Self::new(VmErrorKind::ExpectedEmpty { actual })
    }

    pub(crate) fn expected_tuple(actual: TypeInfo) -> Self {
        Self::new(VmErrorKind::ExpectedTuple { actual })
    }

    pub(crate) fn expected_struct(actual: TypeInfo) -> Self {
        Self::new(VmErrorKind::ExpectedStruct { actual })
    }
}

impl core::error::Error for RuntimeError {}

impl fmt::Display for RuntimeError {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl fmt::Debug for RuntimeError {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl From<VmError> for RuntimeError {
    #[inline]
    fn from(error: VmError) -> Self {
        Self::new(error.into_kind())
    }
}

impl From<Infallible> for RuntimeError {
    #[inline]
    fn from(error: Infallible) -> Self {
        match error {}
    }
}

from_new! {
    RuntimeError {
        alloc::Error,
        alloc::alloc::AllocError,
        AccessError,
        AnySequenceTakeError,
        AnyObjError,
        StackError,
        VmErrorKind,
        ExpectedType,
    }
}

/// The kind of error encountered.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
#[doc(hidden)]
pub(crate) enum VmErrorKind {
    AllocError {
        error: alloc::Error,
    },
    AccessError {
        error: AccessError,
    },
    StackError {
        error: StackError,
    },
    SliceError {
        error: SliceError,
    },
    BadInstruction {
        error: BadInstruction,
    },
    BadJump {
        error: BadJump,
    },
    DynArgsUsed {
        error: DynArgsUsed,
    },
    Panic {
        reason: Panic,
    },
    NoRunningVm,
    Halted {
        halt: VmHaltInfo,
    },
    Overflow,
    Underflow,
    DivideByZero,
    MissingEntry {
        item: ItemBuf,
        hash: Hash,
    },
    MissingEntryHash {
        hash: Hash,
    },
    MissingFunction {
        hash: Hash,
    },
    MissingDeclaredFunction {
        item: ItemBuf,
        hash: Hash,
    },
    MissingContextFunction {
        hash: Hash,
    },
    NotOwned {
        type_info: TypeInfo,
    },
    MissingProtocolFunction {
        protocol: &'static Protocol,
        instance: TypeInfo,
    },
    MissingInstanceFunction {
        hash: Hash,
        instance: TypeInfo,
    },
    IpOutOfBounds {
        ip: usize,
        length: usize,
    },
    UnsupportedBinaryOperation {
        op: &'static str,
        lhs: TypeInfo,
        rhs: TypeInfo,
    },
    UnsupportedUnaryOperation {
        op: &'static str,
        operand: TypeInfo,
    },
    MissingStaticString {
        slot: usize,
    },
    MissingStaticBytes {
        slot: usize,
    },
    MissingStaticObjectKeys {
        slot: usize,
    },
    MissingDropSet {
        set: usize,
    },
    MissingJumpTable {
        table: usize,
    },
    MissingGlobals {
        slot: usize,
        name: Option<ItemBuf>,
    },
    BadGlobalSlot {
        slot: usize,
        name: Option<ItemBuf>,
    },
    UninitializedGlobal {
        slot: usize,
        name: Option<ItemBuf>,
    },
    MissingRtti {
        hash: Hash,
    },
    BadArgumentCount {
        actual: usize,
        expected: usize,
    },
    /// A walk over a value descended more deeply than it is allowed to.
    ///
    /// Comparing, ordering, hashing and formatting a value all recurse into the
    /// values it is made of, so a graph which nests too deeply is reported
    /// rather than overflowing the stack.
    MaxValueDepth {
        max: usize,
    },
    /// A value was nested more deeply than a constant is allowed to be.
    ///
    /// A `ConstValue` is built, walked, cloned and dropped by recursing over
    /// it, and the value it is built from is produced by evaluation, so how
    /// deep it is has nothing to do with how deep the source was.
    MaxConstDepth {
        max: usize,
    },
    /// A constant is made of more values than it is allowed to be.
    MaxConstSize {
        max: usize,
    },
    /// The array a constant is stored as does not describe a tree.
    ///
    /// A constant is one array of nodes in which every subtree is a contiguous
    /// run, so an array in which a node claims children it does not have is not
    /// a constant. Building one here cannot produce such an array; reading one
    /// back from somewhere else can.
    MalformedConstValue,
    /// Executions were nested more deeply than they are allowed to be.
    ///
    /// A call which a native function performs is driven by a machine of its
    /// own, which costs a native frame, so a script which nests them too deeply
    /// is reported rather than overflowing the stack.
    MaxExecutionDepth {
        max: usize,
    },
    BadEnvironmentCount {
        actual: usize,
        expected: usize,
    },
    BadArgument {
        arg: usize,
    },
    UnsupportedIndexSet {
        target: TypeInfo,
        index: TypeInfo,
        value: TypeInfo,
    },
    UnsupportedIndexGet {
        target: TypeInfo,
        index: TypeInfo,
    },
    UnsupportedTupleIndexGet {
        target: TypeInfo,
        index: usize,
    },
    UnsupportedTupleIndexSet {
        target: TypeInfo,
    },
    UnsupportedObjectSlotIndexGet {
        target: TypeInfo,
        field: Arc<StaticString>,
    },
    UnsupportedObjectSlotIndexSet {
        target: TypeInfo,
        field: Arc<StaticString>,
    },
    UnsupportedIs {
        value: TypeInfo,
        test_type: TypeInfo,
    },
    UnsupportedAs {
        value: TypeInfo,
    },
    UnsupportedAsTarget {
        value: TypeInfo,
    },
    UnsupportedCallFn {
        actual: TypeInfo,
    },
    ObjectIndexMissing {
        slot: usize,
    },
    MissingIndex {
        target: TypeInfo,
    },
    MissingIndexInteger {
        target: TypeInfo,
        index: VmIntegerRepr,
    },
    MissingIndexKey {
        target: TypeInfo,
    },
    OutOfRange {
        index: VmIntegerRepr,
        length: VmIntegerRepr,
    },
    UnsupportedTryOperand {
        actual: TypeInfo,
    },
    UnsupportedIterRangeInclusive {
        start: TypeInfo,
        end: TypeInfo,
    },
    UnsupportedIterRangeFrom {
        start: TypeInfo,
    },
    UnsupportedIterRange {
        start: TypeInfo,
        end: TypeInfo,
    },
    UnsupportedIterNextOperand {
        actual: TypeInfo,
    },
    ExpectedType {
        expected: TypeInfo,
        actual: TypeInfo,
    },
    ExpectedAny {
        actual: TypeInfo,
    },
    ExpectedNumber {
        actual: TypeInfo,
    },
    ExpectedEmpty {
        actual: TypeInfo,
    },
    ExpectedTuple {
        actual: TypeInfo,
    },
    ExpectedStruct {
        actual: TypeInfo,
    },
    MissingConstantConstructor {
        hash: Hash,
    },
    ValueToIntegerCoercionError {
        from: VmIntegerRepr,
        to: &'static str,
    },
    IntegerToValueCoercionError {
        from: VmIntegerRepr,
        to: &'static str,
    },
    ExpectedTupleLength {
        actual: usize,
        expected: usize,
    },
    ExpectedVecLength {
        actual: usize,
        expected: usize,
    },
    ConstNotSupported {
        actual: TypeInfo,
    },
    /// A cycle was encountered while evaluating a constant.
    ConstCycle,
    /// A constant value cannot be used as a pattern.
    UnsupportedConstPattern,
    MissingInterfaceEnvironment,
    ExpectedExitedExecutionState {
        actual: ExecutionState,
    },
    GeneratorComplete,
    FutureCompleted,
    // Used in rune-macros.
    MissingVariant {
        name: String,
    },
    MissingField {
        target: TypeInfo,
        field: String,
    },
    MissingVariantName,
    MissingStructField {
        target: &'static str,
        name: &'static str,
    },
    MissingTupleIndex {
        target: &'static str,
        index: usize,
    },
    ExpectedVariant {
        actual: TypeInfo,
    },
    UnsupportedObjectFieldGet {
        target: TypeInfo,
    },
    IllegalFloatComparison {
        lhs: f64,
        rhs: f64,
    },
    IllegalFloatOperation {
        value: f64,
    },
    MissingCallFrame,
    IllegalFormat,
}

impl fmt::Display for VmErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            VmErrorKind::AllocError { error } => error.fmt(f),
            VmErrorKind::AccessError { error } => error.fmt(f),
            VmErrorKind::StackError { error } => error.fmt(f),
            VmErrorKind::SliceError { error } => error.fmt(f),
            VmErrorKind::BadInstruction { error } => error.fmt(f),
            VmErrorKind::BadJump { error } => error.fmt(f),
            VmErrorKind::DynArgsUsed { error } => error.fmt(f),
            VmErrorKind::Panic { reason } => write!(f, "Panicked: {reason}"),
            VmErrorKind::NoRunningVm => write!(f, "No running virtual machines"),
            // A halt says what the machine did, and each of the three is a
            // different thing to have happened: one is the host's own limit
            // doing what it was set to do, and the other two are a function
            // being called as if it were something it is not.
            VmErrorKind::Halted { halt } => match halt {
                VmHaltInfo::Limited => write!(f, "Exhausted the budget it was given"),
                VmHaltInfo::Yielded => write!(
                    f,
                    "Yielded, but was called as if it could not - a generator has to be \
                     driven through an execution"
                ),
                VmHaltInfo::Awaited => write!(
                    f,
                    "Awaited, but was called as if it could not - an asynchronous function \
                     has to be called asynchronously"
                ),
            },
            VmErrorKind::Overflow => write!(f, "Numerical overflow"),
            VmErrorKind::Underflow => write!(f, "Numerical underflow"),
            VmErrorKind::DivideByZero => write!(f, "Division by zero"),
            VmErrorKind::MissingEntry { item, hash } => {
                write!(f, "Missing entry `{item}` with hash `{hash}`")
            }
            VmErrorKind::MissingEntryHash { hash } => {
                write!(f, "Missing entry with hash `{hash}`")
            }
            VmErrorKind::MissingFunction { hash } => {
                write!(f, "Missing function with hash `{hash}`")
            }
            VmErrorKind::MissingDeclaredFunction { item, hash } => {
                write!(
                    f,
                    "Function `{item}` (hash `{hash}`) is declared but not provided by the host"
                )
            }
            VmErrorKind::MissingContextFunction { hash } => {
                write!(f, "Missing context function with hash `{hash}`")
            }
            VmErrorKind::NotOwned { type_info } => {
                write!(f, "Cannot use owned operations for {type_info}")
            }
            VmErrorKind::MissingProtocolFunction { protocol, instance } => {
                write!(f, "Missing protocol function `{protocol}` for `{instance}`")
            }
            VmErrorKind::MissingInstanceFunction { hash, instance } => {
                write!(f, "Missing instance function `{hash}` for `{instance}`")
            }
            VmErrorKind::IpOutOfBounds { ip, length } => write!(
                f,
                "Instruction pointer `{ip}` is out-of-bounds `0-{length}`",
            ),
            VmErrorKind::UnsupportedBinaryOperation { op, lhs, rhs } => {
                write!(
                    f,
                    "Unsupported binary operation `{op}` on `{lhs}` and `{rhs}`",
                )
            }
            VmErrorKind::UnsupportedUnaryOperation { op, operand } => {
                write!(f, "Unsupported unary operation `{op}` on {operand}")
            }
            VmErrorKind::MissingStaticString { slot } => {
                write!(f, "Static string slot {slot} does not exist")
            }
            VmErrorKind::MissingStaticBytes { slot } => {
                write!(f, "Static bytes slot {slot} does not exist")
            }
            VmErrorKind::MissingStaticObjectKeys { slot } => {
                write!(f, "Static object keys slot {slot} does not exist")
            }
            VmErrorKind::MissingDropSet { set } => {
                write!(f, "Static drop set {set} does not exist")
            }
            VmErrorKind::MissingJumpTable { table } => {
                write!(f, "Static jump table {table} does not exist")
            }
            VmErrorKind::MissingGlobals { slot, name } => {
                write!(f, "No storage has been configured for the static ")?;
                fmt_global(f, *slot, name.as_deref())
            }
            VmErrorKind::BadGlobalSlot { slot, name } => {
                write!(f, "The configured storage has no slot for the static ")?;
                fmt_global(f, *slot, name.as_deref())
            }
            VmErrorKind::UninitializedGlobal { slot, name } => {
                write!(f, "Reading uninitialized static ")?;
                fmt_global(f, *slot, name.as_deref())
            }
            VmErrorKind::MissingRtti { hash } => {
                write!(f, "Missing runtime information for type with hash `{hash}`")
            }
            VmErrorKind::BadArgumentCount { actual, expected } => {
                write!(f, "Wrong number of arguments {actual}, expected {expected}",)
            }
            VmErrorKind::MaxValueDepth { max } => {
                write!(f, "Value is nested too deeply to walk, limit is {max}")
            }
            VmErrorKind::MaxConstSize { max } => {
                write!(f, "Value is too large to be a constant, limit is {max}")
            }
            VmErrorKind::MalformedConstValue => {
                write!(f, "Constant value is not a tree")
            }
            VmErrorKind::MaxConstDepth { max } => {
                write!(
                    f,
                    "Value is nested too deeply to be a constant, limit is {max}"
                )
            }
            VmErrorKind::MaxExecutionDepth { max } => {
                write!(f, "Executions are nested too deeply, limit is {max}")
            }
            VmErrorKind::BadEnvironmentCount { actual, expected } => write!(
                f,
                "Wrong environment size `{actual}`, expected `{expected}`",
            ),
            VmErrorKind::BadArgument { arg } => write!(f, "Bad argument #{arg}"),
            VmErrorKind::UnsupportedIndexSet {
                target,
                index,
                value,
            } => write!(
                f,
                "The index set operation `{target}[{index}] = {value}` is not supported",
            ),
            VmErrorKind::UnsupportedIndexGet { target, index } => write!(
                f,
                "The index get operation `{target}[{index}]` is not supported",
            ),
            VmErrorKind::UnsupportedTupleIndexGet { target, index } => write!(
                f,
                "The tuple index get {index} operation is not supported on `{target}`",
            ),
            VmErrorKind::UnsupportedTupleIndexSet { target } => write!(
                f,
                "The tuple index set operation is not supported on `{target}`",
            ),
            VmErrorKind::UnsupportedObjectSlotIndexGet { target, field } => {
                write!(f, "Field `{field}` not available on `{target}`")
            }
            VmErrorKind::UnsupportedObjectSlotIndexSet { target, field } => {
                write!(f, "Field `{field}` not available to set on `{target}`")
            }
            VmErrorKind::UnsupportedIs { value, test_type } => {
                write!(f, "Operation `{value} is {test_type}` is not supported")
            }
            VmErrorKind::UnsupportedAs { value } => write!(
                f,
                "Type `{value}` cannot be converted with `as`, which only converts between `i64`, `u64` and `f64`"
            ),
            // The type being converted to is not something the machine can name
            // - all it has is a hash, which tells whoever wrote it nothing the
            // source in front of them does not already say. What `as` can
            // convert to is the half which is worth saying.
            VmErrorKind::UnsupportedAsTarget { value } => write!(
                f,
                "Type `{value}` cannot be converted with `as` to that type, which only converts to `i64`, `u64` or `f64`"
            ),
            VmErrorKind::UnsupportedCallFn { actual } => write!(
                f,
                "Type `{actual}` cannot be called since it's not a function",
            ),
            VmErrorKind::ObjectIndexMissing { slot } => {
                write!(f, "Missing index by static string slot `{slot}`")
            }
            VmErrorKind::MissingIndex { target } => {
                write!(f, "Type `{target}` missing index")
            }
            VmErrorKind::MissingIndexInteger { target, index } => {
                write!(f, "Type `{target}` missing integer index `{index}`")
            }
            VmErrorKind::MissingIndexKey { target } => {
                write!(f, "Type `{target}` missing index")
            }
            VmErrorKind::OutOfRange { index, length } => write!(
                f,
                "Index out of bounds, the length is `{length}` but the index is `{index}`",
            ),
            VmErrorKind::UnsupportedTryOperand { actual } => {
                write!(f, "Type `{actual}` is not supported as try operand")
            }
            VmErrorKind::UnsupportedIterRangeInclusive { start, end } => {
                write!(f, "Cannot build an iterator out of {start}..={end}")
            }
            VmErrorKind::UnsupportedIterRangeFrom { start } => {
                write!(f, "Cannot build an iterator out of {start}..")
            }
            VmErrorKind::UnsupportedIterRange { start, end } => {
                write!(f, "Cannot build an iterator out of {start}..{end}")
            }
            VmErrorKind::UnsupportedIterNextOperand { actual } => {
                write!(f, "Type `{actual}` is not supported as iter-next operand")
            }
            VmErrorKind::ExpectedType { expected, actual } => {
                write!(f, "Expected type `{expected}` but found `{actual}`")
            }
            VmErrorKind::ExpectedAny { actual } => {
                write!(f, "Expected `Any` type, but found `{actual}`")
            }
            VmErrorKind::ExpectedNumber { actual } => {
                write!(f, "Expected number type, but found `{actual}`")
            }
            VmErrorKind::ExpectedEmpty { actual } => {
                write!(f, "Expected empty, but found `{actual}`")
            }
            VmErrorKind::ExpectedTuple { actual } => {
                write!(f, "Expected tuple, but found `{actual}`")
            }
            VmErrorKind::ExpectedStruct { actual } => {
                write!(f, "Expected struct, but found `{actual}`")
            }
            VmErrorKind::MissingConstantConstructor { hash } => {
                write!(f, "Missing constant constructor for type with hash {hash}")
            }
            VmErrorKind::ValueToIntegerCoercionError { from, to } => {
                write!(f, "Failed to convert value `{from}` to integer `{to}`")
            }
            VmErrorKind::IntegerToValueCoercionError { from, to } => {
                write!(f, "Failed to convert integer `{from}` to value `{to}`")
            }
            VmErrorKind::ExpectedTupleLength { actual, expected } => write!(
                f,
                "Expected a tuple of length `{expected}`, but found one with length `{actual}`",
            ),
            VmErrorKind::ExpectedVecLength { actual, expected } => write!(
                f,
                "Expected a vector of length `{expected}`, but found one with length `{actual}`",
            ),
            VmErrorKind::ConstNotSupported { actual } => {
                write!(f, "Type `{actual}` can't be converted to a constant value")
            }
            VmErrorKind::ConstCycle => {
                write!(f, "Constant cycle detected")
            }
            VmErrorKind::UnsupportedConstPattern => {
                write!(f, "Unsupported constant value in pattern")
            }
            VmErrorKind::MissingInterfaceEnvironment => {
                write!(f, "Missing interface environment")
            }
            VmErrorKind::ExpectedExitedExecutionState { actual } => {
                write!(f, "Expected exited execution state, but was {actual}")
            }
            VmErrorKind::GeneratorComplete => {
                write!(f, "Cannot resume a generator that has completed")
            }
            VmErrorKind::FutureCompleted => write!(f, "Future already completed"),
            VmErrorKind::MissingVariant { name } => write!(f, "No variant matching `{name}`"),
            VmErrorKind::MissingField { target, field } => {
                write!(f, "Missing field `{field}` on `{target}`")
            }
            VmErrorKind::MissingVariantName => {
                write!(f, "missing variant name in runtime information")
            }
            VmErrorKind::MissingStructField { target, name } => write!(
                f,
                "missing dynamic field for struct field `{target}::{name}`",
            ),
            VmErrorKind::MissingTupleIndex { target, index } => write!(
                f,
                "missing dynamic index #{index} in tuple struct `{target}`",
            ),
            VmErrorKind::ExpectedVariant { actual } => {
                write!(f, "Expected an enum variant, but got `{actual}`")
            }
            VmErrorKind::UnsupportedObjectFieldGet { target } => write!(
                f,
                "The object field get operation is not supported on `{target}`",
            ),
            VmErrorKind::IllegalFloatComparison { lhs, rhs } => {
                write!(
                    f,
                    "Cannot perform a comparison of the floats {lhs} and {rhs}",
                )
            }
            VmErrorKind::IllegalFloatOperation { value } => {
                write!(f, "Cannot perform operation on float `{value}`")
            }
            VmErrorKind::MissingCallFrame => {
                write!(f, "Missing call frame for internal vm call")
            }
            VmErrorKind::IllegalFormat => {
                write!(f, "Value cannot be formatted")
            }
        }
    }
}

impl From<Infallible> for VmErrorKind {
    #[inline]
    fn from(error: Infallible) -> Self {
        match error {}
    }
}

impl<E> From<StoreError<E>> for VmErrorKind
where
    VmErrorKind: From<E>,
{
    #[inline]
    fn from(value: StoreError<E>) -> Self {
        match value.into_kind() {
            StoreErrorKind::Stack(error) => VmErrorKind::StackError { error },
            StoreErrorKind::Error(error) => VmErrorKind::from(error),
            StoreErrorKind::Alloc(error) => VmErrorKind::AllocError { error },
        }
    }
}

impl From<RuntimeError> for VmErrorKind {
    #[inline]
    fn from(value: RuntimeError) -> Self {
        value.into_vm_error_kind()
    }
}

impl From<AnySequenceTakeError> for VmErrorKind {
    #[inline]
    fn from(value: AnySequenceTakeError) -> Self {
        match value {
            AnySequenceTakeError::Access(error) => Self::from(error),
            AnySequenceTakeError::Alloc(error) => Self::from(error),
        }
    }
}

impl From<AnyObjError> for VmErrorKind {
    #[inline]
    fn from(value: AnyObjError) -> Self {
        match value.into_kind() {
            AnyObjErrorKind::Alloc(error) => Self::from(error),
            AnyObjErrorKind::Cast(expected, actual) => VmErrorKind::ExpectedType {
                expected: TypeInfo::any_type_info(expected),
                actual,
            },
            AnyObjErrorKind::AccessError(error) => Self::from(error),
            AnyObjErrorKind::NotOwned(type_info) => VmErrorKind::NotOwned { type_info },
        }
    }
}

impl From<AccessError> for VmErrorKind {
    #[inline]
    fn from(error: AccessError) -> Self {
        VmErrorKind::AccessError { error }
    }
}

impl From<StackError> for VmErrorKind {
    #[inline]
    fn from(error: StackError) -> Self {
        VmErrorKind::StackError { error }
    }
}

impl From<SliceError> for VmErrorKind {
    #[inline]
    fn from(error: SliceError) -> Self {
        VmErrorKind::SliceError { error }
    }
}

impl From<BadInstruction> for VmErrorKind {
    #[inline]
    fn from(error: BadInstruction) -> Self {
        VmErrorKind::BadInstruction { error }
    }
}

impl From<BadJump> for VmErrorKind {
    #[inline]
    fn from(error: BadJump) -> Self {
        VmErrorKind::BadJump { error }
    }
}

impl From<DynArgsUsed> for VmErrorKind {
    #[inline]
    fn from(error: DynArgsUsed) -> Self {
        VmErrorKind::DynArgsUsed { error }
    }
}

impl From<alloc::Error> for VmErrorKind {
    #[inline]
    fn from(error: alloc::Error) -> Self {
        VmErrorKind::AllocError { error }
    }
}

impl From<alloc::alloc::AllocError> for VmErrorKind {
    #[inline]
    fn from(error: alloc::alloc::AllocError) -> Self {
        VmErrorKind::AllocError {
            error: error.into(),
        }
    }
}

impl VmErrorKind {
    /// Bad argument.
    pub(crate) fn bad_argument(arg: usize) -> Self {
        Self::BadArgument { arg }
    }

    /// Construct an expected error.
    pub(crate) fn expected<T>(actual: TypeInfo) -> Self
    where
        T: ?Sized + TypeOf,
    {
        Self::ExpectedType {
            expected: T::type_info(),
            actual,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(test, derive(PartialEq))]
enum VmIntegerReprKind {
    Signed(i128),
    Unsigned(u128),
    Isize(isize),
    Usize(usize),
}

/// A type-erased integer representation.
#[derive(Clone)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct VmIntegerRepr {
    kind: VmIntegerReprKind,
}

impl VmIntegerRepr {
    #[inline]
    fn new(kind: VmIntegerReprKind) -> Self {
        Self { kind }
    }
}

macro_rules! impl_from {
    ($($variant:ident => [$($ty:ty),* $(,)?]),* $(,)?) => {
        $($(
            impl From<$ty> for VmIntegerRepr {
                #[inline]
                fn from(value: $ty) -> Self {
                    Self::new(VmIntegerReprKind::$variant(From::from(value)))
                }
            }
        )*)*
    };
}

impl_from! {
    Signed => [i8, i16, i32, i64, i128],
    Unsigned => [u8, u16, u32, u64, u128],
    Isize => [isize],
    Usize => [usize],
}

impl fmt::Display for VmIntegerRepr {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            VmIntegerReprKind::Signed(value) => value.fmt(f),
            VmIntegerReprKind::Unsigned(value) => value.fmt(f),
            VmIntegerReprKind::Isize(value) => value.fmt(f),
            VmIntegerReprKind::Usize(value) => value.fmt(f),
        }
    }
}

impl fmt::Debug for VmIntegerRepr {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.kind.fmt(f)
    }
}

/// Format a static item for diagnostics, using its name if debug information
/// was available and falling back to its slot if it wasn't.
fn fmt_global(f: &mut fmt::Formatter<'_>, slot: usize, name: Option<&Item>) -> fmt::Result {
    match name {
        Some(name) => write!(f, "`{name}` (slot {slot})"),
        None => write!(f, "in slot {slot}"),
    }
}
