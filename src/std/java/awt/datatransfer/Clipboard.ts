// Copied by rs-lazarus from its std/src/java/awt/datatransfer/Clipboard.ts into the Old School
// RuneScape (rev 218) client (built 2023-10-20), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { PageMessage, pageLink } from '../../../web/page-link';
import { DataFlavor } from './DataFlavor';
import type { Transferable } from './Transferable';

// java.awt.datatransfer.Clipboard
// In-memory clipboard. Text set by the client is also offered to the browser clipboard when it
// allows writes; reads stay synchronous and only see what the client itself placed here.
export class Clipboard {
    private readonly name: string;
    private contents: Transferable | null = null;

    // java.awt.datatransfer.Clipboard.<init>(Ljava/lang/String;)V
    constructor(name: string | null) {
        this.name = name ?? '';
    }

    // java.awt.datatransfer.Clipboard.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }

    // java.awt.datatransfer.Clipboard.getContents(Ljava/lang/Object;)Ljava/awt/datatransfer/Transferable;
    getContents(_requestor: unknown): Transferable | null {
        return this.contents;
    }

    // java.awt.datatransfer.Clipboard.setContents(Ljava/awt/datatransfer/Transferable;Ljava/awt/datatransfer/ClipboardOwner;)V
    setContents(contents: Transferable | null, _owner: unknown): void {
        this.contents = contents;
        const link = pageLink();
        if (contents === null || (link === null && (typeof navigator === 'undefined' || !navigator.clipboard))) {
            return;
        }
        let text: unknown;
        try {
            text = contents.getTransferData(DataFlavor.stringFlavor);
        } catch {
            return;
        }
        if (typeof text !== 'string') {
            return;
        }
        // a worker has no clipboard API: the page writes it
        if (link !== null) {
            link.post({ t: PageMessage.ClipboardWrite, text });
        } else {
            navigator.clipboard.writeText(text).catch(() => { });
        }
    }
}
