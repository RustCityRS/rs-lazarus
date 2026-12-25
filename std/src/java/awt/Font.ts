// java.awt.Font
export class Font {
    // java.awt.Font.<init>(Ljava/lang/String;II)V
    constructor(public readonly name: string | null, public readonly style: number, public readonly size: number) {}

    // Builds the canvas font string for java.awt.Font.
    toCss(): string {
        const bold = (this.style & 1) !== 0 ? 'bold ' : '';
        const italic = (this.style & 2) !== 0 ? 'italic ' : '';
        const family = this.name || 'Helvetica, Arial, sans-serif';
        return `${italic}${bold}${this.size | 0}px ${family}`;
    }
}
