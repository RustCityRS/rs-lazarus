// Copied by rs-lazarus from its std/src/java/awt/datatransfer/StringSelection.ts into the Old
// School RuneScape (rev 178) client (built 2019-02-08), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { IOException } from '../../io/IOException';
import { DataFlavor } from './DataFlavor';
import type { Transferable } from './Transferable';

// java.awt.datatransfer.StringSelection
export class StringSelection implements Transferable {
    private readonly data: string | null;

    // java.awt.datatransfer.StringSelection.<init>(Ljava/lang/String;)V
    constructor(data: string | null) {
        this.data = data;
    }

    // java.awt.datatransfer.StringSelection.isDataFlavorSupported(Ljava/awt/datatransfer/DataFlavor;)Z
    isDataFlavorSupported(flavor: DataFlavor | null): boolean {
        return flavor?.getMimeType() === DataFlavor.stringFlavor.getMimeType();
    }

    // java.awt.datatransfer.StringSelection.getTransferData(Ljava/awt/datatransfer/DataFlavor;)Ljava/lang/Object;
    getTransferData(flavor: DataFlavor | null): unknown {
        if (flavor === DataFlavor.stringFlavor) {
            return this.data ?? '';
        }
        throw new IOException('UnsupportedFlavorException: ' + (flavor?.getHumanPresentableName() ?? 'null'));
    }
}
