# Multithreading

Rune is thread safe, but the [`Vm`] does not implement `Sync` so cannot directly
be shared across threads. This section details instead how you are intended to
use Rune in a multithreaded environment.

Compiling a [`Unit`] and a [`RuntimeContext`] are expensive operations compared
to the cost of calling a function. So you should try to do this as little as
possible. It is appropriate to recompile a script when the source of the script
changes. See the [Hot reloading] section for more information on this.

Once you have a `Unit` and a `RuntimeContext` they are thread safe and can be
used by multiple threads simultaneously through `Arc<Unit>` and
`Arc<RuntimeContext>`. Constructing a `Vm` with these through `Vm::new` is a
very cheap operation.

```rust
let unit: Arc<Unit> = /* todo */;
let context: Arc<RuntimeContext> = /* todo */;

std::thread::spawn(move || {
    let mut vm = Vm::new(context, unit);
    let value = vm.call(["function"], (42,))?;
    Ok(())
});
```

> Virtual machines allocate stack memory when created. To avoid allocating a new
> `Vm` on every call, store virtual machines in a pool or [thread locals]. Once
> a machine is acquired, you can swap its `Unit` and `RuntimeContext` with
> [`Vm::unit_mut`] and [`Vm::context_mut`].

[`Vm::send_execute`] checks that an execution is safe to send across threads,
which lets you spawn Rune futures on multithreaded async runtimes such as Tokio.
It does this by requiring captured arguments to be [`ConstValue`]s, which —
unlike [`Value`]s — are thread-safe:

```rust
{{#include ../../examples/examples/tokio_spawn.rs}}
```

## Statics across threads

[Static storage](./statics.md) follows the same rule as the [`Vm`]: a
[`Globals`] holds [`Value`]s, so it cannot be shared between threads. It is
built per machine, alongside the machine, out of the shared [`Unit`]:

```rust
let globals = Globals::new(unit.clone())?;
let mut vm = Vm::new(runtime, unit).with_globals(globals);
```

This is not a limitation so much as a division of labour. What makes a static
shared across threads is the *value* you put in it, not the storage holding it.
Assign a host type whose interior is synchronized, such as an `Arc<Mutex<..>>`,
an `Arc<RwLock<..>>`, an atomic, or a channel sender, and it is up to that value
to decide how concurrent access is handled. Each thread gets its own slot, and
every slot points at the same interior:

```rust
#[derive(Debug, Clone, Any)]
struct Counter {
    inner: Arc<Mutex<i64>>,
}
```

Cloning `Counter` produces another handle to the same `Mutex`, so each thread
can be handed its own clone before it builds its machine. Note that the clone
has to happen on the outside: a [`Value`] cannot cross a thread boundary, so
each thread converts its own clone into one.

This composes with the pool described above. A pooled machine keeps the storage
it was constructed with, so a worker which picks a machine out of the pool
already has the statics associated with it, so there is nothing to re-inject per
task. Warming the pool once means each machine resolves its statics once, and
every one of them still reaches the same shared interior.

```rust
{{#include ../../examples/examples/statics_threads.rs}}
```

```text
$> cargo run --example statics_threads
total: 4000
```

Finally, [`Function::into_sync`] converts a [`Function`] into a
[`SyncFunction`], a thread-safe variant that can be sent across threads. The
conversion is fallible: if the function is a closure, every value it captured
must be convertible to a [`ConstValue`], or the conversion fails.

[`ConstValue`]: https://docs.rs/rune/latest/rune/runtime/struct.ConstValue.html
[`Globals`]: https://docs.rs/rune/latest/rune/runtime/struct.Globals.html
[`Function::into_sync`]: https://docs.rs/rune/latest/rune/runtime/struct.Function.html#method.into_sync
[`Function`]: https://docs.rs/rune/latest/rune/runtime/struct.Function.html
[`notify`]: https://docs.rs/notify
[`RuntimeContext`]: https://docs.rs/rune/latest/rune/runtime/struct.RuntimeContext.html
[`SyncFunction`]: https://docs.rs/rune/latest/rune/runtime/struct.SyncFunction.html
[`Unit`]: https://docs.rs/rune/latest/rune/runtime/struct.Unit.html
[`Value`]: https://docs.rs/rune/latest/rune/runtime/struct.Value.html
[`Vm::context_mut`]: https://docs.rs/rune/latest/rune/runtime/struct.Vm.html#method.context_mut
[`Vm::send_execute`]: https://docs.rs/rune/latest/rune/runtime/struct.Vm.html#method.send_execute
[`Vm::unit_mut`]: https://docs.rs/rune/latest/rune/runtime/struct.Vm.html#method.unit_mut
[`Vm`]: https://docs.rs/rune/latest/rune/runtime/struct.Vm.html
[Hot reloading]: ./hot_reloading.md
[thread locals]: https://doc.rust-lang.org/std/macro.thread_local.html
