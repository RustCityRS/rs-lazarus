// Copied by rs-lazarus from its std/src/jvm/sha256.ts into the Old School RuneScape (rev 208)
// client (built 2022-08-19), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// SHA-256 (FIPS 180-4), synchronous and host-independent so shader hashing runs in the browser.

const K256 = new Uint32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
    0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2
]);

const INITIAL = Uint32Array.of(0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
    0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19);

// The schedule is scratch space for one synchronous compression, shared across digest instances.
const schedule = new Uint32Array(64);

export class Sha256 {
    private readonly state = INITIAL.slice();
    private readonly tail = new Uint8Array(64);
    private readonly view = new DataView(this.tail.buffer);
    private size = 0;

    reset(): void {
        this.state.set(INITIAL);
        this.size = 0;
    }

    updateByte(value: number): void {
        this.tail[this.size++ & 63] = value;
        if ((this.size & 63) === 0) {
            this.compress(this.view, 0);
        }
    }

    update(bytes: Uint8Array | Int8Array, offset = 0, length = bytes.length): void {
        let pending = this.size & 63;
        this.size += length;
        if (pending !== 0) {
            const take = Math.min(64 - pending, length);
            this.tail.set(bytes.subarray(offset, offset + take), pending);
            pending += take;
            if (pending < 64) {
                return;
            }
            this.compress(this.view, 0);
            offset += take;
            length -= take;
        }
        if (length >= 64) {
            const source = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
            while (length >= 64) {
                this.compress(source, offset);
                offset += 64;
                length -= 64;
            }
        }
        if (length) {
            this.tail.set(bytes.subarray(offset, offset + length));
        }
    }

    digest(): Int8Array {
        const end = this.size & 63;
        this.tail[end] = 0x80;
        this.tail.fill(0, end + 1);
        if (end >= 56) {
            this.compress(this.view, 0);
            this.tail.fill(0, 0, 56);
        }
        this.view.setUint32(56, Math.floor(this.size / 0x20000000));
        this.view.setUint32(60, this.size * 8);
        this.compress(this.view, 0);
        const result = new Int8Array(32);
        const output = new DataView(result.buffer);
        for (let i = 0; i < 8; i++) {
            output.setUint32(i * 4, this.state[i]);
        }
        this.reset();
        return result;
    }

    private compress(source: DataView, offset: number): void {
        const state = this.state;
        const w = schedule;
        for (let i = 0; i < 16; i++) {
            w[i] = source.getUint32(offset + i * 4);
        }
        for (let i = 16; i < 64; i++) {
            const a = w[i - 15],
                b = w[i - 2];
            const s0 = ((a >>> 7) | (a << 25)) ^ ((a >>> 18) | (a << 14)) ^ (a >>> 3);
            const s1 = ((b >>> 17) | (b << 15)) ^ ((b >>> 19) | (b << 13)) ^ (b >>> 10);
            w[i] = (w[i - 16] + s0 + w[i - 7] + s1) | 0;
        }
        let a = state[0],
            b = state[1],
            c = state[2],
            d = state[3],
            e = state[4],
            f = state[5],
            g = state[6],
            h = state[7];
        for (let i = 0; i < 64; i++) {
            const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
            const ch = (e & f) ^ (~e & g);
            const t1 = (h + S1 + ch + K256[i] + w[i]) | 0;
            const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
            const maj = (a & b) ^ (a & c) ^ (b & c);
            const t2 = (S0 + maj) | 0;
            h = g;
            g = f;
            f = e;
            e = (d + t1) | 0;
            d = c;
            c = b;
            b = a;
            a = (t1 + t2) | 0;
        }
        state[0] = (state[0] + a) | 0;
        state[1] = (state[1] + b) | 0;
        state[2] = (state[2] + c) | 0;
        state[3] = (state[3] + d) | 0;
        state[4] = (state[4] + e) | 0;
        state[5] = (state[5] + f) | 0;
        state[6] = (state[6] + g) | 0;
        state[7] = (state[7] + h) | 0;
    }
}

export function sha256(data: Uint8Array): Int8Array {
    const digest = new Sha256();
    digest.update(data);
    return digest.digest();
}
