import { Class } from '../Class';
import { AccessibleObject } from './AccessibleObject';

export type FieldGetter = (target: unknown) => unknown;

const PRIMITIVE_TYPES: Record<string, string> = {
    Z: 'boolean',
    B: 'byte',
    C: 'char',
    S: 'short',
    I: 'int',
    J: 'long',
    F: 'float',
    D: 'double',
};

// java.lang.reflect.Field
export class Field extends AccessibleObject {
    // java.lang.reflect.Field.clazz:Ljava/lang/Class;
    public readonly declaringClass: string;
    // java.lang.reflect.Field.name:Ljava/lang/String;
    public readonly name: string;
    private readonly getter?: FieldGetter;
    /** The TypeScript property and JVM descriptor, for fields of described classes. */
    private readonly prop?: string;
    private readonly descriptor?: string;

    constructor(declaringClass: string, name: string, getter?: FieldGetter, prop?: string, descriptor?: string) {
        super();
        this.declaringClass = declaringClass;
        this.name = name;
        this.getter = getter;
        this.prop = prop;
        this.descriptor = descriptor;
    }

    // java.lang.reflect.Field.get(Ljava/lang/Object;)Ljava/lang/Object;
    get(obj: unknown): unknown {
        if (this.getter) {
            return this.getter(obj);
        }
        if (this.prop !== undefined && obj !== null && typeof obj === 'object') {
            return (obj as Record<string, unknown>)[this.prop] ?? null;
        }
        return null;
    }

    // java.lang.reflect.Field.set(Ljava/lang/Object;Ljava/lang/Object;)V
    set(_obj: unknown, _val: unknown): void {}

    // java.lang.reflect.Field.getInt(Ljava/lang/Object;)I
    getInt(_obj: unknown): number {
        return 0;
    }

    // java.lang.reflect.Field.setInt(Ljava/lang/Object;I)V
    setInt(_obj: unknown, _val: number): void {}

    // java.lang.reflect.Field.getBoolean(Ljava/lang/Object;)Z
    getBoolean(_obj: unknown): boolean {
        return false;
    }

    // java.lang.reflect.Field.getLong(Ljava/lang/Object;)J
    getLong(_obj: unknown): bigint {
        return 0n;
    }

    // java.lang.reflect.Field.getType()Ljava/lang/Class;
    getType(): Class {
        const d = this.descriptor;
        if (d === undefined) return Class.forName('java.lang.Object');
        if (d.startsWith('L')) return Class.forName(d.slice(1, -1).split('/').join('.'));
        if (d.startsWith('[')) return Class.forName(d.split('/').join('.'));
        return Class.forName(PRIMITIVE_TYPES[d] ?? 'java.lang.Object');
    }

    // java.lang.reflect.Field.getModifiers()I
    getModifiers(): number {
        return 0;
    }
}
