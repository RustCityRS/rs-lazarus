// Copied by rs-lazarus from its std/src/java/util/BitSet.ts into the Old School RuneScape (rev 234)
// client (built 2025-10-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.util.BitSet
export class BitSet {
    private words: Int32Array;

    // java.util.BitSet.<init>()V
    // java.util.BitSet.<init>(I)V
    constructor(nbits = 64) {
        if (nbits < 0) {
            throw new RangeError('NegativeArraySizeException: nbits < 0: ' + nbits);
        }
        this.words = new Int32Array(Math.max(1, ((nbits | 0) + 31) >>> 5));
    }

    // java.util.BitSet.get(I)Z
    get(bitIndex: number): boolean {
        if (bitIndex < 0) {
            throw new RangeError('IndexOutOfBoundsException: bitIndex < 0: ' + bitIndex);
        }
        const w = bitIndex >>> 5;
        return w < this.words.length && (this.words[w] & (1 << (bitIndex & 31))) !== 0;
    }

    // java.util.BitSet.set(I)V
    // java.util.BitSet.set(IZ)V
    // java.util.BitSet.set(II)V
    set(from: number, end?: number | boolean): void {
        if (end === false) {
            this.clear(from);
            return;
        }
        const to = typeof end === 'number' ? end : from + 1;
        if (from < 0 || to < from) {
            throw new RangeError('IndexOutOfBoundsException');
        }
        if (from === to) {
            return;
        }
        const first = from >>> 5;
        const last = (to - 1) >>> 5;
        if (last >= this.words.length) {
            const grown = new Int32Array(Math.max(this.words.length * 2, last + 1));
            grown.set(this.words);
            this.words = grown;
        }
        const firstMask = -1 << from;
        const lastMask = 0xffffffff >>> -to;
        if (first === last) {
            this.words[first] |= firstMask & lastMask;
        } else {
            this.words[first] |= firstMask;
            this.words.fill(-1, first + 1, last);
            this.words[last] |= lastMask;
        }
    }

    // java.util.BitSet.nextSetBit(I)I
    nextSetBit(from: number): number {
        return this.next(from, false);
    }

    // java.util.BitSet.nextClearBit(I)I
    nextClearBit(from: number): number {
        return this.next(from, true);
    }

    // Scans words for java.util.BitSet.nextSetBit(I)I and nextClearBit(I)I.
    private next(from: number, clear: boolean): number {
        if (from < 0) {
            throw new RangeError('IndexOutOfBoundsException');
        }
        let index = from >>> 5;
        let mask = -1 << from;
        while (index < this.words.length) {
            const bits = (clear ? ~this.words[index] : this.words[index]) & mask;
            if (bits) {
                return index * 32 + 31 - Math.clz32(bits & -bits);
            }
            index++;
            mask = -1;
        }
        return clear ? Math.max(from, index * 32) : -1;
    }

    // java.util.BitSet.clear(I)V
    clear(bitIndex: number): void {
        if (bitIndex < 0) {
            throw new RangeError('IndexOutOfBoundsException: bitIndex < 0: ' + bitIndex);
        }
        const w = bitIndex >>> 5;
        if (w < this.words.length) {
            this.words[w] &= ~(1 << (bitIndex & 31));
        }
    }

    // java.util.BitSet.size()I
    size(): number {
        return (this.words.length << 5) | 0;
    }
}
