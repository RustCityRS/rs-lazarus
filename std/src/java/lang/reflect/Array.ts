import { Byte } from '../Byte';
import { Boolean } from '../Boolean';
import { Character } from '../Character';
import { Short } from '../Short';
import { Integer } from '../Integer';
import { Long } from '../Long';
import { Float } from '../Float';
import { Double } from '../Double';
import { NullPointerException } from '../NullPointerException';
import { IllegalArgumentException } from '../IllegalArgumentException';
import { ArrayIndexOutOfBoundsException } from '../ArrayIndexOutOfBoundsException';

// java.lang.reflect.Array
export class Array {
    // java.lang.reflect.Array.getLength(Ljava/lang/Object;)I
    static getLength(array: unknown): number {
        if (array == null) {
            throw new NullPointerException();
        }
        if (globalThis.Array.isArray(array)) {
            return array.length;
        }
        if (ArrayBuffer.isView(array) && 'length' in array && typeof array.length === 'number') {
            return array.length;
        }
        throw new IllegalArgumentException('Argument is not an array');
    }

    // java.lang.reflect.Array.get(Ljava/lang/Object;I)Ljava/lang/Object;
    static get(array: unknown, index: number): unknown {
        const length = this.getLength(array);
        if (index < 0 || index >= length) {
            throw new ArrayIndexOutOfBoundsException();
        }
        if (array instanceof Int32Array) {
            return Integer.valueOf(array[index]);
        }
        if (array instanceof Int8Array) {
            return new Byte(array[index]);
        }
        if (array instanceof Uint8Array) {
            return Boolean.valueOf(array[index] !== 0);
        }
        if (array instanceof Uint16Array) {
            return new Character(array[index]);
        }
        if (array instanceof Int16Array) {
            return new Short(array[index]);
        }
        if (array instanceof BigInt64Array) {
            return new Long(array[index]);
        }
        if (array instanceof Float32Array) {
            return new Float(array[index]);
        }
        if (array instanceof Float64Array) {
            return new Double(array[index]);
        }
        if (globalThis.Array.isArray(array)) {
            return array[index];
        }
        throw new IllegalArgumentException('Argument is not a Java array');
    }
}
