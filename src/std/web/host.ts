// Copied by rs-lazarus from its std/src/web/host.ts into the Old School RuneScape (rev 191) client
// (built 2020-07-21), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ObjectOps } from '../jvm';
import { Applet } from '../java/applet/Applet';
import { Socket } from '../java/net/Socket';
import { startDiskWorker } from './disk-link';
import { flushWorkerFiles, initOpfs, useDiskWorker } from './opfs-fs';
import { PageMessage, connectPage, deliverFromPage, type FromPage, type PageInit } from './page-link';
import { PcmContext, pcmWorkletSupported } from './pcm-context';
import { attachPcmPort, enablePcmOut } from './pcm-out';
import { CanvasScaler } from './scaler';
import { HOLD_ALL_BYTES, flushDirtySync, initVirtualFs, loadAllPages } from './virtual-fs';
import { startWorkerDisplay } from './worker-display';
import { trackCanvasCursor } from './canvas-cursor';
import { exposeRenderWorkerStatus } from '../gpu/worker/status';
import { onFirstCanvasPresent } from './awt-host';
import { installPerfOverlay } from './perf-overlay';
import { SplashOverlay, type SplashOptions } from './splash';

export interface AppletBootConfig {
    canvasId?: string;
    codeBase?: string;
    wsUrl?: string;
    storageNamespace?: string;
    maxCacheBytes?: number;
    /** Optional async preloader (e.g. WASM decoders) awaited in parallel with storage hydration. */
    preload?: () => void | Promise<unknown>;
    beforeInit?: (host: string) => void | Promise<void>;
    /** Optional hook invoked right after `beforeInit` (e.g. starting old-rev Signlink audio). */
    onBoot?: () => void;
    /** Disable the built-in viewport auto-scaler by setting this to `false`. */
    enableScaler?: boolean;
}

/** Where the page is (its `location`, or what the page told a worker). */
interface PagePlace {
    search: string;
    origin: string;
    pathname: string;
    protocol: string;
    host: string;
}

/** Whether this code runs in a dedicated worker (a client hosted by `page-host.ts`). */
export function inWorker(): boolean {
    return (
        typeof document === 'undefined' &&
        typeof (globalThis as { WorkerGlobalScope?: unknown }).WorkerGlobalScope !== 'undefined'
    );
}

/**
 * Mounts and boots a decompiled RS2 `Applet` subclass onto an HTML5 `<canvas>`.
 * Hydrates storage, awaits any client-specific preloaders, and starts the applet lifecycle.
 *
 * On the page's main thread it uses the page's `<canvas>`, and keeps files in OPFS through a disk
 * worker (or in memory over IndexedDB). In a dedicated worker (started by `startPageHost`) it waits
 * for the page to hand over its canvases, then keeps files in OPFS with synchronous access; the
 * client code is the same either way.
 */
export async function bootApplet<T extends Applet>(
    applet: T,
    initCtor: (instance: T) => void | Promise<void>,
    config: AppletBootConfig = {},
): Promise<T> {
    if (inWorker()) return bootInWorker(applet, initCtor, config);

    installPerfOverlay();
    const canvasId = config.canvasId ?? 'canvas';
    const canvas = document.getElementById(canvasId);
    if (!(canvas instanceof HTMLCanvasElement)) {
        throw new Error(`Missing <canvas id="${canvasId}"> element`);
    }
    trackCanvasCursor(canvas);
    exposeRenderWorkerStatus(canvas);
    if (config.enableScaler !== false && typeof window !== 'undefined' && typeof document !== 'undefined') {
        new CanvasScaler(canvas);
    }
    // `SourceDataLine`s play through the PCM worklet, on the audio thread (where the page can run it),
    // set up when the first one opens
    if (pcmWorkletSupported()) {
        enablePcmOut(() => new PcmContext((port) => attachPcmPort(port)).start());
    }
    const namespace = config.storageNamespace ?? 'default';
    const splashOverlay = new SplashOverlay();
    return runApplet(
        applet,
        initCtor,
        config,
        canvas,
        location,
        async () => {
            // Files in OPFS, held by the disk worker (copied once from this namespace's IndexedDB
            // store). Without it (a page that is not cross-origin isolated), in IndexedDB with every
            // page held in memory, as the client's reads are synchronous.
            const disk = await startDiskWorker(namespace, `lazarus-fs-${namespace}`);
            if (disk !== null) {
                useDiskWorker(disk.link, disk.files);
                return;
            }
            await initVirtualFs(namespace, HOLD_ALL_BYTES);
            await loadAllPages();
        },
        {
            show: (options) => splashOverlay.show(canvas.parentElement ?? document.body, options),
            hide: () => splashOverlay.hide(),
        },
    );
}

async function bootInWorker<T extends Applet>(
    applet: T,
    initCtor: (instance: T) => void | Promise<void>,
    config: AppletBootConfig,
): Promise<T> {
    const scope = globalThis as unknown as {
        postMessage(m: unknown, t?: Transferable[]): void;
        addEventListener(type: 'message', l: (e: MessageEvent) => void): void;
        removeEventListener(type: 'message', l: (e: MessageEvent) => void): void;
    };
    const init = await new Promise<PageInit>((resolve) => {
        const first = (e: MessageEvent) => {
            if ((e.data as { t?: PageMessage })?.t !== PageMessage.Init) return;
            scope.removeEventListener('message', first);
            resolve(e.data as PageInit);
        };
        scope.addEventListener('message', first);
        scope.postMessage({ t: PageMessage.Ready });
    });
    const link = connectPage(scope, init.state);
    scope.addEventListener('message', (e: MessageEvent) => deliverFromPage(e.data as FromPage));
    link.on(PageMessage.Flush, () => {
        void flushWorkerFiles();
        void flushDirtySync();
    });
    enablePcmOut();
    link.on(PageMessage.AudioPort, (m) => attachPcmPort(m.port));

    const canvas = init.canvas as unknown as HTMLCanvasElement;
    startWorkerDisplay(init, link, config.enableScaler !== false);

    const namespace = config.storageNamespace ?? 'default';
    return runApplet(
        applet,
        initCtor,
        config,
        canvas,
        init.state,
        async () => {
            // files go to OPFS (copied once from this namespace's IndexedDB store); IndexedDB otherwise
            if (!(await initOpfs(namespace, `lazarus-fs-${namespace}`))) {
                const maxCacheBytes = config.maxCacheBytes ?? HOLD_ALL_BYTES;
                await initVirtualFs(namespace, maxCacheBytes);
                if (maxCacheBytes >= HOLD_ALL_BYTES) await loadAllPages();
            }
        },
        {
            show: (options) =>
                link.post({
                    t: PageMessage.Splash,
                    url: options.url,
                    center: options.center,
                    bgColor: options.bgColor,
                }),
            hide: () => link.post({ t: PageMessage.Splash, url: null }),
        },
    );
}

interface SplashSink {
    show(options: SplashOptions): void;
    hide(): void;
}

async function runApplet<T extends Applet>(
    applet: T,
    initCtor: (instance: T) => void | Promise<void>,
    config: AppletBootConfig,
    canvas: HTMLCanvasElement,
    place: PagePlace,
    initStorage: () => Promise<void>,
    splash: SplashSink,
): Promise<T> {
    const search = new URLSearchParams(place.search);
    // The applet's parameters, as the desktop client gets them: the `param=` lines of the server's
    // jav_config.ws, next to the page. The page's query string can override any of them. There are
    // no defaults: a parameter neither sets is missing, and `getParameter` returns null for it, as
    // in Java. Without jav_config.ws the client does not start.
    const configUrl = new URL('jav_config.ws', `${place.origin}${place.pathname}`).href;
    const response = await fetch(configUrl);
    if (!response.ok) {
        throw new Error(`The client takes its parameters from ${configUrl}, which answered ${response.status}`);
    }
    const params: Record<string, string> = {};
    for (const line of (await response.text()).split(/\r?\n/)) {
        const m = /^param=([^=]+)=(.*)$/.exec(line);
        if (m) params[m[1]] = m[2];
    }
    for (const [k, v] of search.entries()) {
        params[k] = v;
    }

    const imageParam = params.image?.trim();
    if (imageParam) {
        try {
            const url = new URL(imageParam, `${place.origin}${place.pathname}`).href;
            splash.show({
                url,
                center: params.centerimage?.trim().toLowerCase() !== 'false',
                bgColor: params.boxbgcolor?.trim() || '#000',
            });
            onFirstCanvasPresent(() => splash.hide());
        } catch {
            // Ignore malformed splash URL.
        }
    }

    const codeBase =
        config.codeBase ??
        search.get('codebase') ??
        `${place.origin}${place.pathname.replace(/[^/]*$/, '')}`;

    if (config.wsUrl || search.get('ws')) {
        // `{port}` in the URL is replaced by the port the client connects to, so a proxy can
        // tell its sockets apart (e.g. a 647 lobby on 41001 from the world on 40001).
        const target = config.wsUrl ?? search.get('ws')!;
        Socket.urlResolver = (_host, port) => target.replace('{port}', String(port));
    } else {
        const wsProto = place.protocol === 'https:' ? 'wss:' : 'ws:';
        const defaultWs = `${wsProto}//${place.host}/`;
        // The lobby (lobbyid, or a numbered 1000..1999 lobby parameter in 669+, on port 40000 + id
        // or its alternate 10000 above) is at the world's /lobby.
        const lobbyIds = new Set<number>();
        if (Number(params.lobbyid) > 0) lobbyIds.add(Number(params.lobbyid));
        for (const [k, v] of Object.entries(params)) {
            if (/^\d+$/.test(k) && /^\d+$/.test(v)) {
                const n = Number(v);
                if (n >= 1000 && n < 2000) lobbyIds.add(n);
            }
        }
        Socket.urlResolver = (_host, port) =>
            lobbyIds.has(port - 40000) || lobbyIds.has(port - 50000) ? defaultWs + 'lobby' : defaultWs;
    }

    try {
        // Hydrate persistent storage & any client-specific preloaders before applet boot
        await Promise.all([initStorage(), config.preload?.()]);

        const mainFiber = ObjectOps.allocFiber();
        ObjectOps.setFiber(mainFiber);
        if (config.beforeInit) {
            const host = (() => {
                try {
                    return new URL(codeBase).hostname || '127.0.0.1';
                } catch {
                    return '127.0.0.1';
                }
            })();
            await config.beforeInit(host);
        }

        config.onBoot?.();

        ObjectOps.setFiber(mainFiber);
        await initCtor(applet);
        applet.configureHost(canvas, params, codeBase);
        // Scripts on the client's page (a game server's session replay, say) reach the running
        // applet here, as a page's scripts could reach an applet through its <applet> element.
        (globalThis as { lazarusApplet?: Applet }).lazarusApplet = applet;
        ObjectOps.setFiber(mainFiber);
        await applet.init();
        ObjectOps.setFiber(mainFiber);
        await applet.start();
        return applet;
    } catch (err) {
        onFirstCanvasPresent(null);
        splash.hide();
        throw err;
    }
}
