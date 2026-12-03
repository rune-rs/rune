# Call frames

Call frames isolate each function call on the virtual machine stack. A call
frame defines a slice of the stack, preventing instructions inside one function
from reading or writing values outside its own slice.

Call frames enforce two rules:
* Instructions cannot access values outside their current call frame.
* When returning from a call frame, its slice must be empty.

If either condition is violated, the virtual machine halts with an error.

Call frames serve two purposes. First, they give every function a clean local
address space: stack-relative instructions like `copy 0` always index from the
base of the current call frame.

Second, they act as a guardrail against compiler bugs by catching mismatched
stack pushes or pops early. Like [stack protection] in operating systems, this
is a helpful defense-in-depth check rather than a complete security boundary on
its own.

[stack protection]: https://en.wikipedia.org/wiki/Buffer_overflow_protection

To look closely at how call frames work, let's trace this program:

```rune
{{#include ../../scripts/book/the_stack/call_and_add.rn}}
```

```text
$> cargo run -- run scripts/book/the_stack/call_and_add.rn --trace --dump-stack
fn main() (0xe7fc1d6083100dcd):
  0005 = integer 3
    0+0 = 3
  0006 = integer 1
    0+0 = 3
    0+1 = 1
  0007 = integer 2
    0+0 = 3
    0+1 = 1
    0+2 = 2
  0008 = call 0xbfd58656ec9a8ebe, 2 // fn `foo`
=> frame 1 (1):
    1+0 = 1
    1+1 = 2
fn foo(arg, arg) (0xbfd58656ec9a8ebe):
  0000 = copy 0 // var `a`
    1+0 = 1
    1+1 = 2
    1+2 = 1
  0001 = copy 1 // var `b`
    1+0 = 1
    1+1 = 2
    1+2 = 1
    1+3 = 2
  0002 = add
    1+0 = 1
    1+1 = 2
    1+2 = 3
  0003 = clean 2
    1+0 = 3
  0004 = return
<= frame 0 (0):
    0+0 = 3
    0+1 = 3
  0009 = copy 0 // var `a`
    0+0 = 3
    0+1 = 3
    0+2 = 3
  0010 = add
    0+0 = 3
    0+1 = 6
  0011 = clean 1
    0+0 = 6
  0012 = return
    *empty*
== 6 (45.8613ms)
# full stack dump after halting
  frame #0 (+0)
    *empty*
```

We're not going to go through each instruction step-by-step like in the last
section. Instead we will only examine the parts related to call frames.

We have a `call 0xbfd58656ec9a8ebe, 2` instruction, which tells the virtual
machine to jump to the function corresponding to the type hash
`0xbfd58656ec9a8ebe`, and isolate the top two values on the stack in the next
call frame.

We can see that the first argument `a` is in the *lowest* position, and the
second argument `b` is on the *highest* position. Let's examine the effects this
function call has on the stack.

```text
    0+0 = 3
    0+1 = 1
    0+2 = 2
  0008 = call 0xbfd58656ec9a8ebe, 2 // fn `foo`
=> frame 1 (1):
    1+0 = 1
    1+1 = 2
```

Here we can see a new call frame `frame 1` being allocated, and that it contains
two items: `1` and `2`.

We can also see that the items are offset from position `1`, which is the base
of the current call frame. This is shown as the addresses `1+0` and `1+1`. The
value `3` at `0+0` is no longer visible, because it is outside of the current
call frame.

Let's have a look at what happens when we `return`:

```text
    1+0 = 1
    1+1 = 2
    1+2 = 3
  0003 = clean 2
    1+0 = 3
  0004 = return
<= frame 0 (0):
    0+0 = 3
    0+1 = 3
```

The `clean 2` instruction tells the VM to keep the value on top of the stack
(`1+2`) and remove the two items below it, leaving `3`. Then `return` restores
`frame 0`, which now has `0+0` visible *and* the return value at `0+1`.
