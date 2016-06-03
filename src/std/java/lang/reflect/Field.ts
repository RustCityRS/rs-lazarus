// Copied by rs-lazarus from its std/src/java/lang/reflect/Field.ts into the Old School RuneScape
// (rev 115) client (built 2016-06-03), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { Class } from '../Class';
import { AccessibleObject } from './AccessibleObject';
import { unboxReflectArg } from './unbox';

export type FieldGetter = (target: unknown) => unknown;
/** A decoded field's factors for reading and writing its original JVM bits through reflection. */
export type FieldEncoding = readonly [encoder: number, decoder: number] | readonly [encoder: bigint, decoder: bigint];

function scaleInteger(value: unknown, factor?: number | bigint): unknown {
    if (typeof value === 'number' && typeof factor === 'number') return Math.imul(value, factor);
    if (typeof value === 'bigint' && typeof factor === 'bigint') return BigInt.asIntN(64, value * factor);
    return value;
}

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

    // Creates a java.lang.reflect.Field from generated reflection metadata.
    constructor(
        declaringClass: string,
        name: string,
        getter?: FieldGetter,
        prop?: string,
        descriptor?: string,
        private readonly encoding?: FieldEncoding,
        private readonly modifiers = 0,
    ) {
        super();
        this.declaringClass = declaringClass;
        this.name = name;
        this.getter = getter;
        this.prop = prop;
        this.descriptor = descriptor;
    }

    // java.lang.reflect.Field.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }

    // java.lang.reflect.Field.get(Ljava/lang/Object;)Ljava/lang/Object;
    get(obj: unknown): unknown {
        if (this.getter) {
            return this.getter(obj);
        }
        if (this.prop !== undefined && obj !== null && typeof obj === 'object') {
            return scaleInteger((obj as Record<string, unknown>)[this.prop] ?? null, this.encoding?.[0]);
        }
        return null;
    }

    // java.lang.reflect.Field.set(Ljava/lang/Object;Ljava/lang/Object;)V
    set(obj: unknown, val: unknown): void {
        if (this.prop === undefined || obj === null || typeof obj !== 'object') {
            return;
        }
        if (this.descriptor !== 'I' && this.descriptor !== 'J') {
            return;
        }
        const raw = unboxReflectArg(val);
        const target = obj as Record<string, unknown>;
        if (this.descriptor === 'I' && typeof raw === 'number') {
            target[this.prop] = scaleInteger(raw | 0, this.encoding?.[1]);
        } else if (this.descriptor === 'J' && (typeof raw === 'bigint' || typeof raw === 'number')) {
            const bits = typeof raw === 'bigint' ? raw : BigInt(raw | 0);
            target[this.prop] = scaleInteger(BigInt.asIntN(64, bits), this.encoding?.[1]);
        }
    }

    // java.lang.reflect.Field.getInt(Ljava/lang/Object;)I
    getInt(obj: unknown): number {
        const value = this.descriptor === 'I' ? this.get(obj) : null;
        return typeof value === 'number' ? value | 0 : 0;
    }

    // java.lang.reflect.Field.setInt(Ljava/lang/Object;I)V
    setInt(obj: unknown, val: number): void {
        this.set(obj, val | 0);
    }

    // java.lang.reflect.Field.getBoolean(Ljava/lang/Object;)Z
    getBoolean(_obj: unknown): boolean {
        return false;
    }

    // java.lang.reflect.Field.getLong(Ljava/lang/Object;)J
    getLong(obj: unknown): bigint {
        if (this.descriptor === 'I') {
            return BigInt(this.getInt(obj));
        }
        const value = this.descriptor === 'J' ? this.get(obj) : null;
        return typeof value === 'bigint' ? value : 0n;
    }

    // java.lang.reflect.Field.setLong(Ljava/lang/Object;J)V
    setLong(obj: unknown, val: bigint): void {
        this.set(obj, val);
    }

    // java.lang.reflect.Field.getType()Ljava/lang/Class;
    getType(): Class {
        const d = this.descriptor;
        if (d === undefined) {
            return Class.literal('java.lang.Object');
        }
        if (d.startsWith('L')) {
            return Class.literal(d.slice(1, -1).split('/').join('.'));
        }
        if (d.startsWith('[')) {
            return Class.literal(d.split('/').join('.'));
        }
        return Class.literal(PRIMITIVE_TYPES[d] ?? 'java.lang.Object');
    }

    // java.lang.reflect.Field.getModifiers()I
    getModifiers(): number {
        return this.modifiers;
    }
}
