// Copied by rs-lazarus from its std/src/sun/misc/Unsafe.ts into the RuneScape 2 (rev 757) client
// (built 2013-04-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Class } from '../../java/lang/Class';
import { allocate, free, owns, scalarView } from '../../natives/memory';

// sun.misc.Unsafe
//
// Addresses arrive as numbers from locals the decompiler keeps as numbers (lazarus-ts
// address_locals.rs): a BigInt per vertex store costs V8 an allocation. Others are BigInts.
export class Unsafe {
    // sun.misc.Unsafe.theUnsafe:Lsun/misc/Unsafe;
    static readonly theUnsafe = new Unsafe();

    // sun.misc.Unsafe.allocateMemory(J)J
    allocateMemory(size: bigint): bigint {
        if (size < 0n || size > 0x7fffffffn) {
            throw new RangeError('Invalid allocation size');
        }
        return size === 0n ? 0n : allocate(Number(size));
    }

    // sun.misc.Unsafe.freeMemory(J)V
    freeMemory(address: bigint): void {
        free(address);
    }

    // sun.misc.Unsafe.putByte(JB)V
    putByte(address: bigint | number, value: number): void {
        const at = typeof address === 'number' ? address : Number(address);
        scalarView(at, 1).setInt8(at, value);
    }

    // sun.misc.Unsafe.putShort(JS)V
    putShort(address: bigint | number, value: number): void {
        const at = typeof address === 'number' ? address : Number(address);
        scalarView(at, 2).setInt16(at, value, true);
    }

    // sun.misc.Unsafe.putInt(JI)V
    putInt(address: bigint | number, value: number): void {
        const at = typeof address === 'number' ? address : Number(address);
        scalarView(at, 4).setInt32(at, value, true);
    }

    // sun.misc.Unsafe.getInt(J)I
    getInt(address: bigint | number): number {
        const at = typeof address === 'number' ? address : Number(address);
        return scalarView(at, 4).getInt32(at, true);
    }

    // sun.misc.Unsafe.putFloat(JF)V
    putFloat(address: bigint | number, value: number): void {
        const at = typeof address === 'number' ? address : Number(address);
        scalarView(at, 4).setFloat32(at, value, true);
    }

    /** Counted sun.misc.Unsafe.putFloat(JF)V stores at base + (long)(i * 4), in JVM order. */
    putFloatArray(base: bigint, values: Float32Array): void {
        if (values.length === 0) {
            return;
        }
        const at = Number(base);
        if (values.byteLength <= 0x80000000 && owns(at, values.byteLength)) {
            const memory = scalarView(at, 4);
            for (let i = 0; i < values.length; i++) {
                memory.setFloat32(at + i * 4, values[i], true);
            }
            return;
        }
        // The original may cross allocations, wrap its signed int offset or fail after writing a prefix.
        for (let i = 0; i < values.length; i++) {
            this.putFloat(BigInt.asIntN(64, base + BigInt(Math.imul(i, 4))), values[i]);
        }
    }
}

Class.registerFieldHook('sun.misc.Unsafe', 'theUnsafe', () => Unsafe.theUnsafe);
