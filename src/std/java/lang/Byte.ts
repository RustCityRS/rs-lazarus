// Copied by rs-lazarus from its std/src/java/lang/Byte.ts into the Old School RuneScape (rev 184)
// client (built 2019-09-06), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { checkCast, markInterfaces, requireNonNull } from '../../jvm';
import type { Comparable } from './Comparable';
import { Class } from './Class';
import { Number as LangNumber } from './Number';

// java.lang.Byte
export class Byte extends LangNumber implements Comparable<Byte> {
    // java.lang.Byte.MIN_VALUE:B
    static readonly MIN_VALUE: number = -128;
    // java.lang.Byte.MAX_VALUE:B
    static readonly MAX_VALUE: number = 127;
    // java.lang.Byte.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.literal('byte');
    // java.lang.Byte.value:B
    private readonly value: number;

    // java.lang.Byte.<init>(B)V
    constructor(value: number = 0) {
        super();
        this.value = (value << 24) >> 24;
    }

    // java.lang.Byte.compareTo(Ljava/lang/Byte;)I
    // java.lang.Byte.compareTo(Ljava/lang/Object;)I
    compareTo(other: Byte | null): number {
        const value = requireNonNull(checkCast(other, Byte)).value;
        return this.value - value;
    }

    // java.lang.Byte.intValue()I
    override intValue(): number {
        return this.value;
    }
    // java.lang.Byte.longValue()J
    override longValue(): bigint {
        return BigInt(this.value);
    }
    // java.lang.Byte.floatValue()F
    override floatValue(): number {
        return Math.fround(this.value);
    }
    // java.lang.Byte.doubleValue()D
    override doubleValue(): number {
        return this.value;
    }
}

markInterfaces(Byte, 'java/lang/Comparable');
Class.describe(Byte, 'java.lang.Byte', {
    superName: 'java.lang.Number',
    interfaces: ['java.lang.Comparable'],
});
