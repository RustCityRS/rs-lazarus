// Copied by rs-lazarus from its std/src/java/lang/Short.ts into the Old School RuneScape (rev 104)
// client (built 2016-01-05), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { checkCast, markInterfaces, requireNonNull } from '../../jvm';
import type { Comparable } from './Comparable';
import { Class } from './Class';
import { Number as LangNumber } from './Number';

// java.lang.Short
export class Short extends LangNumber implements Comparable<Short> {
    private static readonly cache = Array.from({length: 256}, (_, i) => new Short(i - 128));
    // java.lang.Short.MIN_VALUE:S
    static readonly MIN_VALUE: number = -32768;
    // java.lang.Short.MAX_VALUE:S
    static readonly MAX_VALUE: number = 32767;
    // java.lang.Short.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.literal('short');
    // java.lang.Short.value:S
    private readonly value: number;

    // java.lang.Short.<init>(S)V
    constructor(value: number = 0) {
        super();
        this.value = (value << 16) >> 16;
    }

    // java.lang.Short.valueOf(S)Ljava/lang/Short;
    static override valueOf(value: number): Short {
        return value >= -128 && value <= 127 ? this.cache[value + 128] : new Short(value);
    }

    // java.lang.Short.compareTo(Ljava/lang/Short;)I
    // java.lang.Short.compareTo(Ljava/lang/Object;)I
    compareTo(other: Short | null): number {
        const value = requireNonNull(checkCast(other, Short)).value;
        return this.value - value;
    }

    // java.lang.Short.shortValue()S
    shortValue(): number {
        return this.value;
    }

    // java.lang.Short.intValue()I
    override intValue(): number {
        return this.value;
    }

    // java.lang.Short.longValue()J
    override longValue(): bigint {
        return BigInt(this.value);
    }

    // java.lang.Short.floatValue()F
    override floatValue(): number {
        return Math.fround(this.value);
    }

    // java.lang.Short.doubleValue()D
    override doubleValue(): number {
        return this.value;
    }
}

markInterfaces(Short, 'java/lang/Comparable');
Class.describe(Short, 'java.lang.Short', {
    superName: 'java.lang.Number',
    interfaces: ['java.lang.Comparable'],
});
