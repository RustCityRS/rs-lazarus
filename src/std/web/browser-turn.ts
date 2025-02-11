// Copied by rs-lazarus from its std/src/web/browser-turn.ts into the Old School RuneScape (rev 229)
// client (built 2025-02-11), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

let channel: MessageChannel | undefined;
let pending: Array<() => void> = [];

/** Deliver callbacks after the current task's promise continuations have finished. */
function deliver(): void {
    // Node and Bun can exit while the port is idle.
    (channel?.port1 as { unref?: () => void } | undefined)?.unref?.();
    const callbacks = pending;
    pending = [];
    for (const callback of callbacks) {
        try {
            callback();
        } catch (error) {
            // One failing callback must still let the others observe this browser turn.
            queueMicrotask(() => {
                throw error;
            });
        }
    }
}

/** The Java scheduler and render FIFO can observe the same turn with one posted message. */
export function onNextBrowserTurn(callback: () => void): void {
    pending.push(callback);
    if (pending.length > 1) {
        return;
    }
    if (typeof MessageChannel === 'undefined') {
        setTimeout(deliver, 0);
        return;
    }
    if (channel === undefined) {
        channel = new MessageChannel();
        channel.port1.onmessage = deliver;
    }
    (channel.port1 as { ref?: () => void }).ref?.();
    channel.port2.postMessage(0);
}
