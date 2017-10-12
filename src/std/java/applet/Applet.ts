// Copied by rs-lazarus from its std/src/java/applet/Applet.ts into the Old School RuneScape (rev
// 156) client (built 2017-10-12), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { PageMessage, pageLink } from '../../web/page-link';
import { browserViewportSize, setPrimaryHostCanvas } from '../../web/awt-host';
import { Container } from '../awt/Container';
import type { Dimension } from '../awt/Dimension';
import { URL } from '../net/URL';
import type { AppletContext } from './AppletContext';

// java.applet.Applet
export class Applet extends Container {
    private appletParams = new Map<string, string>();
    private codeBaseUrl: URL | null = null;
    private docBaseUrl: URL | null = null;

    // Binds java.applet.Applet to the browser applet context and its parameter table.
    configureHost(
        canvas: HTMLCanvasElement,
        params: Record<string, string>,
        codeBase: string,
        docBase: string = 'http://127.0.0.1/',
    ): void {
        setPrimaryHostCanvas(canvas);
        this.attachCanvas(canvas);
        this.appletParams.clear();
        for (const [k, v] of Object.entries(params)) {
            this.appletParams.set(k, v);
        }
        this.codeBaseUrl = new URL(codeBase);
        this.docBaseUrl = new URL(docBase);
    }

    // java.awt.Component.getSize()Ljava/awt/Dimension;
    override getSize(): Dimension {
        return browserViewportSize(this.compWidth, this.compHeight);
    }

    // java.applet.Applet.init()V
    init(): void | Promise<void> {
    }
    // java.applet.Applet.start()V
    start(): void | Promise<void> {
    }
    // java.applet.Applet.stop()V
    stop(): void | Promise<void> {
    }
    // java.applet.Applet.destroy()V
    destroy(): void | Promise<void> {
    }

    // java.applet.Applet.getParameter(Ljava/lang/String;)Ljava/lang/String;
    getParameter(name: string | null): string | null {
        if (name === null) {
            return null;
        }
        return this.appletParams.get(name) ?? null;
    }

    // java.applet.Applet.getCodeBase()Ljava/net/URL;
    getCodeBase(): URL | null {
        if (this.codeBaseUrl !== null) {
            return this.codeBaseUrl;
        }
        if (typeof location !== 'undefined') {
            return new URL(location.href);
        }
        return new URL('http://localhost:8080/');
    }

    // java.applet.Applet.getDocumentBase()Ljava/net/URL;
    getDocumentBase(): URL | null {
        return this.docBaseUrl ?? this.getCodeBase();
    }

    // java.applet.Applet.showStatus(Ljava/lang/String;)V
    // Browsers no longer show page script messages in the status bar.
    showStatus(_msg: string | null): void {
    }

    // java.applet.Applet.getAppletContext()Ljava/applet/AppletContext;
    getAppletContext(): AppletContext | null {
        return {
            showDocument: (url, target) => {
                if (!url) {
                    return;
                }
                if (typeof window !== 'undefined') {
                    window.open(url.href, target ?? '_self');
                } else {
                    pageLink()?.post({ t: PageMessage.Open, url: url.href, target: target ?? '_self' });
                }
            },
        };
    }
}
