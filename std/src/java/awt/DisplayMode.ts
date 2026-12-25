// java.awt.DisplayMode
export class DisplayMode {
    // java.awt.DisplayMode.<init>(IIII)V
    constructor(
        private readonly width: number = 1024,
        private readonly height: number = 768,
        private readonly bitDepth: number = 32,
        private readonly refreshRate: number = 60
    ) {}

    // java.awt.DisplayMode.getWidth()I
    getWidth(): number {
        return this.width | 0;
    }

    // java.awt.DisplayMode.getHeight()I
    getHeight(): number {
        return this.height | 0;
    }

    // java.awt.DisplayMode.getBitDepth()I
    getBitDepth(): number {
        return this.bitDepth | 0;
    }

    // java.awt.DisplayMode.getRefreshRate()I
    getRefreshRate(): number {
        return this.refreshRate | 0;
    }

    // java.awt.DisplayMode.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        return (
            other instanceof DisplayMode &&
            other.width === this.width &&
            other.height === this.height &&
            other.bitDepth === this.bitDepth &&
            other.refreshRate === this.refreshRate
        );
    }
}
