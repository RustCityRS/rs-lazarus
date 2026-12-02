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
