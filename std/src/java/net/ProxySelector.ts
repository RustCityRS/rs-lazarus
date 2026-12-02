import type { Collection } from '../util/Collection';
import type { List } from '../util/List';
import { Proxy } from './Proxy';
import type { URI } from './URI';

class ProxyList implements List {
    private readonly items: unknown[];

    constructor(items: unknown[]) {
        this.items = items;
    }

    size(): number {
        return this.items.length | 0;
    }

    get(index: number): unknown {
        if (index < 0 || index >= this.items.length) {
            throw new RangeError('IndexOutOfBoundsException: Index: ' + index + ', Size: ' + this.items.length);
        }
        return this.items[index];
    }

    addAll(c: Collection | null): boolean {
        if (c === null) throw new TypeError('NullPointerException');
        const added = c.toArray();
        for (const item of added) this.items.push(item);
        return added.length > 0;
    }

    toArray(): Array<unknown> {
        return this.items.slice();
    }
}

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
        if (uri === null) throw new TypeError('IllegalArgumentException: URI can\'t be null.');
        return new ProxyList([Proxy.NO_PROXY]);
    }
}
