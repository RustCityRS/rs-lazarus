// java.util.BitSet
export class BitSet {
    private words: Int32Array;

    // java.util.BitSet.<init>()V
    // java.util.BitSet.<init>(I)V
    constructor(nbits = 64) {
        if (nbits < 0) throw new RangeError('NegativeArraySizeException: nbits < 0: ' + nbits);
        this.words = new Int32Array(Math.max(1, ((nbits | 0) + 31) >>> 5));
    }

    // java.util.BitSet.get(I)Z
    get(bitIndex: number): boolean {
        if (bitIndex < 0) throw new RangeError('IndexOutOfBoundsException: bitIndex < 0: ' + bitIndex);
        const w = bitIndex >>> 5;
        return w < this.words.length && (this.words[w] & (1 << (bitIndex & 31))) !== 0;
    }

    // java.util.BitSet.set(I)V
    set(bitIndex: number): void {
        if (bitIndex < 0) throw new RangeError('IndexOutOfBoundsException: bitIndex < 0: ' + bitIndex);
        const w = bitIndex >>> 5;
        if (w >= this.words.length) {
            const grown = new Int32Array(Math.max(this.words.length * 2, w + 1));
            grown.set(this.words);
            this.words = grown;
        }
        this.words[w] |= 1 << (bitIndex & 31);
    }

    // java.util.BitSet.clear(I)V
    clear(bitIndex: number): void {
        if (bitIndex < 0) throw new RangeError('IndexOutOfBoundsException: bitIndex < 0: ' + bitIndex);
        const w = bitIndex >>> 5;
        if (w < this.words.length) this.words[w] &= ~(1 << (bitIndex & 31));
    }

    // java.util.BitSet.size()I
    size(): number {
        return (this.words.length << 5) | 0;
    }
}
