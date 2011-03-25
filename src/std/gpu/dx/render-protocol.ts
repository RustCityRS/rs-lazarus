// Copied by rs-lazarus from its std/src/gpu/dx/render-protocol.ts into the RuneScape 2 (rev 641)
// client (built 2011-03-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { RenderCommand } from '../worker/connection';
import { jniGetField, jniSetField } from '../../jvm/jni';
import type { LightStruct, VertexElement } from '../../natives/jagdx/resources';

/** Messages outside the jagdx FIFO carry newly shared memory or an OffscreenCanvas, once per allocation. */
export type RenderMessage =
    | { t: RenderCommand.Attach; id: number; canvas: OffscreenCanvas; sizes: Int32Array; params: Int32Array | null; ack: Int32Array<SharedArrayBuffer> }
    | { t: RenderCommand.Reply; buffer: SharedArrayBuffer; ack: Int32Array<SharedArrayBuffer> };

/** D3DPRESENT_PARAMETERS fields consumed by jagdx's CreateDeviceContext, Reset and CreateAdditionalSwapChain. */
export function presentParameters(params: object | null, width: number, height: number): Int32Array | null {
    return params && Int32Array.of(
        jniGetField<number>(params, 'BackBufferWidth:I') || width,
        jniGetField<number>(params, 'BackBufferHeight:I') || height,
        jniGetField<number>(params, 'BackBufferFormat:I'),
        jniGetField<number>(params, 'MultiSampleType:I'),
    );
}

/** Windowed Direct3D fills the dimensions left at zero by the applet before returning to Java. */
export function returnBackBufferSize(params: object | null, values: Int32Array | null): void {
    if (params && values) {
        jniSetField(params, 'BackBufferWidth:I', values[0]);
        jniSetField(params, 'BackBufferHeight:I', values[1]);
    }
}

/** VertexElementCollection.addElement passes six Java ints for each entry in IDirect3DDevice._CreateVertexDeclaration. */
export function packVertexElements(elements: readonly VertexElement[]): Uint8Array {
    const words = new Int32Array(elements.length * 6);
    let at = 0;
    for (const { stream, offset, type, method, usage, usageIndex } of elements) {
        words[at++] = stream;
        words[at++] = offset;
        words[at++] = type;
        words[at++] = method;
        words[at++] = usage;
        words[at++] = usageIndex;
    }
    return new Uint8Array(words.buffer);
}

/** Reconstructs the complete VertexElementCollection captured when Java created the declaration. */
export function unpackVertexElements(bytes?: Uint8Array): VertexElement[] {
    const elements: VertexElement[] = [];
    if (!bytes) return elements;
    const words = new Int32Array(bytes.buffer, bytes.byteOffset, bytes.byteLength / 4);
    for (let at = 0; at < words.length; at += 6) {
        elements.push({ stream: words[at], offset: words[at + 1], type: words[at + 2], method: words[at + 3], usage: words[at + 4], usageIndex: words[at + 5] });
    }
    return elements;
}

/** IDirect3DDevice9::SetLight copies the D3DLIGHT9 colors, vectors and scalars when the call is issued. */
export function packLight(light: LightStruct, floats: Float32Array): void {
    floats.set(light.diffuse, 0);
    floats.set(light.specular, 4);
    floats.set(light.ambient, 8);
    floats.set(light.position, 12);
    floats.set(light.direction, 15);
    floats[18] = light.range;
    floats[19] = light.falloff;
    floats.set(light.attenuation, 20);
    floats[23] = light.theta;
    floats[24] = light.phi;
}

/** Restores the D3DLIGHT9 snapshot for the worker's IDirect3DDevice9::SetLight. */
export function unpackLight(light: LightStruct, type: number, bytes: Uint8Array): void {
    const floats = new Float32Array(bytes.buffer, bytes.byteOffset, 25);
    light.type = type;
    light.diffuse.set(floats.subarray(0, 4));
    light.specular.set(floats.subarray(4, 8));
    light.ambient.set(floats.subarray(8, 12));
    light.position.set(floats.subarray(12, 15));
    light.direction.set(floats.subarray(15, 18));
    light.range = floats[18];
    light.falloff = floats[19];
    light.attenuation.set(floats.subarray(20, 23));
    light.theta = floats[23];
    light.phi = floats[24];
}
