//! Runtime module for Rune.

#[cfg(test)]
mod tests;

#[macro_use]
mod macros;

mod steps_between;
use self::steps_between::StepsBetween;

mod hint;
pub(crate) use self::hint::hint_capacity;

mod dynamic;
pub use self::dynamic::{DynamicEmpty, DynamicStruct, DynamicTuple};

mod access;
pub use self::access::AccessError;
pub(crate) use self::access::{Access, RawAccessGuard, Snapshot};

mod borrow_mut;
pub use self::borrow_mut::BorrowMut;

mod borrow_ref;
pub use self::borrow_ref::BorrowRef;

mod any_obj_vtable;
use self::any_obj_vtable::AnyObjVtable;

mod any_obj;
pub use self::any_obj::{AnyObj, AnyObjError};
use self::any_obj::{AnyObjData, AnyObjErrorKind};
pub(crate) use self::any_obj::{AnyObjDrop, RawAnyObjGuard};

mod shared;
pub use self::shared::Shared;

mod args;
pub use self::args::{Args, FixedArgs};
pub(crate) use self::args::{DynArgs, DynArgsUsed, DynGuardedArgs};

mod awaited;
pub(crate) use self::awaited::Awaited;

pub mod budget;

mod bytes;
pub use self::bytes::{bytes_slice_index_get, Bytes};

mod call;
pub use self::call::Call;

mod const_value;
#[doc(hidden)]
pub use self::const_value::ToConstValue;
pub use self::const_value::{
    from_const_value, to_const_value, ConstConstruct, ConstConstructImpl, ConstFields,
    ConstFieldsIter, ConstValue, ConstValueBuf, FromConstValue,
};
pub(crate) use self::const_value::{
    ConstContext, ConstNodeKind, EmptyConstContext, LookupRtti, UnitConstContext, MAX_CONST_DEPTH,
};

pub mod debug;
pub use self::debug::{DebugGlobal, DebugInfo, DebugInst};

mod env;

pub mod format;
pub use self::format::{Format, FormatSpec};

mod from_value;
pub use self::from_value::{from_value, FromValue, UnsafeToMut, UnsafeToRef};

mod function;
pub use self::function::{Function, SyncFunction};

mod future;
pub use self::future::Future;
pub(crate) use self::future::SelectFuture;

mod globals;
pub use self::globals::{Globals, GlobalsError};

pub(crate) mod generator;
pub use self::generator::Generator;

mod generator_state;
pub use self::generator_state::GeneratorState;

mod guarded_args;
pub use self::guarded_args::GuardedArgs;

pub(crate) mod into_output;
pub use self::into_output::IntoOutput;

pub(crate) mod inst;
pub use self::inst::{Address, Inst, Output};
pub(crate) use self::inst::{
    InstArithmeticOp, InstBitwiseOp, InstOp, InstRange, InstShiftOp, InstTarget, InstValue,
    PanicReason,
};

mod iterator;
pub use self::iterator::Iterator;

mod r#type;
pub use self::r#type::Type;

mod label;
pub use self::label::DebugLabel;
pub(crate) use self::label::Label;

pub(crate) mod object;
pub use self::object::Object;

mod panic;
pub(crate) use self::panic::{BoxedPanic, Panic};

mod protocol;
pub use self::protocol::Protocol;

mod protocol_caller;
pub(crate) use self::protocol_caller::{EnvProtocolCaller, ProtocolCaller};

pub(crate) mod range_from;
pub use self::range_from::RangeFrom;

mod range_full;
pub use self::range_full::RangeFull;

mod range_to_inclusive;
pub use self::range_to_inclusive::RangeToInclusive;

mod range_to;
pub use self::range_to::RangeTo;

pub(crate) mod range_inclusive;
pub use self::range_inclusive::RangeInclusive;

pub(crate) mod range;
pub use self::range::Range;

mod random;
pub(crate) use self::random::{hash_state, table_state, RandomSource, VmRandom};

mod runtime_context;
pub use self::runtime_context::RuntimeContext;

mod select;
pub(crate) use self::select::Select;

mod r#ref;
use self::r#ref::RefVtable;
pub use self::r#ref::{Mut, RawAnyGuard, Ref};

mod memory;
pub use self::memory::{Memory, SliceError, Stack, StackError, StoreError};
pub(crate) use self::memory::{Pair, StoreErrorKind};

mod static_string;
pub use self::static_string::StaticString;

mod stream;
pub use self::stream::Stream;

mod to_value;
#[doc(hidden)]
pub use self::to_value::ToValue;
pub use self::to_value::{to_value, IntoReturn, UnsafeToValue};

mod tuple;
pub use self::tuple::{OwnedTuple, Tuple};

mod type_info;
pub use self::type_info::{AnyTypeInfo, TypeInfo};

mod type_of;
pub use self::type_of::{MaybeTypeOf, TypeHash, TypeOf};

pub mod unit;
pub(crate) use self::unit::UnitFn;
pub use self::unit::{Unit, UnitStorage};

mod value;
pub use self::value::{
    Accessor, Dismantle, EmptyStruct, Handover, Inline, RawValueGuard, Rtti, Struct, TupleStruct,
    TypeValue, Value, ValueMutGuard, ValueRefGuard,
};
pub(crate) use self::value::{AnySequence, AnySequenceTakeError, Repr, RttiKind, Worklist};

pub mod slice;

mod vec;
pub use self::vec::Vec;

mod vec_tuple;
pub use self::vec_tuple::VecTuple;

mod vm;
use self::vm::CallResultOnly;
pub use self::vm::{CallFrame, Isolated, Vm};

mod vm_call;
pub(crate) use self::vm_call::VmCall;

pub(crate) mod vm_diagnostics;
pub use self::vm_diagnostics::VmDiagnostics;
pub(crate) use self::vm_diagnostics::VmDiagnosticsObj;

mod vm_error;
#[cfg(feature = "emit")]
pub(crate) use self::vm_error::VmErrorAt;
#[allow(deprecated)]
pub use self::vm_error::VmResult;
pub use self::vm_error::{ExpectedType, RuntimeError, VmError};
pub(crate) use self::vm_error::{VmErrorKind, VmIntegerRepr};

mod vm_execution;
pub(crate) use self::vm_execution::ExecutionState;
pub use self::vm_execution::{VmExecution, VmOutcome, VmResume, VmSendExecution};

mod vm_halt;
pub(crate) use self::vm_halt::{VmHalt, VmHaltInfo};

mod fmt;
pub use self::fmt::Formatter;

mod control_flow;
pub use self::control_flow::ControlFlow;

mod hasher;
pub use self::hasher::Hasher;

crate::declare_dyn_fn! {
    struct FunctionHandlerVTable;

    /// A function handler.
    pub struct FunctionHandler {
        fn call(memory: &mut dyn Memory, addr: Address, count: usize, out: Output) -> Result<(), VmError>;
    }
}

pub(crate) type FieldMap<K, V> = crate::alloc::HashMap<K, V>;

#[inline(always)]
pub(crate) fn new_field_map<K, V>() -> FieldMap<K, V> {
    FieldMap::new()
}

#[inline(always)]
pub(crate) fn new_field_hash_map_with_capacity<K, V>(
    cap: usize,
) -> crate::alloc::Result<FieldMap<K, V>> {
    FieldMap::try_with_capacity(cap)
}
