import { Class } from '../lang/Class';

// java.util.Vector
export class Vector {
    // java.util.Vector.elementData:[Ljava/lang/Object;
    private readonly items: unknown[] = [];

    // java.util.Vector.<init>()V
    // java.util.Vector.<init>(I)V
    constructor(_initialCapacity?: number) {}

    // java.util.Vector.size()I
    size(): number {
        return this.items.length | 0;
    }

    // java.util.Vector.elementAt(I)Ljava/lang/Object;
    elementAt(index: number): unknown {
        return this.items[index | 0] ?? null;
    }

    // java.util.Vector.addElement(Ljava/lang/Object;)V
    addElement(obj: unknown): void {
        this.items.push(obj);
    }

    // java.util.Vector.get(I)Ljava/lang/Object;
    get(index: number): unknown {
        return this.items[index | 0] ?? null;
    }
}

Class.registerFieldHook('java.lang.ClassLoader', 'nativeLibraries', () => new Vector());
