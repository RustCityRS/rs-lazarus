// java.awt.Font
export class Font {
    // java.awt.Font.name:Ljava/lang/String;
    public readonly name: string | null;
    // java.awt.Font.style:I
    public readonly style: number;
    // java.awt.Font.size:I
    public readonly size: number;

    // java.awt.Font.<init>(Ljava/lang/String;II)V
    constructor(name: string | null, style: number, size: number) {
        this.name = name;
        this.style = style;
        this.size = size;
    }

    // Builds the canvas font string for java.awt.Font.
    toCss(): string {
        const bold = (this.style & 1) !== 0 ? 'bold ' : '';
        const italic = (this.style & 2) !== 0 ? 'italic ' : '';
        const family = this.name || 'Helvetica, Arial, sans-serif';
        return `${italic}${bold}${this.size | 0}px ${family}`;
    }
}
