// Copied by rs-lazarus from its std/src/java/applet/AppletContext.ts into the Old School RuneScape
// (rev 225) client (built 2024-09-02), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import type { URL } from '../net/URL';

// java.applet.AppletContext
export interface AppletContext {
    // java.applet.AppletContext.showDocument(Ljava/net/URL;Ljava/lang/String;)V
    showDocument(url: URL | null, target?: string | null): void;
}
