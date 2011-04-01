// The lock of an object the client synchronizes on, for the WasmGC build's monitors
// ($monitor.ts). Not std: a support file, compiled at src/$wasm/$Lockable.ts. The front end makes
// this the superclass of each client class hierarchy whose objects the client locks (in place of
// java.lang.Object above its topmost client class), so every such object carries these fields at
// the same place and $monitor.ts reaches them with one cast. Nothing else sees the change.

import type { int } from '../std/jvm';

export class Lockable {
    /** The fiber holding the monitor, 0 when free. */
    lockOwner: int = 0;
    /** How many times the owner entered it. */
    lockCount: int = 0;
    /** Threads waiting in monitor_block for it to be released. */
    lockWaiters: int = 0;
}
