import type { DataFlavor } from './DataFlavor';

// java.awt.datatransfer.Transferable
export interface Transferable {
    // java.awt.datatransfer.Transferable.isDataFlavorSupported(Ljava/awt/datatransfer/DataFlavor;)Z
    isDataFlavorSupported(flavor: DataFlavor | null): boolean;
    // java.awt.datatransfer.Transferable.getTransferData(Ljava/awt/datatransfer/DataFlavor;)Ljava/lang/Object;
    getTransferData(flavor: DataFlavor | null): unknown;
}
