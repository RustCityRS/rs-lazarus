import { Character } from '../lang/Character';
import { checkCast, markInterfaces, requireNonNull } from '../../jvm';
import type { Comparable } from '../lang/Comparable';

import { Number as LangNumber } from '../lang/Number';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { ArithmeticException } from '../lang/ArithmeticException';
import { NumberFormatException } from '../lang/NumberFormatException';
import type { Random } from '../util/Random';

/**
 * Number swaps a page can set before the client starts, as decimal strings:
 * `globalThis.lazarusBigIntegerSwap = { "<value in the client>": "<value to use>" }`.
 * A host serving a client against its own server uses it to put its own RSA
 * modulus and exponent in place of the ones built into the client.
 */
function swapped(value: bigint): bigint {
    const swap = (globalThis as { lazarusBigIntegerSwap?: Record<string, string> }).lazarusBigIntegerSwap;
    const to = swap?.[value.toString()];
    return to === undefined ? value : BigInt(to);
}

// java.math.BigInteger
// Exact two's-complement big-endian Int8Array conversion and modPow backed by JS bigint.
export class BigInteger extends LangNumber implements Comparable<BigInteger> {
    // java.math.BigInteger.ZERO:Ljava/math/BigInteger;
    static readonly ZERO = new BigInteger(0n);
    // java.math.BigInteger.ONE:Ljava/math/BigInteger;
    static readonly ONE = new BigInteger(1n);
    // java.math.BigInteger.TEN:Ljava/math/BigInteger;
    static readonly TEN = new BigInteger(10n);
    readonly value: bigint;

    // java.math.BigInteger.<init>(Ljava/lang/String;)V
    // java.math.BigInteger.<init>(Ljava/lang/String;I)V
    // java.math.BigInteger.<init>([B)V
    // java.math.BigInteger.<init>(I[B)V
    // java.math.BigInteger.<init>(ILjava/util/Random;)V
    constructor(input: string | Int8Array | bigint | number | null, arg: number | Int8Array | Random | null = 10) {
        super();
        if (typeof input === 'number') {
            if (arg instanceof Int8Array) {
                const mag = magnitude(arg);
                if (input < -1 || input > 1 || (input === 0 && mag !== 0n)) {
                    throw new NumberFormatException('Invalid signum');
                }
                this.value = BigInt(input) * mag;
            } else {
                if (input < 0 || typeof arg === 'number') {
                    throw new IllegalArgumentException('numBits must be non-negative');
                }
                const bytes = new Int8Array(Math.ceil(input / 8));
                requireNonNull(arg).nextBytes(bytes);
                if (bytes.length) {
                    bytes[0] &= 255 >>> (bytes.length * 8 - input);
                }
                this.value = magnitude(bytes);
            }
            return;
        }
        const radix = typeof arg === 'number' ? arg : 10;
        if (typeof input === 'bigint') {
            this.value = input;
        } else if (typeof input === 'string') {
            this.value = swapped(parseRadix(input, radix));
        } else if (input instanceof Int8Array) {
            this.value = bytesToBigInt(input);
        } else {
            throw new TypeError('NullPointerException');
        }
    }

    // java.math.BigInteger.valueOf(J)Ljava/math/BigInteger;
    static override valueOf(value: bigint): BigInteger {
        return new BigInteger(value);
    }

    // java.math.BigInteger.add(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    add(other: BigInteger | null): BigInteger {
        return new BigInteger(this.value + requireNonNull(other).value);
    }

    // java.math.BigInteger.subtract(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    subtract(other: BigInteger | null): BigInteger {
        return new BigInteger(this.value - requireNonNull(other).value);
    }

    // java.math.BigInteger.multiply(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    multiply(other: BigInteger | null): BigInteger {
        return new BigInteger(this.value * requireNonNull(other).value);
    }

    // java.math.BigInteger.or(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    or(other: BigInteger | null): BigInteger {
        return new BigInteger(this.value | requireNonNull(other).value);
    }

    // java.math.BigInteger.xor(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    xor(other: BigInteger | null): BigInteger {
        return new BigInteger(this.value ^ requireNonNull(other).value);
    }

    // java.math.BigInteger.and(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    and(other: BigInteger | null): BigInteger {
        return new BigInteger(this.value & requireNonNull(other).value);
    }

    // java.math.BigInteger.divide(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    divide(other: BigInteger | null): BigInteger {
        const divisor = requireNonNull(other).value;
        if (divisor === 0n) {
            throw new ArithmeticException('BigInteger divide by zero');
        }
        return new BigInteger(this.value / divisor);
    }

    // java.math.BigInteger.remainder(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    remainder(other: BigInteger | null): BigInteger {
        const divisor = requireNonNull(other).value;
        if (divisor === 0n) {
            throw new ArithmeticException('BigInteger divide by zero');
        }
        return new BigInteger(this.value % divisor);
    }

    // java.math.BigInteger.mod(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    mod(modulus: BigInteger | null): BigInteger {
        const m = requireNonNull(modulus).value;
        if (m <= 0n) {
            throw new ArithmeticException('BigInteger: modulus not positive');
        }
        return new BigInteger((this.value % m + m) % m);
    }

    // java.math.BigInteger.modInverse(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    modInverse(modulus: BigInteger | null): BigInteger {
        let r = requireNonNull(modulus).value;
        let b = this.mod(modulus).value;
        let x = 0n, y = 1n;
        while (b !== 0n) {
            const q = r / b;
            [r, b] = [b, r % b];
            [x, y] = [y, x - q * y];
        }
        if (r !== 1n) {
            throw new ArithmeticException('BigInteger not invertible');
        }
        return new BigInteger(x).mod(modulus);
    }

    // java.math.BigInteger.gcd(Ljava/math/BigInteger;)Ljava/math/BigInteger;
    gcd(other: BigInteger | null): BigInteger {
        let a = this.abs().value, b = requireNonNull(other).abs().value;
        while (b !== 0n) {
            [a, b] = [b, a % b];
        }
        return new BigInteger(a);
    }

    // java.math.BigInteger.abs()Ljava/math/BigInteger;
    abs(): BigInteger {
        return this.value < 0n ? this.negate() : this;
    }

    // java.math.BigInteger.negate()Ljava/math/BigInteger;
    negate(): BigInteger {
        return new BigInteger(-this.value);
    }

    // java.math.BigInteger.bitLength()I
    bitLength(): number {
        const v = this.value < 0n ? ~this.value : this.value;
        return v === 0n ? 0 : v.toString(2).length;
    }

    // java.math.BigInteger.bitCount()I
    bitCount(): number {
        let v = this.value < 0n ? ~this.value : this.value;
        let count = 0;
        while (v !== 0n) {
            v &= v - 1n;
            count++;
        }
        return count;
    }

    // java.math.BigInteger.getLowestSetBit()I
    getLowestSetBit(): number {
        return this.value === 0n ? -1 : (this.value & -this.value).toString(2).length - 1;
    }

    // java.math.BigInteger.shiftLeft(I)Ljava/math/BigInteger;
    shiftLeft(distance: number): BigInteger {
        return new BigInteger(this.value << BigInt(distance));
    }

    // java.math.BigInteger.shiftRight(I)Ljava/math/BigInteger;
    shiftRight(distance: number): BigInteger {
        return new BigInteger(this.value >> BigInt(distance));
    }

    // java.math.BigInteger.setBit(I)Ljava/math/BigInteger;
    setBit(index: number): BigInteger {
        if (index < 0) {
            throw new ArithmeticException('Negative bit address');
        }
        const mask = 1n << BigInt(index);
        return new BigInteger(this.value | mask);
    }

    // java.math.BigInteger.clearBit(I)Ljava/math/BigInteger;
    clearBit(index: number): BigInteger {
        if (index < 0) {
            throw new ArithmeticException('Negative bit address');
        }
        const mask = 1n << BigInt(index);
        return new BigInteger(this.value & ~mask);
    }

    // java.math.BigInteger.testBit(I)Z
    testBit(index: number): boolean {
        if (index < 0) {
            throw new ArithmeticException('Negative bit address');
        }
        const mask = 1n << BigInt(index);
        return (this.value & mask) !== 0n;
    }

    // java.math.BigInteger.signum()I
    signum(): number {
        return this.value < 0n ? -1 : this.value > 0n ? 1 : 0;
    }

    // java.math.BigInteger.compareTo(Ljava/math/BigInteger;)I
    // java.math.BigInteger.compareTo(Ljava/lang/Object;)I
    compareTo(other: BigInteger | null): number {
        const v = requireNonNull(checkCast(other, BigInteger)).value;
        return this.value < v ? -1 : this.value > v ? 1 : 0;
    }

    // java.math.BigInteger.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        return other instanceof BigInteger && this.value === other.value;
    }

    // java.math.BigInteger.hashCode()I
    hashCode(): number {
        let v = this.abs().value, hash = 0, power = 1;
        while (v !== 0n) {
            hash = (hash + Math.imul(Number(v & 0xffffffffn), power)) | 0;
            power = Math.imul(power, 31);
            v >>= 32n;
        }
        return Math.imul(hash, this.signum());
    }

    // java.math.BigInteger.intValue()I
    override intValue(): number {
        return Number(BigInt.asIntN(32, this.value));
    }

    // java.math.BigInteger.longValue()J
    override longValue(): bigint {
        return BigInt.asIntN(64, this.value);
    }

    // java.math.BigInteger.floatValue()F
    override floatValue(): number {
        if (this.value >= -0x1fffffffffffffn && this.value <= 0x1fffffffffffffn) {
            return Math.fround(Number(this.value));
        }
        // Round directly to a 24-bit significand, including ties with nonzero trailing bits.
        const negative = this.value < 0n;
        const magnitude = negative ? -this.value : this.value;
        if (magnitude >= 1n << 128n) {
            return negative ? -Infinity : Infinity;
        }
        const shift = BigInt(magnitude.toString(2).length - 24);
        let significand = magnitude >> shift;
        const discarded = magnitude - (significand << shift);
        const half = 1n << (shift - 1n);
        if (discarded > half || (discarded === half && (significand & 1n) !== 0n)) {
            significand++;
        }
        const rounded = Math.fround(Number(significand) * 2 ** Number(shift));
        return negative ? -rounded : rounded;
    }

    // java.math.BigInteger.doubleValue()D
    override doubleValue(): number {
        return Number(this.value);
    }

    // java.math.BigInteger.byteValue()B
    byteValue(): number {
        return Number(BigInt.asIntN(8, this.value));
    }

    // java.math.BigInteger.toString()Ljava/lang/String;
    // java.math.BigInteger.toString(I)Ljava/lang/String;
    override toString(radix = 10): string {
        return this.value.toString(radix < 2 || radix > 36 ? 10 : radix);
    }

    // java.math.BigInteger.isProbablePrime(I)Z
    isProbablePrime(certainty: number): boolean {
        if (certainty <= 0) {
            return true;
        }
        const n = this.abs().value;
        if (n <= 3n) {
            return n >= 2n;
        }
        if ((n & 1n) === 0n) {
            return false;
        }
        let d = n - 1n, shifts = 0;
        while ((d & 1n) === 0n) {
            d >>= 1n;
            shifts++;
        }
        const modulus = new BigInteger(n);
        const bits = modulus.bitLength();
        const bytes = new Uint8Array(Math.ceil(bits / 8));
        for (let round = 0; round < Math.ceil(certainty / 2); round++) {
            let base: bigint;
            do {
                crypto.getRandomValues(bytes);
                bytes[0] &= 255 >>> (bytes.length * 8 - bits);
                base = magnitude(bytes);
            } while (base < 2n || base > n - 2n);
            let x = new BigInteger(base).modPow(new BigInteger(d), modulus).value;
            if (x === 1n || x === n - 1n) {
                continue;
            }
            for (let i = 1; i < shifts && x !== n - 1n; i++) {
                x = x * x % n;
            }
            if (x !== n - 1n) {
                return false;
            }
        }
        return true;
    }

    // java.math.BigInteger.modPow(Ljava/math/BigInteger;Ljava/math/BigInteger;)Ljava/math/BigInteger;
    modPow(exponent: BigInteger | null, modulus: BigInteger | null): BigInteger {
        const exp = requireNonNull(exponent).value;
        const mod = requireNonNull(modulus).value;
        if (mod <= 0n) {
            throw new ArithmeticException('BigInteger: modulus not positive');
        }
        if (exp < 0n) {
            return this.modInverse(modulus).modPow(new BigInteger(-exp), modulus);
        }
        if (mod === 1n) {
            return new BigInteger(0n);
        }

        let base = ((this.value % mod) + mod) % mod;
        let e = exp;
        let result = 1n;
        while (e > 0n) {
            if ((e & 1n) === 1n) {
                result = (result * base) % mod;
            }
            base = (base * base) % mod;
            e >>= 1n;
        }
        return new BigInteger(result);
    }

    // java.math.BigInteger.toByteArray()[B
    toByteArray(): Int8Array {
        return bigIntToBytes(this.value);
    }
}

markInterfaces(BigInteger, 'java/lang/Comparable');

function magnitude(bytes: Int8Array | Uint8Array): bigint {
    let result = 0n;
    for (const byte of bytes) {
        result = (result << 8n) | BigInt(byte & 255);
}
    return result;
}

function parseRadix(input: string, radix: number): bigint {
    const signed = input[0] === '-' || input[0] === '+';
    if (radix < 2 || radix > 36 || input.length === Number(signed)) {
        throw new NumberFormatException(input);
    }
    if (radix === 10 && /^[+-]?[0-9]+$/.test(input)) {
        return BigInt(input);
    }
    const base = BigInt(radix);
    let result = 0n;
    for (let i = Number(signed); i < input.length; i++) {
        const digit = Character.digit(input.charCodeAt(i), radix);
        if (digit < 0) {
            throw new NumberFormatException(input);
        }
        result = result * base + BigInt(digit);
    }
    return input[0] === '-' ? -result : result;
}

function bytesToBigInt(bytes: Int8Array): bigint {
    if (bytes.length === 0) throw new NumberFormatException('Zero length BigInteger');
    let result = 0n;
    const negative = bytes[0] < 0;
    for (let i = 0; i < bytes.length; i++) {
        result = (result << 8n) | BigInt(bytes[i] & 0xff);
    }
    if (negative) {
        result -= 1n << BigInt(bytes.length * 8);
    }
    return result;
}

function bigIntToBytes(val: bigint): Int8Array {
    if (val === 0n) return new Int8Array([0]);
    const negative = val < 0n;
    let mag = negative ? -val - 1n : val;
    const tmp: number[] = [];
    while (mag > 0n) {
        const byte = Number(mag & 0xffn);
        tmp.push(negative ? ~byte & 0xff : byte);
        mag >>= 8n;
    }
    if (tmp.length === 0) {
        return Int8Array.of(-1);
}
    const msbSet = (tmp[tmp.length - 1] & 0x80) !== 0;
    if (!negative && msbSet) {
        tmp.push(0x00);
    } else if (negative && !msbSet) {
        tmp.push(0xff);
    }
    tmp.reverse();
    return new Int8Array(tmp);
}
