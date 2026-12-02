import type { URL } from '../net/URL';

// java.applet.AppletContext
export interface AppletContext {
    // java.applet.AppletContext.showDocument(Ljava/net/URL;Ljava/lang/String;)V
    showDocument(url: URL | null, target?: string | null): void;
}
