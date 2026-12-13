use core::fmt;
use core::future::Future;
use core::mem::replace;
use core::pin::{pin, Pin};
use core::task::{ready, Context, Poll, RawWaker, RawWakerVTable, Waker};

use crate::alloc::prelude::*;
use crate::async_vm_try;
use crate::runtime::budget::Budget;
use crate::runtime::{budget, env, Awaited};
use crate::shared::AssertSend;
use crate::sync::Arc;

use super::{
    Address, GeneratorState, Globals, Handover, Output, RuntimeContext, Unit, Value, Vm,
    VmDiagnostics, VmError, VmErrorKind, VmHalt, VmHaltInfo,
};

static COMPLETE_WAKER_VTABLE: RawWakerVTable = RawWakerVTable::new(
    |_| RawWaker::new(&(), &COMPLETE_WAKER_VTABLE),
    |_| {},
    |_| {},
    |_| {},
);

// SAFETY: This waker does nothing.
static COMPLETE_WAKER: Waker =
    unsafe { Waker::from_raw(RawWaker::new(&(), &COMPLETE_WAKER_VTABLE)) };

/// The state of an execution. We keep track of this because it's important to
/// correctly interact with functions that yield (like generators and streams)
/// by initially just calling the function, then by providing a value pushed
/// onto the stack.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub(crate) enum ExecutionState {
    /// The initial state of an execution.
    Initial,
    /// execution is waiting.
    Resumed(Output),
    /// Suspended execution.
    Suspended,
    /// Execution exited.
    Exited(Option<Address>),
}

impl fmt::Display for ExecutionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExecutionState::Initial => write!(f, "initial"),
            ExecutionState::Resumed(out) => write!(f, "resumed({out})"),
            ExecutionState::Suspended => write!(f, "suspended"),
            ExecutionState::Exited(..) => write!(f, "exited"),
        }
    }
}

#[derive(TryClone)]
#[try_clone(crate)]
pub(crate) struct VmExecutionState {
    pub(crate) context: Option<Arc<RuntimeContext>>,
    pub(crate) unit: Option<Arc<Unit>>,
    pub(crate) globals: Option<Globals>,
}

impl VmExecutionState {
    fn restore(self, vm: &mut Vm) {
        if let Some(context) = self.context {
            *vm.context_mut() = context;
        }

        if let Some(unit) = self.unit {
            *vm.unit_mut() = unit;
        }

        if let Some(globals) = self.globals {
            *vm.globals_mut() = globals;
        }
    }
}

/// The execution environment for a virtual machine.
///
/// When an execution is dropped, the stack of the stack of the head machine
/// will be cleared.
pub struct VmExecution<T> {
    /// The current head vm which holds the execution.
    vm: T,
    /// The state of an execution.
    state: ExecutionState,
    /// Indicates the current stack of suspended contexts.
    states: Vec<VmExecutionState>,
    /// What the function which is running belongs to, if that isn't what the
    /// machine has. Only set while the execution isn't being driven, see
    /// [`Driven`].
    parked: Option<VmExecutionState>,
}

impl<T> VmExecution<T> {
    /// Construct an execution from a virtual machine.
    #[inline]
    pub(crate) fn new(vm: T) -> Self {
        Self {
            vm,
            state: ExecutionState::Initial,
            states: Vec::new(),
            parked: None,
        }
    }

    /// Get a reference to the current virtual machine.
    ///
    /// The machine has its own context, unit and globals, even if the execution
    /// was interrupted inside of a function which belongs to another unit. The
    /// instruction pointer is that of the interrupted function, so use
    /// [`VmExecution::unit`] to look it up.
    #[inline]
    pub fn vm(&self) -> &Vm
    where
        T: AsRef<Vm>,
    {
        self.vm.as_ref()
    }

    /// Get the unit of the function which is being executed.
    ///
    /// This is the unit which [`Vm::ip`] and [`Vm::last_ip`] refer to. It
    /// differs from [`Vm::unit`] if the execution was interrupted inside of a
    /// function which belongs to another unit.
    #[inline]
    pub fn unit(&self) -> &Arc<Unit>
    where
        T: AsRef<Vm>,
    {
        let parked = self.parked.as_ref().and_then(|state| state.unit.as_ref());
        parked.unwrap_or_else(|| self.vm.as_ref().unit())
    }

    /// Get a mutable reference the current virtual machine.
    #[inline]
    pub fn vm_mut(&mut self) -> &mut Vm
    where
        T: AsMut<Vm>,
    {
        self.vm.as_mut()
    }
}

impl<T> VmExecution<T>
where
    T: AsMut<Vm>,
{
    /// Coerce the current execution into a generator if appropriate.
    ///
    /// ```
    /// use rune::Vm;
    /// use rune::sync::Arc;
    ///
    /// let mut sources = rune::sources! {
    ///     entry => {
    ///         pub fn main() {
    ///             yield 1;
    ///             yield 2;
    ///         }
    ///     }
    /// };
    ///
    /// let unit = rune::prepare(&mut sources).build()?;
    /// let unit = Arc::try_new(unit)?;
    /// let mut vm = Vm::without_runtime(unit)?;
    ///
    /// let mut generator = vm.execute(["main"], ())?.into_generator();
    ///
    /// let mut n = 1i64;
    ///
    /// while let Some(value) = generator.next()? {
    ///     let value: i64 = rune::from_value(value)?;
    ///     assert_eq!(value, n);
    ///     n += 1;
    /// }
    /// # Ok::<_, rune::support::Error>(())
    /// ```
    pub fn into_generator(self) -> VmGenerator<T> {
        VmGenerator {
            execution: Some(self),
        }
    }

    /// Coerce the current execution into a stream if appropriate.
    ///
    /// ```
    /// use rune::Vm;
    /// use rune::sync::Arc;
    ///
    /// # futures_executor::block_on(async move {
    /// let mut sources = rune::sources! {
    ///     entry => {
    ///         pub async fn main() {
    ///             yield 1;
    ///             yield 2;
    ///         }
    ///     }
    /// };
    ///
    /// let unit = rune::prepare(&mut sources).build()?;
    /// let unit = Arc::try_new(unit)?;
    /// let mut vm = Vm::without_runtime(unit)?;
    ///
    /// let mut stream = vm.execute(["main"], ())?.into_stream();
    ///
    /// let mut n = 1i64;
    ///
    /// while let Some(value) = stream.next().await? {
    ///     let value: i64 = rune::from_value(value)?;
    ///     assert_eq!(value, n);
    ///     n += 1;
    /// }
    /// # Ok::<_, rune::support::Error>(())
    /// # })?;
    /// # Ok::<_, rune::support::Error>(())
    /// ```
    pub fn into_stream(self) -> VmStream<T> {
        VmStream {
            execution: Some(self),
        }
    }
}

impl<T> VmExecution<T>
where
    T: AsMut<Vm>,
{
    /// Synchronously complete the current execution.
    ///
    /// # Errors
    ///
    /// If anything except the completion of the execution is encountered, this
    /// will result in an error.
    ///
    /// To handle other outcomes and more configurability see
    /// [`VmExecution::resume`].
    pub fn complete(&mut self) -> Result<Value, VmError> {
        self.resume().complete()?.into_complete()
    }

    /// Asynchronously complete the current execution.
    ///
    /// # Errors
    ///
    /// If anything except the completion of the execution is encountered, this
    /// will result in an error.
    ///
    /// To handle other outcomes and more configurability see
    /// [`VmExecution::resume`].
    pub async fn async_complete(&mut self) -> Result<Value, VmError> {
        self.resume().await?.into_complete()
    }

    /// Resume the current execution.
    ///
    /// To complete this operation synchronously, use [`VmResume::complete`].
    ///
    /// ## Resume with a value
    ///
    /// To resume an execution with a value, use [`VmResume::with_value`]. This
    /// requires that the execution has yielded first, otherwise an error will
    /// be produced.
    ///
    /// ## Resume with diagnostics
    ///
    /// To associated [`VmDiagnostics`] with the execution, use
    /// [`VmResume::with_diagnostics`].
    pub fn resume(&mut self) -> VmResume<'_, 'static, T> {
        VmResume {
            execution: self,
            diagnostics: None,
            awaited: None,
            init: Some(Value::empty()),
        }
    }

    /// End execution and perform debug checks.
    pub(crate) fn end(&mut self) -> Result<Value, VmError> {
        let ExecutionState::Exited(addr) = self.state else {
            return Err(VmError::new(VmErrorKind::ExpectedExitedExecutionState {
                actual: self.state,
            }));
        };

        let value = match addr {
            Some(addr) => self.vm.as_mut().stack().at(addr).clone(),
            None => Value::unit(),
        };

        debug_assert!(self.states.is_empty(), "Execution states should be empty");
        Ok(value)
    }

    /// Push a virtual machine state onto the execution.
    #[tracing::instrument(skip_all)]
    pub(crate) fn push_state(&mut self, state: VmExecutionState) -> Result<(), VmError> {
        tracing::trace!("pushing suspended state");
        // Nothing may fail once the state of the machine has been replaced,
        // since what it had would be lost.
        self.states.try_reserve(1)?;

        let vm = self.vm.as_mut();
        let context = state.context.map(|c| replace(vm.context_mut(), c));
        let unit = state.unit.map(|u| replace(vm.unit_mut(), u));
        let globals = state.globals.map(|g| replace(vm.globals_mut(), g));
        self.states.try_push(VmExecutionState {
            context,
            unit,
            globals,
        })?;
        Ok(())
    }

    /// Pop a virtual machine state from the execution and transfer the top of
    /// the stack from the popped machine.
    #[tracing::instrument(skip_all)]
    fn pop_state(&mut self) -> Result<(), VmError> {
        tracing::trace!("popping suspended state");

        let state = self.states.pop().ok_or(VmErrorKind::NoRunningVm)?;
        state.restore(self.vm.as_mut());
        Ok(())
    }

    /// Give the machine back its own context, unit and globals, keeping those
    /// of the function which is running for [`VmExecution::unpark`].
    fn park(&mut self) {
        if self.states.is_empty() {
            return;
        }

        // What the machine had to begin with is in the first state which
        // replaced it.
        let context = self.states.iter().find_map(|s| s.context.as_ref());
        let unit = self.states.iter().find_map(|s| s.unit.as_ref());
        let globals = self.states.iter().find_map(|s| s.globals.as_ref());

        let vm = self.vm.as_mut();

        self.parked = Some(VmExecutionState {
            context: context.map(|c| replace(vm.context_mut(), c.clone())),
            unit: unit.map(|u| replace(vm.unit_mut(), u.clone())),
            globals: globals.map(|g| replace(vm.globals_mut(), g.clone())),
        });
    }

    /// Undo [`VmExecution::park`].
    fn unpark(&mut self) {
        let Some(state) = self.parked.take() else {
            return;
        };

        state.restore(self.vm.as_mut());
    }
}

/// An execution which is being driven.
///
/// While a function which belongs to another unit runs, the machine has the
/// context, unit and globals of that function. The machine might be borrowed,
/// and nothing says that the execution is driven again, so it is given back its
/// own however driving it ends.
///
/// This is not done by dropping the [`VmExecution`], since implementing `Drop`
/// for it would extend how long it borrows the machine.
struct Driven<'a, T>(&'a mut VmExecution<T>)
where
    T: AsMut<Vm>;

impl<'a, T> Driven<'a, T>
where
    T: AsMut<Vm>,
{
    #[inline]
    fn new(execution: &'a mut VmExecution<T>) -> Self {
        execution.unpark();
        Self(execution)
    }
}

impl<T> Drop for Driven<'_, T>
where
    T: AsMut<Vm>,
{
    #[inline]
    fn drop(&mut self) {
        self.0.park();
    }
}

impl VmExecution<&mut Vm> {
    /// Convert the current execution into one which owns its virtual machine.
    ///
    /// The execution continues from where it is. The machine it borrowed is
    /// left empty, and can be used for another call.
    pub fn into_owned(self) -> VmExecution<Vm> {
        let empty = Vm::new(self.vm.context().clone(), self.vm.unit().clone())
            .with_globals(self.vm.globals().clone())
            .with_random(self.vm.random().clone());

        VmExecution {
            vm: replace(self.vm, empty),
            states: self.states,
            state: self.state,
            parked: self.parked,
        }
    }
}

/// A wrapper that makes [`VmExecution`] [`Send`].
///
/// This is accomplished by preventing any [`Value`] from escaping the [`Vm`].
/// As long as this is maintained, it is safe to send the execution across,
/// threads, and therefore schedule the future associated with the execution on
/// a thread pool like Tokio's through [tokio::spawn].
///
/// [tokio::spawn]: https://docs.rs/tokio/0/tokio/runtime/struct.Runtime.html#method.spawn
pub struct VmSendExecution(pub(crate) VmExecution<Vm>);

// Safety: we wrap all APIs around the [VmExecution], preventing values from
// escaping from contained virtual machine.
unsafe impl Send for VmSendExecution {}

impl VmSendExecution {
    /// Complete the current execution with support for async instructions.
    ///
    /// This requires that the result of the Vm is converted into a
    /// [crate::FromValue] that also implements [Send],  which prevents non-Send
    /// values from escaping from the virtual machine.
    pub fn complete(mut self) -> impl Future<Output = Result<Value, VmError>> + Send + 'static {
        let future = async move { self.0.resume().await.and_then(VmOutcome::into_complete) };

        // Safety: we wrap all APIs around the [VmExecution], preventing values
        // from escaping from contained virtual machine.
        unsafe { AssertSend::new(future) }
    }

    /// Alias for [`VmSendExecution::complete`].
    #[deprecated = "Use `VmSendExecution::complete`"]
    pub fn async_complete(self) -> impl Future<Output = Result<Value, VmError>> + Send + 'static {
        self.complete()
    }

    /// Complete the current execution with support for async instructions.
    ///
    /// This requires that the result of the Vm is converted into a
    /// [crate::FromValue] that also implements [Send],  which prevents non-Send
    /// values from escaping from the virtual machine.
    pub fn complete_with_diagnostics(
        mut self,
        diagnostics: &mut dyn VmDiagnostics,
    ) -> impl Future<Output = Result<Value, VmError>> + Send + '_ {
        let future = async move {
            self.0
                .resume()
                .with_diagnostics(diagnostics)
                .await
                .and_then(VmOutcome::into_complete)
        };

        // Safety: we wrap all APIs around the [VmExecution], preventing values
        // from escaping from contained virtual machine.
        unsafe { AssertSend::new(future) }
    }

    /// Alias for [`VmSendExecution::complete_with_diagnostics`].
    #[deprecated = "Use `VmSendExecution::complete_with_diagnostics`"]
    pub fn async_complete_with_diagnostics(
        self,
        diagnostics: &mut dyn VmDiagnostics,
    ) -> impl Future<Output = Result<Value, VmError>> + Send + '_ {
        self.complete_with_diagnostics(diagnostics)
    }
}

impl<T> TryClone for VmExecution<T>
where
    T: AsRef<Vm> + AsMut<Vm> + TryClone,
{
    #[inline]
    fn try_clone(&self) -> Result<Self, rune_alloc::Error> {
        Ok(Self {
            vm: self.vm.try_clone()?,
            state: self.state,
            states: self.states.try_clone()?,
            parked: self.parked.try_clone()?,
        })
    }
}

/// The outcome of completing an execution through a [`VmResume`] operation.
#[non_exhaustive]
pub enum VmOutcome {
    /// A value has been produced by the execution returning.
    Complete(Value),
    /// A value has been yielded by the execution.
    Yielded(Value),
    /// The execution has been limited.
    Limited,
}

impl VmOutcome {
    /// Convert the outcome into a [`GeneratorState`].
    ///
    /// # Errors
    ///
    /// If the execution is not in a state compatible with producing a generator
    /// state, such as having been completed or yielded, this will produce an
    /// error.
    pub fn into_generator_state(self) -> Result<GeneratorState, VmError> {
        match self {
            VmOutcome::Complete(value) => Ok(GeneratorState::Complete(value)),
            VmOutcome::Yielded(value) => Ok(GeneratorState::Yielded(value)),
            VmOutcome::Limited => Err(VmError::new(VmErrorKind::Halted {
                halt: VmHaltInfo::Limited,
            })),
        }
    }

    /// Convert the outcome into a completed value.
    ///
    /// # Errors
    ///
    /// If the execution hasn't returned, this will produce an error.
    pub fn into_complete(self) -> Result<Value, VmError> {
        match self {
            VmOutcome::Complete(value) => Ok(value),
            VmOutcome::Yielded(..) => Err(VmError::new(VmErrorKind::Halted {
                halt: VmHaltInfo::Yielded,
            })),
            VmOutcome::Limited => Err(VmError::new(VmErrorKind::Halted {
                halt: VmHaltInfo::Limited,
            })),
        }
    }
}

/// An execution that has been resumed.
///
/// This can either be completed as a future, which allows the execution to
/// perform asynchronous operations, or it can be completed by calling
/// [`VmResume::complete`] which will produce an error in case asynchronous
/// operations that need to be suspended are encountered.
pub struct VmResume<'this, 'diag, T> {
    execution: &'this mut VmExecution<T>,
    diagnostics: Option<&'diag mut dyn VmDiagnostics>,
    init: Option<Value>,
    awaited: Option<Awaited>,
}

impl<'this, 'diag, T> VmResume<'this, 'diag, T> {
    /// Associated a budget with the resumed execution.
    pub fn with_budget(self, budget: usize) -> Budget<Self> {
        budget::with(budget, self)
    }

    /// Associate a value with the resumed execution.
    ///
    /// This is necessary to provide a value for a generator which has yielded.
    pub fn with_value(self, value: Value) -> VmResume<'this, 'diag, T> {
        Self {
            init: Some(value),
            ..self
        }
    }

    /// Associate diagnostics with the execution.
    pub fn with_diagnostics<'a>(
        self,
        diagnostics: &'a mut dyn VmDiagnostics,
    ) -> VmResume<'this, 'a, T> {
        VmResume {
            execution: self.execution,
            diagnostics: Some(diagnostics),
            init: self.init,
            awaited: self.awaited,
        }
    }
}

impl<'this, 'diag, T> VmResume<'this, 'diag, T>
where
    T: AsMut<Vm>,
{
    /// Try to synchronously complete the run, returning the generator state it produced.
    ///
    /// This will error if the execution is suspended through awaiting.
    pub fn complete(self) -> Result<VmOutcome, VmError> {
        let this = pin!(self);
        let mut cx = Context::from_waker(&COMPLETE_WAKER);

        match this.poll(&mut cx) {
            Poll::Ready(result) => result,
            Poll::Pending => Err(VmError::new(VmErrorKind::Halted {
                halt: VmHaltInfo::Awaited,
            })),
        }
    }
}

impl<'this, 'diag, T> Future for VmResume<'this, 'diag, T>
where
    T: AsMut<Vm>,
{
    type Output = Result<VmOutcome, VmError>;

    #[inline]
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // SAFETY: We are ensuring that we never move this value or any
        // projected fields.
        let this = unsafe { Pin::get_unchecked_mut(self) };

        poll_resume(
            &mut *this.execution,
            &mut this.init,
            &mut this.awaited,
            this.diagnostics.as_deref_mut(),
            cx,
        )
    }
}

/// Drive an execution which has been resumed.
///
/// The state a resumed execution is driven with is taken apart here so that an
/// execution which is borrowed - [`VmResume`] - and one which is owned -
/// [`VmResumeOwned`] - are driven by the same loop.
fn poll_resume<T>(
    execution: &mut VmExecution<T>,
    init: &mut Option<Value>,
    awaited: &mut Option<Awaited>,
    mut diagnostics: Option<&mut (dyn VmDiagnostics + '_)>,
    cx: &mut Context<'_>,
) -> Poll<Result<VmOutcome, VmError>>
where
    T: AsMut<Vm>,
{
    // An execution which is driven from inside the native frames of another one
    // costs a native frame of its own, and a script decides how deeply it nests
    // them, so the nesting is bounded here rather than left to overflow.
    let _guard = async_vm_try!(env::enter_execution());

    let driven = Driven::new(execution);
    let execution = &mut *driven.0;

    if let Some(value) = init.take() {
        let state = replace(&mut execution.state, ExecutionState::Suspended);

        if let ExecutionState::Resumed(out) = state {
            let vm = execution.vm.as_mut();
            async_vm_try!(vm.store(out, value));
        }
    }

    loop {
        let vm = execution.vm.as_mut();

        if let Some(value) = &mut *awaited {
            // SAFETY: The awaited value is never moved for as long as it is
            // being polled.
            let value = unsafe { Pin::new_unchecked(value) };
            async_vm_try!(ready!(value.poll(cx, vm, &execution.states)));
            *awaited = None;
        }

        let result = vm.run(match diagnostics {
            Some(ref mut value) => Some(&mut **value),
            None => None,
        });

        match async_vm_try!(VmError::with_vm(result, vm, &execution.states)) {
            VmHalt::Exited(addr) => {
                execution.state = ExecutionState::Exited(addr);
            }
            VmHalt::Awaited(value) => {
                *awaited = Some(value);
                continue;
            }
            VmHalt::VmCall(vm_call) => {
                async_vm_try!(vm_call.into_execution(execution));
                continue;
            }
            VmHalt::Yielded(addr, out) => {
                let value = match addr {
                    Some(addr) => vm.stack().at(addr).clone(),
                    None => Value::unit(),
                };

                execution.state = ExecutionState::Resumed(out);
                return Poll::Ready(Ok(VmOutcome::Yielded(value)));
            }
            VmHalt::Limited => {
                return Poll::Ready(Ok(VmOutcome::Limited));
            }
        }

        if execution.states.is_empty() {
            let value = async_vm_try!(execution.end());
            return Poll::Ready(Ok(VmOutcome::Complete(value)));
        }

        async_vm_try!(execution.pop_state());
    }
}

/// A future which drives an execution it owns.
///
/// A future built out of an `async` block owns its execution too, but that
/// execution is only reachable from inside of the block. This is what an async
/// call produces instead, so that the values a suspended execution holds can be
/// handed over rather than dropped in place - see `Future::from_execution`.
pub(crate) struct VmResumeOwned {
    execution: VmExecution<Vm>,
    init: Option<Value>,
    awaited: Option<Awaited>,
}

impl VmResumeOwned {
    /// Drive the given execution to completion.
    pub(crate) fn new(execution: VmExecution<Vm>) -> Self {
        Self {
            execution,
            init: Some(Value::empty()),
            awaited: None,
        }
    }

    /// Hand over the values the execution is working over.
    ///
    /// Nothing borrows the stack in between polls, so this is available even
    /// while the execution is suspended.
    /// Swap the next value the execution is working over with `value`.
    pub(crate) fn dismantle(&mut self, out: &mut Handover<'_>) {
        out.consume(self.execution.vm_mut().stack_mut());
    }

    /// Test whether this execution has yet to run a single instruction.
    ///
    /// An execution in this state holds nothing but the arguments of the call
    /// which produced it, so the machine which awaits it can splice it in as an
    /// ordinary call frame instead of driving it as a nested machine - see
    /// [`Vm::splice_call`].
    ///
    /// [`Vm::splice_call`]: crate::runtime::Vm::splice_call
    pub(crate) fn is_unstarted(&self) -> bool {
        self.init.is_some()
            && self.awaited.is_none()
            && self.execution.states.is_empty()
            && matches!(self.execution.state, ExecutionState::Initial)
            && self.execution.vm.call_frames().is_empty()
    }

    /// Take the machine out of an unstarted execution, leaving an empty one
    /// which shares its unit, context and storage behind.
    pub(crate) fn take_vm(&mut self) -> Vm {
        let vm = &mut self.execution.vm;

        let replacement =
            Vm::new(vm.context().clone(), vm.unit().clone()).with_random(vm.random().clone());
        replace(vm, replacement)
    }
}

impl Future for VmResumeOwned {
    type Output = Result<Value, VmError>;

    #[inline]
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // SAFETY: We are ensuring that we never move this value or any
        // projected fields.
        let this = unsafe { Pin::get_unchecked_mut(self) };

        let outcome = ready!(poll_resume(
            &mut this.execution,
            &mut this.init,
            &mut this.awaited,
            None,
            cx
        ));

        Poll::Ready(outcome.and_then(VmOutcome::into_complete))
    }
}

/// A [`VmExecution`] that can be used with a generator api.
pub struct VmGenerator<T> {
    execution: Option<VmExecution<T>>,
}

impl<T> VmGenerator<T>
where
    T: AsMut<Vm>,
{
    /// Get the next value produced by this generator.
    ///
    /// See [`VmExecution::into_generator`].
    pub fn next(&mut self) -> Result<Option<Value>, VmError> {
        let Some(execution) = &mut self.execution else {
            return Ok(None);
        };

        let outcome = execution.resume().complete()?;

        match outcome {
            VmOutcome::Complete(_) => {
                self.execution = None;
                Ok(None)
            }
            VmOutcome::Yielded(value) => Ok(Some(value)),
            VmOutcome::Limited => Err(VmError::new(VmErrorKind::Halted {
                halt: VmHaltInfo::Limited,
            })),
        }
    }

    /// Resume the generator with a value and get the next [`GeneratorState`].
    ///
    /// See [`VmExecution::into_generator`].
    pub fn resume(&mut self, value: Value) -> Result<GeneratorState, VmError> {
        let execution = self
            .execution
            .as_mut()
            .ok_or(VmErrorKind::GeneratorComplete)?;

        let outcome = execution.resume().with_value(value).complete()?;

        match outcome {
            VmOutcome::Complete(value) => {
                self.execution = None;
                Ok(GeneratorState::Complete(value))
            }
            VmOutcome::Yielded(value) => Ok(GeneratorState::Yielded(value)),
            VmOutcome::Limited => Err(VmError::new(VmErrorKind::Halted {
                halt: VmHaltInfo::Limited,
            })),
        }
    }
}

/// A [`VmExecution`] that can be used with a stream api.
pub struct VmStream<T> {
    execution: Option<VmExecution<T>>,
}

impl<T> VmStream<T>
where
    T: AsMut<Vm>,
{
    /// Get the next value produced by this stream.
    ///
    /// See [`VmExecution::into_stream`].
    pub async fn next(&mut self) -> Result<Option<Value>, VmError> {
        let Some(execution) = &mut self.execution else {
            return Ok(None);
        };

        match execution.resume().await? {
            VmOutcome::Complete(value) => {
                self.execution = None;
                Ok(Some(value))
            }
            VmOutcome::Yielded(..) => Ok(None),
            VmOutcome::Limited => Err(VmError::new(VmErrorKind::Halted {
                halt: VmHaltInfo::Limited,
            })),
        }
    }

    /// Resume the stream with a value and return the next [`GeneratorState`].
    ///
    /// See [`VmExecution::into_stream`].
    pub async fn resume(&mut self, value: Value) -> Result<GeneratorState, VmError> {
        let execution = self
            .execution
            .as_mut()
            .ok_or(VmErrorKind::GeneratorComplete)?;

        match execution.resume().with_value(value).await? {
            VmOutcome::Complete(value) => {
                self.execution = None;
                Ok(GeneratorState::Complete(value))
            }
            VmOutcome::Yielded(value) => Ok(GeneratorState::Yielded(value)),
            VmOutcome::Limited => Err(VmError::new(VmErrorKind::Halted {
                halt: VmHaltInfo::Limited,
            })),
        }
    }
}
