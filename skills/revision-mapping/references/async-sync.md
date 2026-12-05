# Auditing `sync` and `maybe_async`

lazarus makes a method `async` only if it can block: sleep, join, wait, stream/network I/O, media
loading, or a call to such a method. One blocking leaf can make thousands of callers async, and a
virtual call awaits if any override is async. The draw path then pays an await per call. A
`sync` row emits a method as plain synchronous code. Inside it, sleep/join/async calls do not
wait, and `Object.wait` throws instead of blocking. Use it where the wait cannot matter in the
browser, and say why in the comment. lazarus warns and keeps the method async if the method uses
the result of a blocking call.

A `maybe_async` row is for a hot static or independent instance method with both immediate and blocking paths, such as a
recursive interface traversal or an opcode dispatcher. Use the same class, member and descriptor
columns as a `sync` row, with the name cell empty. An immediate call returns directly. If the
selected path blocks, the caller waits for the result and exceptions resume in the original Java
handler. The two annotations are mutually exclusive.

## Measure

```sh
python check.py REV MAPPING --async-report async-REV.txt
python seedblame.py async-REV.txt 25
```

The report lists the async count, the seed methods and their blocking kinds, how big the set
would be without each kind, and every async method with its first reason (`seed`, or the async
method it calls). `seedblame.py` follows those chains to their seeds and counts, giving the
seeds worth looking at. Blame shifts to the next seed when you remove one, because many methods
are async for several reasons. Remeasure after each change.

## Audit blocking seeds for `sync`

Open it with `show.py REV method ...` and ask: what does it wait for, and could that wait ever be
needed in the browser? Patterns that qualify (precedents from earlier revisions):

| Pattern | Example | Why sync is safe |
|---|---|---|
| closing a buffered stream joins its worker thread | 742 `ot.d` BufferedOutputWriter.close, `of.b` BufferedInputReader.close; 647 `Js5NetQueue.recordCRCFailure` | the close can finish in the background |
| model skin/draw lock waits while another render thread draws | 647 `ModelLitImpl.lockForSkin`/`drawModel`, `SseModel.lockForSkin`; 742 `yl.g`/`yl.gy`, `h.g`/`h.bj` | waits only with more than one render thread (gated on the thread count field); drawing has no await, so no other fiber can hold the lock |
| render worker wait | 647 `World3D.waitForRenderWorkers` | workers exist only after a developer command (render cores default 1) |

Seeds that must stay async:
- frame-pacing `Thread.sleep` (the main loop must yield);
- image decoding (`MediaTracker.waitForAll`: really async in the browser);
- audio device setup;
- socket connects;
- file and cache reads the caller uses the result of;
- a close or shutdown that **spins** (sleeps in a loop) until another thread changes a flag before
  it joins. OSRS 1 `ClientStream.close` waits `while (writer.status == 0) sleep(1)` for the
  signlink thread to start the writer. Under `sync` the sleep does not wait and no other thread
  runs, so the loop never ends. The join-only closes above are safe; read the whole method.

## Audit hot methods for `maybe_async`

Start from the report's `all async methods with reasons` section. The seed ranking measures how
many methods inherit a wait. Use the target's call sites to find methods invoked for each widget,
script opcode or draw. Review any carried `maybe_async` rows and look for additional candidates.
For example, 742's CS2 dispatcher `afv.i` returns directly for `ADD` and waits for the handler
for `DETAIL_ANTIALIASING`. Its recursive interface traversal `client.jk` is another candidate.
OSRS 1's interpreter `ScriptRunner.run` (`bv.r`) is one: the client drains its hook queues through
it every game tick, and only `if_close`, the command path and the error report can suspend. Its
interface-close traversals (`runHooks`, `runInterfaceHooks`) run only when an interface closes, so
they need no row.

Inspect the bytecode with `show.py REV method CLASS MEMBER 'DESC'` and follow the callers with
`show.py REV callers CLASS MEMBER 'DESC'`. For a candidate, identify the common branch that
returns without waiting and a reachable branch that must wait before continuing. Check recursive
calls and enclosing loops as well. An unconditional async wrapper in the common path still
creates a Promise. For an instance method, verify that it has no overrides and does not
implement or override an interface, superclass or JDK method. A subclass may inherit the
implementation unchanged. Constructors and class initializers are ineligible. A method that
already runs synchronously needs no row.

## Verify the rows

1. In the draft, use the target's class, member and descriptor, leave the name empty, and document
   the reason. For `sync`, explain why skipping the wait is safe. For `maybe_async`, name the
   immediate path and the operation that can suspend.
2. Re-run `check.py ... --async-report`. Require a successful decompile and zero TypeScript
   errors. A `sync row X: no such method` warning can indicate a dead copy that Lazarus dropped.
   `sync X does not wait for async Y` is informational. Compare the async count for `sync` changes.
   Several seeds can make the same caller async, as when a connection joins both its reader and
   writer threads.
3. For each `maybe_async` row, inspect the generated method in the check output. Its wrapper
   calls `runWithSuspension` on a private `$steps` generator. Trace the immediate path to a
   direct return and the blocking path to `yield* suspendOn(...)` before execution continues.
   The method can still appear in the async report because the blocking path remains reachable.

The decompiler side is in `crates/lazarus-ts/src/lib.rs` (`compute_async_methods_from_ir`,
`write_async_report`).
