import type { Clipboard } from './Clipboard';
import type { Transferable } from './Transferable';

// java.awt.datatransfer.ClipboardOwner
export interface ClipboardOwner {
    // java.awt.datatransfer.ClipboardOwner.lostOwnership(Ljava/awt/datatransfer/Clipboard;Ljava/awt/datatransfer/Transferable;)V
    lostOwnership(clipboard: Clipboard | null, contents: Transferable | null): void;
}
