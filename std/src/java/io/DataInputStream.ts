import { FilterInputStream } from './FilterInputStream';
import { EOFException } from './EOFException';
import { IOException } from './IOException';

// java.io.DataInputStream
export class DataInputStream extends FilterInputStream {
    // java.io.DataInputStream.readFully([B)V
    // java.io.DataInputStream.readFully([BII)V
    async readFully(b: Int8Array | null, off = 0, len?: number): Promise<void> {
        if (b === null) {
            throw new TypeError('NullPointerException');
        }
        const target = len ?? b.length - off;
        let readTotal = 0;
        while (readTotal < target) {
            const n = await this.read(b, off + readTotal, target - readTotal);
            if (n < 0) {
                throw new IOException('EOF');
            }
            readTotal += n;
        }
    }

    // java.io.DataInputStream.readInt()I
    async readInt(): Promise<number> {
        const b0 = await this.read();
        const b1 = await this.read();
        const b2 = await this.read();
        const b3 = await this.read();
        if ((b0 | b1 | b2 | b3) < 0) {
            throw new IOException('EOF');
        }
        return ((b0 << 24) | (b1 << 16) | (b2 << 8) | b3) | 0;
    }

    // java.io.DataInputStream.readLine()Ljava/lang/String;
    async readLine(): Promise<string | null> {
        let out = '';
        while (true) {
            const c = await this.read();
            if (c === -1) {
                return out.length === 0 ? null : out;
            }
            if (c === 10) {
                return out;
            }
            if (c !== 13) {
                out += String.fromCharCode(c);
            }
        }
    }

    private async $u8(): Promise<number> {
        const b = await this.read();
        if (b < 0) {
            throw new EOFException();
        }
        return b & 0xff;
    }

    // java.io.DataInputStream.readBoolean()Z
    async readBoolean(): Promise<boolean> {
        return (await this.$u8()) !== 0;
    }

    // java.io.DataInputStream.readByte()B
    async readByte(): Promise<number> {
        return ((await this.$u8()) << 24) >> 24;
    }

    // java.io.DataInputStream.readUnsignedByte()I
    async readUnsignedByte(): Promise<number> {
        return this.$u8();
    }

    // java.io.DataInputStream.readShort()S
    async readShort(): Promise<number> {
        const hi = await this.$u8();
        return (((hi << 8) | (await this.$u8())) << 16) >> 16;
    }

    // java.io.DataInputStream.readUnsignedShort()I
    async readUnsignedShort(): Promise<number> {
        const hi = await this.$u8();
        return (hi << 8) | (await this.$u8());
    }

    // java.io.DataInputStream.readChar()C
    async readChar(): Promise<number> {
        return this.readUnsignedShort();
    }

    // java.io.DataInputStream.readLong()J
    async readLong(): Promise<bigint> {
        const hi = await this.readInt();
        const lo = await this.readInt();
        return BigInt.asIntN(64, (BigInt(hi) << 32n) | BigInt(lo >>> 0));
    }

    // java.io.DataInputStream.readFloat()F
    async readFloat(): Promise<number> {
        const view = new DataView(new ArrayBuffer(4));
        view.setInt32(0, await this.readInt());
        return view.getFloat32(0);
    }

    // java.io.DataInputStream.readDouble()D
    async readDouble(): Promise<number> {
        const view = new DataView(new ArrayBuffer(8));
        view.setInt32(0, await this.readInt());
        view.setInt32(4, await this.readInt());
        return view.getFloat64(0);
    }

    // java.io.DataInputStream.skipBytes(I)I
    async skipBytes(n: number): Promise<number> {
        let skipped = 0;
        while (skipped < n && (await this.read()) >= 0) {
            skipped++;
        }
        return skipped;
    }

    // java.io.DataInputStream.readUTF()Ljava/lang/String;
    async readUTF(): Promise<string> {
        const len = await this.readUnsignedShort();
        const bytes = new Int8Array(len);
        await this.readFully(bytes, 0, len);
        let out = '';
        for (let i = 0; i < len; ) {
            const a = bytes[i++] & 0xff;
            if (a < 0x80) {
                out += String.fromCharCode(a);
            } else if ((a & 0xe0) === 0xc0) {
                if (i >= len) throw new IOException('malformed input: partial character at end');
                out += String.fromCharCode(((a & 0x1f) << 6) | (bytes[i++] & 0x3f));
            } else if ((a & 0xf0) === 0xe0) {
                if (i + 1 >= len) throw new IOException('malformed input: partial character at end');
                const b = bytes[i++] & 0x3f;
                out += String.fromCharCode(((a & 0x0f) << 12) | (b << 6) | (bytes[i++] & 0x3f));
            } else {
                throw new IOException('malformed input around byte ' + (i - 1));
            }
        }
        return out;
    }
}
