// Copied by rs-lazarus from its std/src/web/perf-overlay.ts into the Old School RuneScape (rev 198)
// client (built 2021-07-14), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// A performance overlay for the browser clients, the TypeScript and the WasmGC builds alike.
// Off by default: `?stats` in the page URL or F9 shows it (F9 again hides it; the choice is kept
// in localStorage).
//
// "cpu" is sampled (see startProfiler): the client's JS and wasm time, the number to compare
// builds by. The game loop is also timed on the thread that draws: from waking out of `Thread.sleep` to its
// next sleep is one loop iteration (the work of a frame), so "loop fps" counts iterations a
// second and "frame" is their busy time. Presents count images drawn to the page canvas (a frame
// can draw several). Memory comes from Chrome: `performance.memory` (the JS heap, which holds
// WasmGC objects too) and, on a cross-origin isolated page, `measureUserAgentSpecificMemory`
// (everything, linear memories included).

import { ObjectOps } from '../jvm';

const STORAGE_KEY = 'lazarus.stats';
const WINDOW_MS = 1000;
const LONG_TASK_WINDOW_MS = 10_000;

let enabled = false;
let el: HTMLDivElement | null = null;
let timer: ReturnType<typeof setInterval> | null = null;

/** The fiber that last drew to the page canvas: the game loop's thread. */
let drawFiber = 0;
/** When each fiber last woke from `Thread.sleep`. */
const wokeAt = new Map<number, number>();
/** Ends and busy times of the drawing fiber's loop iterations, oldest first. */
const frameEnds: number[] = [];
const frameBusy: number[] = [];
const presents: number[] = [];
const rafs: number[] = [];
const longTasks: Array<[number, number]> = [];
let uaMemory: { bytes: number; at: number } | null = null;
let uaMeasuring = false;

const presentFibers = new Map<number, number>();
const sleepFibers = new Map<number, number>();
(globalThis as { lazarusPerfDebug?: unknown }).lazarusPerfDebug = () => ({
    drawFiber,
    presentFibers: [...presentFibers],
    sleepFibers: [...sleepFibers],
    lastBusy: frameBusy.slice(-12).map((x) => +x.toFixed(2)),
});

/** Called by `Thread.sleep` before it waits. */
export function perfSleepStart(fiber: number): void {
    if (enabled) sleepFibers.set(fiber, (sleepFibers.get(fiber) ?? 0) + 1);
    if (!enabled || fiber !== drawFiber) return;
    const woke = wokeAt.get(fiber);
    if (woke === undefined) return;
    const now = performance.now();
    frameEnds.push(now);
    frameBusy.push(now - woke);
}

/** Called by `Thread.sleep` when its thread resumes. */
export function perfSleepEnd(fiber: number): void {
    if (!enabled) return;
    wokeAt.set(fiber, performance.now());
}

/** Called whenever an image reaches the page canvas. */
export function perfPresented(): void {
    if (!enabled) return;
    presents.push(performance.now());
    drawFiber = ObjectOps.fiber();
    presentFibers.set(drawFiber, (presentFibers.get(drawFiber) ?? 0) + 1);
}

function trim(times: number[], from: number, also?: number[]): void {
    let n = 0;
    while (n < times.length && times[n] < from) n++;
    if (n > 0) {
        times.splice(0, n);
        also?.splice(0, n);
    }
}

function mb(bytes: number): string {
    return (bytes / 1048576).toFixed(1) + ' MB';
}

// Sampled CPU: the JS Self-Profiling API (Chrome; the page needs `Document-Policy: js-profiling`).
// The share of samples that land in JS or wasm is the CPU the client takes, whatever thread of
// the game it runs on; one profiler runs at a time, restarted every 2 s.
interface SelfProfiler {
    stop(): Promise<{ samples: Array<{ timestamp: number; stackId?: number }> }>;
}
let profiler: SelfProfiler | null = null;
let profilerStarted = 0;
let profilerNote = '';
let cpu: { share: number; samples: number } | null = null;
let rolling = false;

function startProfiler(): void {
    const P = (globalThis as { Profiler?: new (o: { sampleInterval: number; maxBufferSize: number }) => SelfProfiler }).Profiler;
    if (typeof P !== 'function') {
        profilerNote = 'cpu   n/a (no JS Self-Profiling API)';
        return;
    }
    try {
        profiler = new P({ sampleInterval: 5, maxBufferSize: 100_000 });
        profilerStarted = performance.now();
    } catch {
        profiler = null;
        profilerNote = 'cpu   n/a (page needs Document-Policy: js-profiling)';
    }
}

function rollProfiler(now: number): void {
    if (!profiler || rolling || now - profilerStarted < 2000) return;
    rolling = true;
    const p = profiler;
    profiler = null;
    p.stop()
        .then((trace) => {
            const n = trace.samples.length;
            if (n > 0) cpu = { share: trace.samples.filter((x) => x.stackId !== undefined).length / n, samples: n };
        })
        .catch(() => {})
        .finally(() => {
            rolling = false;
            if (enabled) startProfiler();
        });
}

function percentile(sorted: number[], p: number): number {
    if (sorted.length === 0) return 0;
    return sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))];
}

function render(): void {
    if (!el) return;
    const now = performance.now();
    trim(frameEnds, now - WINDOW_MS, frameBusy);
    trim(presents, now - WINDOW_MS);
    trim(rafs, now - WINDOW_MS);
    while (longTasks.length > 0 && longTasks[0][0] < now - LONG_TASK_WINDOW_MS) longTasks.shift();

    const build = (globalThis as { lazarusBuild?: string }).lazarusBuild ?? 'TypeScript';
    const busy = [...frameBusy].sort((a, b) => a - b);
    const total = frameBusy.reduce((s, x) => s + x, 0);
    const avg = busy.length ? total / busy.length : 0;
    rollProfiler(now);
    const loops = frameEnds.length;
    const lines = [
        `${build}`,
        cpu
            ? `cpu  ${(cpu.share * 100).toFixed(1).padStart(5)}%  ${(cpu.share * 1000).toFixed(0).padStart(4)} ms/s  ${loops ? ((cpu.share * 1000) / loops).toFixed(2) : '-'} ms/loop`
            : profilerNote || 'cpu   sampling...',
        `loop  ${String(loops).padStart(3)}/s  wall ${((total / WINDOW_MS) * 100).toFixed(0).padStart(3)}%  (wake to sleep, waits included)`,
        `wall  avg ${avg.toFixed(2).padStart(6)} ms  p95 ${percentile(busy, 0.95).toFixed(2).padStart(6)}  max ${(busy.at(-1) ?? 0).toFixed(2).padStart(6)}`,
        `presents ${String(presents.length).padStart(3)}/s   raf ${String(rafs.length).padStart(3)}/s`,
    ];
    const memory = (performance as { memory?: { usedJSHeapSize: number; totalJSHeapSize: number } }).memory;
    if (memory) lines.push(`heap  ${mb(memory.usedJSHeapSize)} / ${mb(memory.totalJSHeapSize)}`);
    if (uaMemory) lines.push(`page  ${mb(uaMemory.bytes)} (${((now - uaMemory.at) / 1000).toFixed(0)}s ago)`);
    const longMs = longTasks.reduce((s, [, d]) => s + d, 0);
    lines.push(`long tasks ${longTasks.length} in 10s (${longMs.toFixed(0)} ms)`);
    el.textContent = lines.join('\n');
    measureUaMemory(now);
}

function measureUaMemory(now: number): void {
    const measure = (performance as { measureUserAgentSpecificMemory?: () => Promise<{ bytes: number }> }).measureUserAgentSpecificMemory;
    if (!measure || !globalThis.crossOriginIsolated || uaMeasuring) return;
    if (uaMemory && now - uaMemory.at < 10_000) return;
    uaMeasuring = true;
    measure
        .call(performance)
        .then((r) => {
            uaMemory = { bytes: r.bytes, at: performance.now() };
        })
        .catch(() => {})
        .finally(() => {
            uaMeasuring = false;
        });
}

function rafLoop(): void {
    if (!enabled) return;
    rafs.push(performance.now());
    requestAnimationFrame(rafLoop);
}

let longTaskObserver: PerformanceObserver | null = null;

function show(): void {
    if (enabled || typeof document === 'undefined') return;
    enabled = true;
    el = document.createElement('div');
    el.setAttribute('aria-hidden', 'true');
    Object.assign(el.style, {
        position: 'fixed',
        top: '4px',
        left: '4px',
        zIndex: '2147483647',
        padding: '4px 6px',
        background: 'rgba(0, 0, 0, 0.65)',
        color: '#e8e8e8',
        font: '12px/1.35 ui-monospace, Consolas, monospace',
        whiteSpace: 'pre',
        pointerEvents: 'none',
        borderRadius: '3px',
    } satisfies Partial<CSSStyleDeclaration>);
    document.body.appendChild(el);
    timer = setInterval(render, 500);
    startProfiler();
    requestAnimationFrame(rafLoop);
    try {
        longTaskObserver = new PerformanceObserver((list) => {
            for (const e of list.getEntries()) longTasks.push([e.startTime, e.duration]);
        });
        longTaskObserver.observe({ type: 'longtask', buffered: false });
    } catch {
        longTaskObserver = null;
    }
    render();
}

function hide(): void {
    if (!enabled) return;
    enabled = false;
    if (timer !== null) clearInterval(timer);
    timer = null;
    longTaskObserver?.disconnect();
    longTaskObserver = null;
    void profiler?.stop().catch(() => {});
    profiler = null;
    cpu = null;
    el?.remove();
    el = null;
    frameEnds.length = frameBusy.length = presents.length = rafs.length = longTasks.length = 0;
    wokeAt.clear();
}

/** Installs the overlay's toggle on the page (main thread only). */
export function installPerfOverlay(): void {
    if (typeof window === 'undefined' || typeof document === 'undefined') return;
    let wanted: boolean;
    try {
        wanted = new URLSearchParams(location.search).has('stats') || localStorage.getItem(STORAGE_KEY) === '1';
    } catch {
        wanted = false;
    }
    if (wanted) show();
    window.addEventListener(
        'keydown',
        (e) => {
            if (e.key !== 'F9' || e.repeat) return;
            if (enabled) hide();
            else show();
            try {
                localStorage.setItem(STORAGE_KEY, enabled ? '1' : '0');
            } catch {
                // storage may be unavailable
            }
        },
        true,
    );
}
