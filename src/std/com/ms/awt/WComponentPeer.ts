// Copied by rs-lazarus from its std/src/com/ms/awt/WComponentPeer.ts into the RuneScape 2 (rev 650)
// client (built 2011-05-27), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// com.ms.awt.WComponentPeer
// Microsoft JVM peer; only reached when java.vendor reports Microsoft, so window handles are 0.
export class WComponentPeer {
    // com.ms.awt.WComponentPeer.getHwnd()I
    getHwnd(): number {
        return 0;
    }

    // com.ms.awt.WComponentPeer.getTopHwnd()I
    getTopHwnd(): number {
        return 0;
    }
}
