// Copied by rs-lazarus from its std/src/web/splash.ts into the Old School RuneScape (rev 141)
// client (built 2017-05-22), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

export interface SplashOptions {
    url: string;
    center: boolean;
    bgColor: string;
}

/**
 * Displays the launcher splash image (`param=image`, `centerimage`, `boxbgcolor`) over the applet
 * area while the client boots, and removes it once the client presents its first frame.
 */
export class SplashOverlay {
    private el: HTMLDivElement | null = null;

    show(container: HTMLElement, options: SplashOptions): void {
        this.hide();
        const wrap = document.createElement('div');
        wrap.setAttribute('aria-hidden', 'true');
        const align = options.center ? 'center' : 'flex-start';
        const pos = container === document.body ? 'fixed' : 'absolute';
        wrap.style.cssText =
            `position:${pos};inset:0;display:flex;align-items:${align};justify-content:${align};` +
            `background:#000;pointer-events:none;z-index:10;overflow:hidden;`;
        if (options.bgColor) {
            wrap.style.background = options.bgColor;
        }
        const img = document.createElement('img');
        img.alt = '';
        img.src = options.url;
        img.style.cssText = 'max-width:100%;max-height:100%;object-fit:contain;display:block;';
        img.addEventListener('error', () => this.hide(), { once: true });
        wrap.appendChild(img);
        container.appendChild(wrap);
        this.el = wrap;
    }

    hide(): void {
        if (this.el !== null) {
            this.el.remove();
            this.el = null;
        }
    }
}
