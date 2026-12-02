import { requireNonNull } from '../../jvm/arrays';

// java.math.BigInteger
// Exact two's-complement big-endian Int8Array conversion and modPow backed by JS bigint.
export class BigInteger {
    readonly value: bigint;

    // java.math.BigInteger.<init>(Ljava/lang/String;)V
    // java.math.BigInteger.<init>(Ljava/lang/String;I)V
    // java.math.BigInteger.<init>([B)V
    constructor(input: string | Int8Array | bigint | null, radix = 10) {
        if (typeof input === 'bigint') {
            this.value = input;
        } else if (typeof input === 'string') {
            this.value = radix === 10 ? BigInt(input.trim()) : parseRadix(input, radix);
        } else if (input instanceof Int8Array) {
            this.value = bytesToBigInt(input);
        } else {
            throw new TypeError('NullPointerException');
        }
    }

    // java.math.BigInteger.modPow(Ljava/math/BigInteger;Ljava/math/BigInteger;)Ljava/math/BigInteger;
    modPow(exponent: BigInteger | null, modulus: BigInteger | null): BigInteger {
        const exp = requireNonNull(exponent).value;
        const mod = requireNonNull(modulus).value;
        if (mod <= 0n) throw new RangeError('ArithmeticException: modulus not positive');
        if (mod === 1n) return new BigInteger(0n);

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

function parseRadix(input: string, radix: number): bigint {
    const m = /^([+-]?)([0-9a-zA-Z]+)$/.exec(input);
    if (m === null || radix < 2 || radix > 36) {
        throw new RangeError('NumberFormatException: For input string: "' + input + '"');
    }
    const big = BigInt(radix);
    let result = 0n;
    for (const ch of m[2]) {
        const digit = Number.parseInt(ch, radix);
        if (Number.isNaN(digit)) throw new RangeError('NumberFormatException: For input string: "' + input + '"');
        result = result * big + BigInt(digit);
    }
    return m[1] === '-' ? -result : result;
}

function bytesToBigInt(bytes: Int8Array): bigint {
    if (bytes.length === 0) throw new RangeError('NumberFormatException: Zero length BigInteger');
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
    const msbSet = (tmp[tmp.length - 1] & 0x80) !== 0;
    if (!negative && msbSet) {
        tmp.push(0x00);
    } else if (negative && !msbSet) {
        tmp.push(0xff);
    }
    tmp.reverse();
    return new Int8Array(tmp);
}
