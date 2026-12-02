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
