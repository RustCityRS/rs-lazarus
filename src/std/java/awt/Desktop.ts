// Copied by rs-lazarus from its std/src/java/awt/Desktop.ts into the Old School RuneScape (rev 101)
// client (built 2015-11-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { URI } from '../net/URI';
import { Desktop_Action } from './Desktop_Action';
import { requireNonNull } from '../../jvm';
import { PageMessage, pageLink } from '../../web/page-link';

// java.awt.Desktop
export class Desktop {
    // java.awt.Desktop.isDesktopSupported()Z
    static isDesktopSupported(): boolean {
        return typeof window !== 'undefined' || pageLink() !== null;
    }

    // java.awt.Desktop.getDesktop()Ljava/awt/Desktop;
    static getDesktop(): Desktop {
        return new Desktop();
    }

    // java.awt.Desktop.isSupported(Ljava/awt/Desktop$Action;)Z
    isSupported(action: Desktop_Action | null): boolean {
        return action === Desktop_Action.BROWSE;
    }

    // java.awt.Desktop.browse(Ljava/net/URI;)V
    browse(uri: URI | null): void {
        const url = requireNonNull(uri).toString();
        if (typeof window !== 'undefined') {
            window.open(url, '_blank', 'noopener');
        } else {
            pageLink()?.post({ t: PageMessage.Open, url, target: '_blank' });
        }
    }
}
