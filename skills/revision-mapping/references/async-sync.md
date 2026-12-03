# `sync` rows: fewer awaits in draw calls

lazarus makes a method `async` only if it can block: sleep, join, wait, stream/network I/O, media
loading, or a call to such a method. One blocking leaf can make thousands of callers async, and a
virtual call awaits if any override is async. The draw path then pays an await per call. A
`sync` row emits a method as plain synchronous code. Inside it, sleep/join/async calls do not
wait, and `Object.wait` throws instead of blocking. Use it where the wait cannot matter in the
browser, and say why in the comment. lazarus warns and keeps the method async if the method uses
the result of a blocking call.

A `maybe_async` row is for a hot static method with both immediate and blocking paths, such as a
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

## Classify each big seed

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
- file and cache reads the caller uses the result of.

## Test, then commit the rows

1. Copy the mapping and add candidate rows: `sync <class> <member> <desc>` with an empty name and
   a reason comment.
2. Run `check.py ... --async-report`. Read the warnings: `sync row X: no such method` means the
   method is gone (often a dead copy lazarus dropped), and `sync X does not wait for async Y` is
   informational. Compare the async count.
3. Keep only rows with a reason that holds. Expect overlap: many methods are async for several
   seeds at once (e.g. a connection close joins both its reader and writer thread, so both close()
   rows are needed before the count drops). Example: six rows took one revision from 1,710 to 694.

The decompiler side is in `crates/lazarus-ts/src/lib.rs` (`compute_async_methods_from_ir`,
`write_async_report`).
