// Copied by rs-lazarus from its std/src/java/awt/GraphicsDevice.ts into the RuneScape 2 (rev 655)
// client (built 2011-06-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { getPrimaryHostCanvas, setSuppressFocusLostUntil } from '../../web/awt-host';
import { PageMessage, pageLink } from '../../web/page-link';
import { DisplayMode } from './DisplayMode';
import type { Window } from './Window';

// SVGA and XGA fullscreen surfaces can be presented by the browser's existing canvas scaler.
const logicalFullscreenSizes = [[800, 600], [1024, 768]] as const;

function nativeFullscreenDisplayMode(): DisplayMode {
    // a worker knows the page's screen from what the page reports
    const page = pageLink()?.state;
    if (typeof window === 'undefined' && page === undefined) {
        return new DisplayMode(1024, 768, 32, 60);
    }
    // In screen pixels, as the canvas is shown one screen pixel per canvas pixel (fitCanvasCss).
    const dpr = page?.devicePixelRatio || (typeof window !== 'undefined' ? window.devicePixelRatio : 0) || 1;
    const rawW = Math.max(1, Math.floor((page?.screenWidth || window.screen?.width || window.innerWidth || 1024) * dpr));
    const rawH = Math.max(1, Math.floor((page?.screenHeight || window.screen?.height || window.innerHeight || 768) * dpr));
    const minScale = Math.max(1, 800 / rawW, 600 / rawH);
    return new DisplayMode(
        Math.max(800, Math.floor(rawW * minScale)) | 0,
        Math.max(600, Math.floor(rawH * minScale)) | 0,
        32,
        60,
    );
}

// java.awt.GraphicsDevice
export class GraphicsDevice {
    private mode: DisplayMode = nativeFullscreenDisplayMode();
    private fullScreenWindow: Window | null = null;
    private browserFullscreenEntered = false;
    private watchingPage = false;

    // java.awt.GraphicsDevice.<init>()V
    constructor() {
        if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
            document.addEventListener('fullscreenchange', () => {
                if (document.fullscreenElement !== null) {
                    if (this.fullScreenWindow !== null) {
                        this.browserFullscreenEntered = true;
                        if (typeof performance !== 'undefined') {
                            setSuppressFocusLostUntil(performance.now() + 250);
                        }
                        getPrimaryHostCanvas()?.focus();
                    }
                } else if (this.browserFullscreenEntered && this.fullScreenWindow !== null) {
                    this.browserFullscreenEntered = false;
                    setSuppressFocusLostUntil(0);
                    this.fullScreenWindow.$notifyChildrenFocusLost();
                }
            });
        }
    }

    // java.awt.GraphicsDevice.isFullScreenSupported()Z
    isFullScreenSupported(): boolean {
        const page = pageLink();
        if (page !== null) {
            return page.state.fullscreenEnabled;
        }
        return typeof document !== 'undefined' && document.fullscreenEnabled !== false;
    }

    /** In a worker: the page's fullscreen changes, as the page reports them (see the constructor). */
    private watchPage(): void {
        const link = pageLink();
        if (link === null || this.watchingPage) {
            return;
        }
        this.watchingPage = true;
        let was = link.state.fullscreen;
        link.on(PageMessage.State, () => {
            const now = link.state.fullscreen;
            if (now === was) {
                return;
            }
            was = now;
            if (now) {
                if (this.fullScreenWindow !== null) {
                    this.browserFullscreenEntered = true;
                }
            } else if (this.browserFullscreenEntered && this.fullScreenWindow !== null) {
                this.browserFullscreenEntered = false;
                this.fullScreenWindow.$notifyChildrenFocusLost();
            }
        });
    }

    // java.awt.GraphicsDevice.getDisplayMode()Ljava/awt/DisplayMode;
    getDisplayMode(): DisplayMode {
        return this.mode;
    }

    // java.awt.GraphicsDevice.getDisplayModes()[Ljava/awt/DisplayMode;
    getDisplayModes(): Array<DisplayMode | null> {
        const native = nativeFullscreenDisplayMode();
        if (this.fullScreenWindow === null) {
            this.mode = native;
        }
        const modes = [native];
        for (const [width, height] of logicalFullscreenSizes) {
            if (width <= native.getWidth() && height <= native.getHeight() &&
                (width !== native.getWidth() || height !== native.getHeight())) {
                modes.push(new DisplayMode(width, height, native.getBitDepth(), native.getRefreshRate()));
            }
        }
        if (this.fullScreenWindow !== null && !modes.some(mode => mode.equals(this.mode))) {
            modes.push(this.mode);
        }
        return modes;
    }

    // java.awt.GraphicsDevice.setDisplayMode(Ljava/awt/DisplayMode;)V
    setDisplayMode(mode: DisplayMode | null): void {
        if (mode !== null) {
            this.mode = mode;
            if (this.fullScreenWindow !== null) {
                this.fullScreenWindow.$setLogicalSize(mode.getWidth(), mode.getHeight());
            }
        }
    }

    // java.awt.GraphicsDevice.setFullScreenWindow(Ljava/awt/Window;)V
    setFullScreenWindow(win: Window | null): void {
        if (win === this.fullScreenWindow) {
            return;
        }
        this.fullScreenWindow = win;
        const link = pageLink();
        if (link !== null) {
            // the page enters and leaves fullscreen (and keeps the canvas focused through it)
            this.watchPage();
            this.browserFullscreenEntered = false;
            if (win !== null) {
                win.$bindHostCanvas(getPrimaryHostCanvas());
                win.$setLogicalSize(this.mode.getWidth(), this.mode.getHeight());
            }
            link.post({ t: PageMessage.Fullscreen, on: win !== null });
            return;
        }
        if (win !== null) {
            this.browserFullscreenEntered = false;
            win.$bindHostCanvas(getPrimaryHostCanvas());
            win.$setLogicalSize(this.mode.getWidth(), this.mode.getHeight());
            if (typeof document !== 'undefined') {
                const target = document.documentElement;
                if (target && typeof target.requestFullscreen === 'function' && !document.fullscreenElement) {
                    if (typeof performance !== 'undefined') {
                        setSuppressFocusLostUntil(performance.now() + 800);
                    }
                    try {
                        const req = target.requestFullscreen({ navigationUI: 'hide' });
                        if (req && typeof req.then === 'function') {
                            void req.then(
                                () => {
                                    getPrimaryHostCanvas()?.focus();
                                },
                                () => {
                                    setSuppressFocusLostUntil(0);
                                },
                            );
                        }
                    } catch {
                        setSuppressFocusLostUntil(0);
                    }
                }
            }
        } else {
            this.browserFullscreenEntered = false;
            setSuppressFocusLostUntil(0);
            if (
                typeof document !== 'undefined' &&
                document.fullscreenElement &&
                typeof document.exitFullscreen === 'function'
            ) {
                try {
                    void document.exitFullscreen().catch(() => { });
                } catch {
                    // ignore
                }
            }
        }
    }
}
