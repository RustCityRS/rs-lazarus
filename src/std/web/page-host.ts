// Copied by rs-lazarus from its std/src/web/page-host.ts into the Old School RuneScape (rev 196)
// client (built 2021-05-28), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The page side of a client that runs in a dedicated worker. The page keeps what only it has
// (layout, input, the cursor, fullscreen, the window title, links, audio output) and hands the
// worker its canvases as OffscreenCanvases: the client's own (2D), a WebGPU surface laid over it
// for GL rendering, and a surface the 2D canvas is upscaled into on the GPU. The worker side is
// `bootApplet` in `host.ts`; `page-link.ts` lists the messages between them.

import { type FromPage, PageMessage, type PageInit, type PageState, showClientBootError, type ToPage } from './page-link';
import { Cursor } from '../java/awt/Cursor';
import { setSuppressFocusLostUntil } from './awt-host';
import { applyCanvasCursor, cursorImageUrl, refreshCanvasCursor, trackCanvasCursor } from './canvas-cursor';
import { exposeRenderWorkerStatus } from '../gpu/worker/status';
import { PageAudio } from './page-audio';
import { attachPageInput } from './page-input';
import { deviceBackingSize, fitCanvasCss, snapToDevicePixels } from './scaler';
import { SplashOverlay } from './splash';

export interface PageHostConfig {
    /** id of the page's `<canvas>` (default `canvas`) */
    canvasId?: string;
    /** the client's worker script (the bundled `boot.ts`) */
    worker: string | URL;
}

/** Whether this browser can run a client in a worker (OffscreenCanvas and module workers). */
export function workerHostSupported(): boolean {
    return (
        typeof Worker !== 'undefined' &&
        typeof OffscreenCanvas !== 'undefined' &&
        typeof HTMLCanvasElement.prototype.transferControlToOffscreen === 'function'
    );
}

/** WebKit grants a worker more OPFS file capacity on the page's main thread. The page
 * must be free to service that request while the game waits for its synchronous file I/O. */
export function startWebKitClientWorker(scriptUrl: string): boolean {
    if (typeof document === 'undefined' || !globalThis.crossOriginIsolated ||
        typeof SharedArrayBuffer === 'undefined' || !workerHostSupported() ||
        typeof WebAssembly === 'undefined' || !('Suspending' in WebAssembly) ||
        !('promising' in WebAssembly) || !('JSTag' in WebAssembly)) return false;
    const ua = navigator.userAgent;
    if (!ua.includes('AppleWebKit/') || /(?:Chrome|Chromium)\//.test(ua)) return false;
    // A page that imports the client itself owns its host. The standalone page loads this module directly.
    if (!Array.from(document.scripts).some((script) => script.type === 'module' && script.src === scriptUrl)) return false;
    startPageHost({ worker: scriptUrl });
    return true;
}

function overlay(zIndex: number): HTMLCanvasElement {
    const c = document.createElement('canvas');
    c.setAttribute('aria-hidden', 'true');
    c.style.cssText = `position:absolute;inset:0;width:100%;height:100%;display:none;pointer-events:none;image-rendering:pixelated;z-index:${zIndex}`;
    return c;
}

export function startPageHost(config: PageHostConfig): Worker {
    const canvasId = config.canvasId ?? 'canvas';
    const canvas = document.getElementById(canvasId);
    if (!(canvas instanceof HTMLCanvasElement)) {
        throw new Error(`Missing <canvas id="${canvasId}"> element`);
    }
    trackCanvasCursor(canvas);
    exposeRenderWorkerStatus(canvas);

    // The canvas and the two surfaces over it share a box, so the surfaces need no layout of their own.
    const wrap = document.createElement('div');
    wrap.style.cssText = 'position:relative;display:inline-block;line-height:0;background:#000;';
    const scalerSurface = overlay(1);
    const glSurface = overlay(2);
    canvas.parentElement!.insertBefore(wrap, canvas);
    wrap.append(canvas, scalerSurface, glSurface);
    const splash = new SplashOverlay();

    // A transferred canvas no longer reports its size here; the worker tells it.
    const size = { width: canvas.width, height: canvas.height };

    const readState = (): PageState => {
        const backing = deviceBackingSize(canvas);
        return {
            href: location.href,
            origin: location.origin,
            search: location.search,
            protocol: location.protocol,
            host: location.host,
            pathname: location.pathname,
            viewportWidth: window.innerWidth,
            viewportHeight: window.innerHeight,
            screenWidth: window.screen?.width || window.innerWidth,
            screenHeight: window.screen?.height || window.innerHeight,
            devicePixelRatio: window.devicePixelRatio || 1,
            coarsePointer: typeof window.matchMedia === 'function' && window.matchMedia('(pointer: coarse)').matches,
            fullscreenEnabled: document.fullscreenEnabled !== false,
            fullscreen: document.fullscreenElement !== null,
            hidden: document.hidden,
            vendor: navigator.vendor ?? '',
            glBackingWidth: Math.min(4096, backing.width),
            glBackingHeight: Math.min(4096, backing.height),
            scalerBackingWidth: backing.width,
            scalerBackingHeight: backing.height,
        };
    };

    const layout = (): void => {
        const css = fitCanvasCss(Math.max(1, size.width), Math.max(1, size.height));
        canvas.style.width = `${css.width}px`;
        canvas.style.height = `${css.height}px`;
        canvas.style.maxWidth = '100vw';
        canvas.style.maxHeight = '100dvh';
        snapToDevicePixels(wrap);
    };
    layout();

    const init: PageInit = {
        t: PageMessage.Init,
        state: readState(),
        canvas: canvas.transferControlToOffscreen(),
        glSurface: glSurface.transferControlToOffscreen(),
        scalerSurface: scalerSurface.transferControlToOffscreen(),
    };
    const worker = new Worker(config.worker, { type: 'module' });
    // Compiling the WASM module can finish after the worker has begun receiving events.
    // Hand over the canvases and any early audio or input only once its receiver is ready.
    const pending: [FromPage, Transferable[]][] = [];
    let ready = false;
    const send = (message: FromPage, transfer: Transferable[] = []) => {
        if (ready) worker.postMessage(message, transfer);
        else pending.push([message, transfer]);
    };
    worker.addEventListener('error', (e) => {
        splash.hide();
        console.error('[lazarus] client worker failed:', e.message || e);
    });

    const sendState = (): void => send({ t: PageMessage.State, state: readState() });
    window.addEventListener('resize', () => {
        layout();
        sendState();
    });
    document.addEventListener('fullscreenchange', () => {
        layout();
        sendState();
    });
    if (typeof ResizeObserver !== 'undefined') new ResizeObserver(sendState).observe(canvas);

    attachPageInput(
        canvas,
        {
            input: (event) => send({ t: PageMessage.Input, event }),
            // whether the client listens is only known in the worker; the canvas is the whole game
            wantsWheel: () => true,
        },
        () => size,
    );

    const audio = new PageAudio((port) => send({ t: PageMessage.AudioPort, port }, [port]));
    audio.start();

    // Writes are made durable when the page may be going away.
    const flush = () => send({ t: PageMessage.Flush });
    window.addEventListener('pagehide', flush);
    document.addEventListener('visibilitychange', () => {
        if (document.hidden) flush();
        sendState();
    });

    worker.addEventListener('message', (e: MessageEvent<ToPage>) => {
        const m = e.data;
        switch (m.t) {
            case PageMessage.Ready:
                if (ready) return;
                ready = true;
                worker.postMessage(init, [init.canvas, init.glSurface, init.scalerSurface]);
                for (const [message, transfer] of pending) worker.postMessage(message, transfer);
                pending.length = 0;
                return;
            case PageMessage.BootError:
                showClientBootError(m.message);
                return;
            case PageMessage.Cursor: {
                let cursor: Cursor | null = null;
                if (m.cursor !== null) {
                    let { css, image } = m.cursor;
                    if (image !== null && image.url === '') {
                        // made in the worker, which cannot encode the picture
                        image = { ...image, url: cursorImageUrl(image.pixels, image.width, image.height) };
                        css = `url(${image.url}) ${image.hotX} ${image.hotY}, auto`;
                    }
                    cursor = new Cursor(m.cursor.name, css, image);
                }
                applyCanvasCursor(canvas, cursor, size);
                return;
            }
            case PageMessage.ClipboardWrite:
                navigator.clipboard?.writeText(m.text).catch(() => {});
                return;
            case PageMessage.Title:
                document.title = m.title;
                return;
            case PageMessage.Fullscreen:
                if (m.on) {
                    setSuppressFocusLostUntil(performance.now() + 1000);
                    const target = document.documentElement;
                    if (typeof target.requestFullscreen === 'function' && !document.fullscreenElement) {
                        void target.requestFullscreen().catch(() => {});
                    }
                } else if (document.fullscreenElement && typeof document.exitFullscreen === 'function') {
                    void document.exitFullscreen().catch(() => {});
                }
                return;
            case PageMessage.Open:
                window.open(m.url, m.target);
                return;
            case PageMessage.CanvasSize:
                size.width = m.width;
                size.height = m.height;
                layout();
                refreshCanvasCursor(canvas);
                sendState();
                return;
            case PageMessage.Visible:
                canvas.hidden = !m.on;
                return;
            case PageMessage.Focus:
                canvas.focus();
                return;
            case PageMessage.GlSurface:
                if (m.visible) splash.hide();
                glSurface.style.display = m.visible ? 'block' : 'none';
                return;
            case PageMessage.Scaler:
                scalerSurface.style.display = m.gpu ? 'block' : 'none';
                return;
            case PageMessage.SignlinkAudio:
                audio.signlinkCommand(m.cmd);
                return;
            case PageMessage.Splash:
                if (m.url !== null) {
                    splash.show(wrap, {
                        url: m.url,
                        center: m.center !== false,
                        bgColor: m.bgColor || '#000',
                    });
                } else {
                    splash.hide();
                }
                return;
        }
    });

    canvas.focus();
    return worker;
}
