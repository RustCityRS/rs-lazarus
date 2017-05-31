// Copied by rs-lazarus from its std/src/jvm/math.ts into the Old School RuneScape (rev 143) client
// (built 2017-05-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Exact JVM integer, long, and floating-point arithmetic helpers.

export function intDivide(a: number, b: number): number {
    b |= 0;
    if (b === 0) throw new RangeError('ArithmeticException: / by zero');
    return ((a | 0) / b) | 0;
}

export function intRemainder(a: number, b: number): number {
    b |= 0;
    if (b === 0) throw new RangeError('ArithmeticException: / by zero');
    return ((a | 0) % b) | 0;
}

export function doubleToInt(value: number): number {
    if (Number.isNaN(value)) return 0;
    if (value >= 2147483647) return 2147483647;
    if (value <= -2147483648) return -2147483648;
    return value | 0;
}

const I64_MAX = 9223372036854775807n;
const I64_MIN = -9223372036854775808n;

export function doubleToLong(value: number): bigint {
    if (Number.isNaN(value)) return 0n;
    if (value >= 9223372036854775808) return I64_MAX;
    if (value <= -9223372036854775808) return I64_MIN;
    return BigInt(Math.trunc(value));
}

export function longDivide(a: bigint, b: bigint): bigint {
    if (b === 0n) throw new RangeError('ArithmeticException: / by zero');
    return BigInt.asIntN(64, a / b);
}

export function longRemainder(a: bigint, b: bigint): bigint {
    if (b === 0n) throw new RangeError('ArithmeticException: / by zero');
    return BigInt.asIntN(64, a % b);
}

export function longUshr(a: bigint, shift: number): bigint {
    const s = BigInt(shift & 63);
    const unsigned = BigInt.asUintN(64, a);
    return BigInt.asIntN(64, unsigned >> s);
}

export function longCompare(a: bigint, b: bigint): number {
    return a < b ? -1 : a > b ? 1 : 0;
}

export function floatCompareL(a: number, b: number): number {
    if (Number.isNaN(a) || Number.isNaN(b)) return -1;
    return a < b ? -1 : a > b ? 1 : 0;
}

export function floatCompareG(a: number, b: number): number {
    if (Number.isNaN(a) || Number.isNaN(b)) return 1;
    return a < b ? -1 : a > b ? 1 : 0;
}

// java.lang.Float.compare(FF)I
// java.lang.Double.compare(DD)I
export function compareFloatingPoint(a: number, b: number): number {
    if (a < b) {
        return -1;
    }
    if (a > b) {
        return 1;
    }
    if (Object.is(a, b)) {
        return 0;
    }
    if (a === b) {
        return Object.is(a, -0) ? -1 : 1;
    }
    return Number.isNaN(a) ? 1 : -1;
}

// java.lang.Math.abs(J)J
export function longAbs(value: bigint): bigint {
    return value < 0n ? BigInt.asIntN(64, -value) : value;
}

// java.lang.Math.min(JJ)J
export function longMin(a: bigint, b: bigint): bigint {
    return a < b ? a : b;
}

// java.lang.Math.max(JJ)J
export function longMax(a: bigint, b: bigint): bigint {
    return a > b ? a : b;
}
