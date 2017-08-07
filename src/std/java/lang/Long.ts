// Copied by rs-lazarus from its std/src/java/lang/Long.ts into the Old School RuneScape (rev 152)
// client (built 2017-08-07), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { checkCast, longCompare, markInterfaces, requireNonNull } from '../../jvm';
import type { Comparable } from './Comparable';
import { Class } from './Class';
import { Number as LangNumber } from './Number';
import { NumberFormatException } from './NumberFormatException';

// java.lang.Long
export class Long extends LangNumber implements Comparable<Long> {
    // java.lang.Long.MIN_VALUE:J
    static readonly MIN_VALUE: bigint = -9223372036854775808n;
    // java.lang.Long.MAX_VALUE:J
    static readonly MAX_VALUE: bigint = 9223372036854775807n;
    // java.lang.Long.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.literal('long');
    private static readonly cache = Array.from({ length: 256 }, (_, i) => new Long(BigInt(i - 128)));
    // java.lang.Long.value:J
    private readonly value: bigint;

    // java.lang.Long.<init>(J)V
    // java.lang.Long.<init>(Ljava/lang/String;)V
    constructor(value: bigint | string | null = 0n) {
        super();
        this.value = typeof value === 'bigint' ? BigInt.asIntN(64, value) : Long.parseLong(value);
    }

    // java.lang.Long.toBinaryString(J)Ljava/lang/String;
    static toBinaryString(value: bigint): string {
        return BigInt.asUintN(64, value).toString(2);
    }

    // java.lang.Long.valueOf(J)Ljava/lang/Long;
    static override valueOf(value: bigint): Long {
        return value >= -128n && value <= 127n ? Long.cache[Number(value) + 128] : new Long(value);
    }

    // java.lang.Long.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        return other instanceof Long && this.value === other.value;
    }

    // java.lang.Long.compareTo(Ljava/lang/Long;)I
    // java.lang.Long.compareTo(Ljava/lang/Object;)I
    compareTo(other: Long | null): number {
        const value = requireNonNull(checkCast(other, Long)).value;
        return longCompare(this.value, value);
    }

    // java.lang.Long.hashCode()I
    hashCode(): number {
        return Number(BigInt.asIntN(32, this.value ^ (this.value >> 32n)));
    }

    // java.lang.Long.toString()Ljava/lang/String;
    override toString(): string {
        return String(this.value);
    }

    // java.lang.Long.intValue()I
    override intValue(): number {
        return globalThis.Number(BigInt.asIntN(32, this.value)) | 0;
    }

    // java.lang.Long.longValue()J
    override longValue(): bigint {
        return this.value;
    }

    // java.lang.Long.floatValue()F
    override floatValue(): number {
        return Math.fround(globalThis.Number(this.value));
    }

    // java.lang.Long.doubleValue()D
    override doubleValue(): number {
        return globalThis.Number(this.value);
    }

    // java.lang.Long.toString(J)Ljava/lang/String;
    // java.lang.Long.toString(JI)Ljava/lang/String;
    static override toString(l: bigint, radix = 10): string {
        const r = radix < 2 || radix > 36 ? 10 : radix | 0;
        return BigInt.asIntN(64, l).toString(r);
    }

    // java.lang.Long.toHexString(J)Ljava/lang/String;
    static toHexString(l: bigint): string {
        return BigInt.asUintN(64, l).toString(16);
    }

    // java.lang.Long.parseLong(Ljava/lang/String;)J
    // java.lang.Long.parseLong(Ljava/lang/String;I)J
    static parseLong(s: string | null, radix = 10): bigint {
        const str = requireNonNull(s);
        const r = radix | 0;
        const m = /^([+-]?)([0-9a-zA-Z]+)$/.exec(str);
        if (m === null || r < 2 || r > 36) {
            throw new NumberFormatException('For input string: "' + str + '"');
        }
        let result = 0n;
        const big = BigInt(r);
        for (const ch of m[2]) {
            const digit = globalThis.Number.parseInt(ch, r);
            if (globalThis.Number.isNaN(digit)) {
                throw new NumberFormatException('For input string: "' + str + '"');
            }
            result = result * big + BigInt(digit);
        }
        if (m[1] === '-') {
            result = -result;
        }
        if (result !== BigInt.asIntN(64, result)) {
            throw new NumberFormatException('For input string: "' + str + '"');
        }
        return result;
    }
}

markInterfaces(Long, 'java/lang/Comparable');
Class.describe(Long, 'java.lang.Long', {
    superName: 'java.lang.Number',
    interfaces: ['java.lang.Comparable'],
});
