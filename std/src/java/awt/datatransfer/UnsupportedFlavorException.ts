import { Exception } from '../../lang/Exception';
import type { DataFlavor } from './DataFlavor';

// java.awt.datatransfer.UnsupportedFlavorException
export class UnsupportedFlavorException extends Exception {
    // java.awt.datatransfer.UnsupportedFlavorException.<init>(Ljava/awt/datatransfer/DataFlavor;)V
    constructor(flavor: DataFlavor | null) {
        super(flavor?.getHumanPresentableName() ?? null);
    }
}
