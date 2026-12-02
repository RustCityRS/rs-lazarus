// java.awt.DisplayMode
export class DisplayMode {
    private readonly width: number;
    private readonly height: number;
    private readonly bitDepth: number;
    private readonly refreshRate: number;

    // java.awt.DisplayMode.<init>(IIII)V
    constructor(width: number = 1024, height: number = 768, bitDepth: number = 32, refreshRate: number = 60) {
        this.width = width;
        this.height = height;
        this.bitDepth = bitDepth;
        this.refreshRate = refreshRate;
    }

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
