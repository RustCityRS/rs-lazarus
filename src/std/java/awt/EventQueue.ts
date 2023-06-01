// Copied by rs-lazarus from its std/src/java/awt/EventQueue.ts into the Old School RuneScape (rev
// 214) client (built 2023-06-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { AWTEvent } from './AWTEvent';

/**
 * How long the page may go without the browser getting a turn before the queue reports an event
 * waiting: about one display frame.
 */
const BROWSER_TURN_MS = 16;

const now = (): number => (typeof performance !== 'undefined' ? performance.now() : Date.now());

/** When the pending probe was scheduled, or -1 when none is waiting to run. */
let probeArmedAt = -1;

function armProbe(): void {
    probeArmedAt = now();
    setTimeout(() => {
        probeArmedAt = -1;
    }, 0);
}

/** What peekEvent returns while the browser is owed a turn. Its contents are never looked at. */
const BROWSER_EVENTS_PENDING = new AWTEvent(null, 0);

// java.awt.EventQueue
//
// The browser is the event dispatch thread here: input and painting reach the page as browser
// tasks, and they only run once the client's fibers stop to wait for something. A client that
// never stops (647 on "CPU usage: Maximum" skips its per-frame sleep) would hold the page forever,
// because fibers share the one JS thread and nothing preempts them.
//
// The clients already make room for the event thread: 647's Signlink.flushEvents sleeps while
// peekEvent() returns an event, once per frame. So peekEvent reports one whenever the browser has
// had no turn for about a frame. That is tracked with a zero-delay timer: while it has not fired,
// no browser task has run since it was set.
export class EventQueue {
    // java.awt.EventQueue.peekEvent()Ljava/awt/AWTEvent;
    peekEvent(): AWTEvent | null {
        if (probeArmedAt < 0) {
            armProbe();
            return null;
        }
        return now() - probeArmedAt >= BROWSER_TURN_MS ? BROWSER_EVENTS_PENDING : null;
    }

    // java.awt.EventQueue.postEvent(Ljava/awt/AWTEvent;)V
    postEvent(_event: AWTEvent | null): void {
    }
}
