// Copied by rs-lazarus from its std/src/java/net/ProxySelector.ts into the RuneScape 2 (rev 767)
// client (built 2013-06-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ArrayList } from '../util/ArrayList';
import type { List } from '../util/List';
import { Proxy } from './Proxy';
import type { URI } from './URI';

// java.net.ProxySelector
// Browsers expose no proxy settings to pages, and every connection is a WebSocket to the page
// origin anyway, so the default selector always answers a direct connection.
export class ProxySelector {
    private static defaultSelector: ProxySelector | null = new ProxySelector();

    // java.net.ProxySelector.getDefault()Ljava/net/ProxySelector;
    static getDefault(): ProxySelector | null {
        return ProxySelector.defaultSelector;
    }

    // java.net.ProxySelector.setDefault(Ljava/net/ProxySelector;)V
    static setDefault(ps: ProxySelector | null): void {
        ProxySelector.defaultSelector = ps;
    }

    // java.net.ProxySelector.select(Ljava/net/URI;)Ljava/util/List;
    select(uri: URI | null): List {
        if (uri === null) {
            throw new TypeError('IllegalArgumentException: URI can\'t be null.');
        }
        const result = new ArrayList();
        result.add(Proxy.NO_PROXY);
        return result;
    }
}
