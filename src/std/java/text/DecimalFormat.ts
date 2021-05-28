// Copied by rs-lazarus from its std/src/java/text/DecimalFormat.ts into the Old School RuneScape
// (rev 196) client (built 2021-05-28), decompiled to TypeScript on 2026-12-25. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NullPointerException } from '../lang/NullPointerException';

// java.text.DecimalFormat
export class DecimalFormat {
    private readonly minInteger: number;
    private minFraction: number;
    private maxFraction: number;
    private readonly grouping: number;

    // java.text.DecimalFormat.<init>()V
    // java.text.DecimalFormat.<init>(Ljava/lang/String;)V
    constructor(pattern: string | null = '#,##0.###') {
        if (pattern === null) {
            throw new NullPointerException();
        }
        const parts = /^([#,0]+)(?:\.(0*#*))?$/.exec(pattern);
        if (!parts) {
            throw new IllegalArgumentException('Malformed decimal pattern: ' + pattern);
        }
        const integer = parts[1], fraction = parts[2] ?? '';
        this.minInteger = (integer.match(/0/g) ?? []).length;
        this.minFraction = fraction.indexOf('#') < 0 ? fraction.length : fraction.indexOf('#');
        this.maxFraction = fraction.length;
        this.grouping = integer.includes(',') ? integer.length - integer.lastIndexOf(',') - 1 : 0;
    }

    // java.text.NumberFormat.setMaximumFractionDigits(I)V
    setMaximumFractionDigits(digits: number): void {
        this.maxFraction = Math.max(0, digits);
        this.minFraction = Math.min(this.minFraction, this.maxFraction);
    }

    // java.text.NumberFormat.format(D)Ljava/lang/String;
    format(value: number): string {
        if (Number.isNaN(value)) {
            return 'NaN';
        }
        const sign = value < 0 || Object.is(value, -0) ? '-' : '';
        const n = Math.abs(value);
        if (!Number.isFinite(n)) {
            return sign + '\u221e';
        }
        // Java's DigitList starts with the shortest decimal; only an apparent halfway case
        // needs the direction of the underlying binary64 approximation to round HALF_EVEN.
        const [significand, exponent = '0'] = n.toString().split('e');
        const point = significand.indexOf('.');
        const digits = significand.replace('.', '');
        const split = (point < 0 ? digits.length : point) + Number(exponent);
        let integer = split <= 0 ? '0' : digits.slice(0, split).padEnd(split, '0');
        let fraction = split <= 0 ? '0'.repeat(-split) + digits : digits.slice(split);
        const places = this.maxFraction;
        if (fraction.length > places) {
            const discarded = fraction.slice(places);
            fraction = fraction.slice(0, places);
            let roundUp = discarded[0] > '5' || (discarded[0] === '5' && /[1-9]/.test(discarded.slice(1)));
            if (discarded === '5') {
                const retained = BigInt(integer + fraction);
                roundUp = aboveHalf(n, retained, places);
            }
            if (roundUp) {
                const rounded = (BigInt(integer + fraction) + 1n).toString().padStart(places + 1, '0');
                integer = rounded.slice(0, rounded.length - places);
                fraction = rounded.slice(rounded.length - places);
            }
        }
        fraction = fraction.replace(/0+$/, '').padEnd(this.minFraction, '0');
        integer = integer.padStart(this.minInteger, '0');
        if (this.grouping) {
            const groups = [];
            for (let end = integer.length; end > 0; end -= this.grouping) {
                groups.push(integer.slice(Math.max(0, end - this.grouping), end));
            }
            integer = groups.reverse().join(',');
        }
        return sign + integer + (fraction ? '.' + fraction : '');
    }
}

const bits = new DataView(new ArrayBuffer(8));
function aboveHalf(value: number, retained: bigint, places: number): boolean {
    bits.setFloat64(0, value);
    const raw = bits.getBigUint64(0);
    const exponent = Number(raw >> 52n);
    const mantissa = (raw & 0xfffffffffffffn) | (exponent ? 1n << 52n : 0n);
    const shift = (exponent || 1) - 1075;
    const scaled = mantissa * (10n ** BigInt(places)) * 2n;
    const half = 2n * retained + 1n;
    const left = shift > 0 ? scaled << BigInt(shift) : scaled;
    const right = shift < 0 ? half << BigInt(-shift) : half;
    return left > right || (left === right && (retained & 1n) !== 0n);
}
