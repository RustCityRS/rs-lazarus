import { checkCast, markInterfaces, requireNonNull } from '../../jvm';
import type { Comparable } from './Comparable';
import { Class } from './Class';

// java.lang.Boolean
export class Boolean implements Comparable<Boolean> {
    // java.lang.Boolean.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.literal('boolean');
    // java.lang.Boolean.TRUE:Ljava/lang/Boolean;
    static readonly TRUE: Boolean = new Boolean(true);
    // java.lang.Boolean.FALSE:Ljava/lang/Boolean;
    static readonly FALSE: Boolean = new Boolean(false);

    // java.lang.Boolean.value:Z
    private readonly value: boolean;

    // java.lang.Boolean.<init>(Z)V
    constructor(value: boolean = false) {
        this.value = value;
    }

    // java.lang.Boolean.compareTo(Ljava/lang/Boolean;)I
    // java.lang.Boolean.compareTo(Ljava/lang/Object;)I
    compareTo(other: Boolean | null): number {
        const value = requireNonNull(checkCast(other, Boolean)).value;
        return Number(this.value) - Number(value);
    }

    // java.lang.Boolean.booleanValue()Z
    booleanValue(): boolean {
        return this.value;
    }

    // java.lang.Boolean.parseBoolean(Ljava/lang/String;)Z
    static parseBoolean(s: string | null): boolean {
        return s !== null && s.toLowerCase() === 'true';
    }

    // java.lang.Boolean.valueOf(Z)Ljava/lang/Boolean;
    // java.lang.Boolean.valueOf(Ljava/lang/String;)Ljava/lang/Boolean;
    static valueOf(value: boolean | string | null): Boolean {
        const flag = typeof value === 'boolean' ? value : Boolean.parseBoolean(value);
        return flag ? Boolean.TRUE : Boolean.FALSE;
    }
}

markInterfaces(Boolean, 'java/lang/Comparable');
Class.describe(Boolean, 'java.lang.Boolean', {
    superName: 'java.lang.Object',
    interfaces: ['java.io.Serializable', 'java.lang.Comparable'],
});
