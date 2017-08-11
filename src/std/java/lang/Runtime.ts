// Copied by rs-lazarus from its std/src/java/lang/Runtime.ts into the Old School RuneScape (rev
// 153) client (built 2017-08-11), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { IOException } from '../io/IOException';
import type { Process } from './Process';
import { Class } from './Class';
import { Integer } from './Integer';
import { Long } from './Long';
import { SoftReference } from './ref/SoftReference';

interface PerformanceMemoryInfo {
    readonly jsHeapSizeLimit?: number;
    readonly totalJSHeapSize?: number;
    readonly usedJSHeapSize?: number;
}

interface HeapMetrics {
    readonly used: number;
    readonly total: number;
    readonly max: number;
}

const DEFAULT_FALLBACK_USED_BYTES = 8 * 1024 * 1024; // 8 MiB (< 16 MiB so 530+ boot skips the 5s GC stall)
const DEFAULT_FALLBACK_TOTAL_BYTES = 64 * 1024 * 1024;
const DEFAULT_FALLBACK_MAX_BYTES = 256 * 1024 * 1024;

/**
 * The JS heap in use when the runtime loaded: mostly the runtime's and the client's code, which a
 * JVM keeps outside the Java heap. Left out of used and total memory, so the client sees about
 * what its own objects take: 530+ wait up to 5 s at startup while more than 16 MiB is in use,
 * which a WasmGC build (its module's objects on the JS heap) would otherwise always do.
 */
const LOAD_BASELINE = readJsHeap()?.used ?? 0;

/** How long a heap reading is reused: performance.memory takes a millisecond or more to read. */
const HEAP_READING_MS = 100;
let lastReading: HeapMetrics | null = null;
let lastReadingAt = 0;

function readHeapMetrics(): HeapMetrics {
    const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
    if (lastReading !== null && now - lastReadingAt < HEAP_READING_MS) {
        return lastReading;
    }
    const heap = readJsHeap();
    if (heap === null) {
        lastReading = {
            used: DEFAULT_FALLBACK_USED_BYTES,
            total: DEFAULT_FALLBACK_TOTAL_BYTES,
            max: DEFAULT_FALLBACK_MAX_BYTES,
        };
    } else {
        const base = Math.min(LOAD_BASELINE, heap.used);
        lastReading = { used: heap.used - base, total: heap.total - base, max: heap.max };
    }
    lastReadingAt = now;
    return lastReading;
}

/** The JS heap as the browser (or Node) reports it, or null when it does not. */
function readJsHeap(): HeapMetrics | null {
    if (typeof performance !== 'undefined') {
        const mem = (performance as unknown as { memory?: PerformanceMemoryInfo }).memory;
        if (mem && typeof mem.usedJSHeapSize === 'number' && mem.usedJSHeapSize > 0) {
            const used = Math.floor(mem.usedJSHeapSize);
            const total =
                typeof mem.totalJSHeapSize === 'number' && mem.totalJSHeapSize >= used
                    ? Math.floor(mem.totalJSHeapSize)
                    : used + 16 * 1024 * 1024;
            const max =
                typeof mem.jsHeapSizeLimit === 'number' && mem.jsHeapSizeLimit >= total
                    ? Math.floor(mem.jsHeapSizeLimit)
                    : Math.max(total, DEFAULT_FALLBACK_MAX_BYTES);
            return { used, total, max };
        }
    }
    const proc = (
        globalThis as unknown as {
            process?: { memoryUsage?: () => { heapUsed?: number; heapTotal?: number } };
        }
    ).process;
    if (proc && typeof proc.memoryUsage === 'function') {
        try {
            const mu = proc.memoryUsage();
            if (typeof mu.heapUsed === 'number' && mu.heapUsed > 0) {
                const used = Math.floor(mu.heapUsed);
                const total =
                    typeof mu.heapTotal === 'number' && mu.heapTotal >= used
                        ? Math.floor(mu.heapTotal)
                        : used + 16 * 1024 * 1024;
                const max = Math.max(total, 512 * 1024 * 1024);
                return { used, total, max };
            }
        } catch {
            // Fall through to defaults
        }
    }
    return null;
}

// java.lang.Runtime
export class Runtime {
    // java.lang.Runtime.currentRuntime:Ljava/lang/Runtime;
    private static readonly instance = new Runtime();

    // java.lang.Runtime.getRuntime()Ljava/lang/Runtime;
    static getRuntime(): Runtime {
        return Runtime.instance;
    }

    // java.lang.Runtime.maxMemory()J
    maxMemory(): bigint {
        return BigInt(readHeapMetrics().max);
    }

    // java.lang.Runtime.totalMemory()J
    totalMemory(): bigint {
        return BigInt(readHeapMetrics().total);
    }

    // java.lang.Runtime.freeMemory()J
    freeMemory(): bigint {
        const m = readHeapMetrics();
        return BigInt(Math.max(0, m.total - m.used));
    }

    // java.lang.Runtime.availableProcessors()I
    availableProcessors(): number {
        if (typeof navigator !== 'undefined' && typeof navigator.hardwareConcurrency === 'number') {
            return Math.max(1, navigator.hardwareConcurrency | 0);
        }
        return 4;
    }

    // java.lang.Runtime.gc()V
    gc(): void {
        SoftReference.trimPinned(0.5);
    }

    // java.lang.Runtime.exec(Ljava/lang/String;)Ljava/lang/Process;
    exec(_command: string | null): Process {
        throw new IOException('The browser cannot launch processes');
    }
}

// Reflection returns primitives boxed. The 647 client reads the core count this way, and without
// the box its checkCast fails: it then assumes one core and sleeps 5 ms after every frame.
Class.registerMethodHook('java.lang.Runtime', 'availableProcessors', (target) => {
    const rt = target instanceof Runtime ? target : Runtime.getRuntime();
    return new Integer(rt.availableProcessors());
});
Class.registerMethodHook('java.lang.Runtime', 'maxMemory', (target) => {
    const rt = target instanceof Runtime ? target : Runtime.getRuntime();
    return new Long(rt.maxMemory());
});
Class.registerMethodHook('java.lang.Runtime', 'totalMemory', (target) => {
    const rt = target instanceof Runtime ? target : Runtime.getRuntime();
    return new Long(rt.totalMemory());
});
Class.registerMethodHook('java.lang.Runtime', 'freeMemory', (target) => {
    const rt = target instanceof Runtime ? target : Runtime.getRuntime();
    return new Long(rt.freeMemory());
});
