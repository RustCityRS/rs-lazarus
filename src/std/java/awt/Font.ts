// Copied by rs-lazarus from its std/src/java/awt/Font.ts into the Old School RuneScape (rev 221)
// client (built 2024-03-14), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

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
