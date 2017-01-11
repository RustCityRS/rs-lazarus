// Copied by rs-lazarus from its std/src/java/awt/AWTEvent.ts into the Old School RuneScape (rev
// 130) client (built 2017-01-11), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.awt.AWTEvent
export class AWTEvent {
    public readonly source: unknown;
    // java.awt.AWTEvent.id:I
    public readonly id: number;

    // java.awt.AWTEvent.<init>(Ljava/lang/Object;I)V
    constructor(source: unknown = null, id: number = 0) {
        this.source = source;
        this.id = id;
    }
}
