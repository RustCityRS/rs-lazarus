// Copied by rs-lazarus from its std/src/java/awt/datatransfer/Transferable.ts into the Old School
// RuneScape (rev 191) client (built 2020-07-21), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { DataFlavor } from './DataFlavor';

// java.awt.datatransfer.Transferable
export interface Transferable {
    // java.awt.datatransfer.Transferable.isDataFlavorSupported(Ljava/awt/datatransfer/DataFlavor;)Z
    isDataFlavorSupported(flavor: DataFlavor | null): boolean;
    // java.awt.datatransfer.Transferable.getTransferData(Ljava/awt/datatransfer/DataFlavor;)Ljava/lang/Object;
    getTransferData(flavor: DataFlavor | null): unknown;
}
