import { PageMessage, pageLink } from '../../web/page-link';
import type { Image } from './Image';
import { Window } from './Window';

// java.awt.Frame
export class Frame extends Window {
    // java.awt.Frame.<init>()V
    // java.awt.Frame.<init>(Ljava/lang/String;)V
    constructor(title?: string | null) {
        super();
        if (title !== undefined) {
            this.setTitle(title);
        }
    }

    // java.awt.Frame.setTitle(Ljava/lang/String;)V
    setTitle(title: string | null): void {
        if (!title) {
            return;
        }
        if (typeof document !== 'undefined') {
            document.title = title;
        } else {
            pageLink()?.post({ t: PageMessage.Title, title });
        }
    }
    // java.awt.Frame.setIconImage(Ljava/awt/Image;)V
    // The page's own favicon stands for the window icon.
    setIconImage(_image: Image | null): void {
    }
    // java.awt.Frame.setResizable(Z)V
    setResizable(_resizable: boolean): void {
    }
    // java.awt.Frame.setUndecorated(Z)V
    setUndecorated(_undecorated: boolean): void {
    }
    // java.awt.Component.enableInputMethods(Z)V
    enableInputMethods(_enable: boolean): void {
    }
}
