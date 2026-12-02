import type { Thread } from './Thread';

// java.lang.ThreadGroup
export class ThreadGroup {
    // java.lang.ThreadGroup.name:Ljava/lang/String;
    private readonly name: string;
    // java.lang.ThreadGroup.parent:Ljava/lang/ThreadGroup;
    private readonly parent: ThreadGroup | null;

    // java.lang.ThreadGroup.<init>(Ljava/lang/ThreadGroup;Ljava/lang/String;)V
    constructor(name: string = 'main', parent: ThreadGroup | null = null) {
        this.name = name;
        this.parent = parent;
    }

    // java.lang.ThreadGroup.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }

    // java.lang.ThreadGroup.getParent()Ljava/lang/ThreadGroup;
    getParent(): ThreadGroup | null {
        return this.parent;
    }

    // java.lang.ThreadGroup.enumerate([Ljava/lang/Thread;)I
    enumerate(_list: Array<Thread | null> | null): number {
        return 0;
    }
}
