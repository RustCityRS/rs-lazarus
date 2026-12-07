import { FilterOutputStream } from './FilterOutputStream';
import { UTFDataFormatException } from './UTFDataFormatException';

// java.io.DataOutputStream
export class DataOutputStream extends FilterOutputStream {
    // java.io.DataOutputStream.writeByte(I)V
    writeByte(value: number): void {
        this.write(value);
    }

    // java.io.DataOutputStream.writeShort(I)V
    writeShort(value: number): void {
        this.write(Int8Array.of(value >>> 8, value), 0, 2);
    }

    // java.io.DataOutputStream.writeInt(I)V
    writeInt(v: number): void {
        const buf = new Int8Array([
            (v >>> 24) & 0xff,
            (v >>> 16) & 0xff,
            (v >>> 8) & 0xff,
            v & 0xff,
        ]);
        this.write(buf, 0, 4);
    }

    // java.io.DataOutputStream.writeBoolean(Z)V
    writeBoolean(value: boolean): void {
        this.write(value ? 1 : 0);
    }

    // java.io.DataOutputStream.writeChar(I)V
    writeChar(value: number): void {
        this.writeShort(value);
    }

    // java.io.DataOutputStream.writeLong(J)V
    writeLong(v: bigint): void {
        this.writeInt(Number(BigInt.asIntN(32, v >> 32n)));
        this.writeInt(Number(BigInt.asIntN(32, v)));
    }

    // java.io.DataOutputStream.writeFloat(F)V
    writeFloat(v: number): void {
        const view = new DataView(new ArrayBuffer(4));
        view.setFloat32(0, v);
        this.writeInt(view.getInt32(0));
    }

    // java.io.DataOutputStream.writeDouble(D)V
    writeDouble(v: number): void {
        const view = new DataView(new ArrayBuffer(8));
        view.setFloat64(0, v);
        this.writeInt(view.getInt32(0));
        this.writeInt(view.getInt32(4));
    }

    // java.io.DataOutputStream.writeUTF(Ljava/lang/String;)V
    writeUTF(str: string): void {
        const out: number[] = [];
        for (let i = 0; i < str.length; i++) {
            const c = str.charCodeAt(i);
            if (c >= 0x0001 && c <= 0x007f) {
                out.push(c);
            } else if (c > 0x07ff) {
                out.push(0xe0 | ((c >> 12) & 0x0f), 0x80 | ((c >> 6) & 0x3f), 0x80 | (c & 0x3f));
            } else {
                out.push(0xc0 | ((c >> 6) & 0x1f), 0x80 | (c & 0x3f));
            }
        }
        if (out.length > 65535) {
            throw new UTFDataFormatException('encoded string too long: ' + out.length + ' bytes');
        }
        this.writeShort(out.length);
        this.write(Int8Array.from(out), 0, out.length);
    }
}
