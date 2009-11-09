// Copied by rs-lazarus from its std/src/java/awt/GraphicsEnvironment.ts into the RuneScape 2 (rev
// 570) client (built 2009-11-09), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GraphicsDevice } from './GraphicsDevice';

// java.awt.GraphicsEnvironment
export class GraphicsEnvironment {
    private static readonly local = new GraphicsEnvironment();
    private readonly device = new GraphicsDevice();

    // java.awt.GraphicsEnvironment.getLocalGraphicsEnvironment()Ljava/awt/GraphicsEnvironment;
    static getLocalGraphicsEnvironment(): GraphicsEnvironment {
        return GraphicsEnvironment.local;
    }

    // java.awt.GraphicsEnvironment.getDefaultScreenDevice()Ljava/awt/GraphicsDevice;
    getDefaultScreenDevice(): GraphicsDevice {
        return this.device;
    }

    // java.awt.GraphicsEnvironment.getScreenDevices()[Ljava/awt/GraphicsDevice;
    getScreenDevices(): Array<GraphicsDevice | null> {
        return [this.device];
    }
}
