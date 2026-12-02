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
