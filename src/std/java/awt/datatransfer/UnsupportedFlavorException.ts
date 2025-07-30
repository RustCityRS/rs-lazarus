// Copied by rs-lazarus from its std/src/java/awt/datatransfer/UnsupportedFlavorException.ts into
// the Old School RuneScape (rev 232) client (built 2025-07-30), decompiled to TypeScript on
// 2026-12-09. Do not edit: regenerating the client overwrites this file. To fix a problem, push the
// change to rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Exception } from '../../lang/Exception';
import type { DataFlavor } from './DataFlavor';

// java.awt.datatransfer.UnsupportedFlavorException
export class UnsupportedFlavorException extends Exception {
    // java.awt.datatransfer.UnsupportedFlavorException.<init>(Ljava/awt/datatransfer/DataFlavor;)V
    constructor(flavor: DataFlavor | null) {
        super(flavor?.getHumanPresentableName() ?? null);
    }
}
