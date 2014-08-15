// Copied by rs-lazarus from its std/src/natives/peers.ts into the RuneScape 3 (rev 819) client
// (built 2014-08-15), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Native objects behind jaclib peers, for the libraries implemented in TypeScript.
//
// A jaclib Peer holds a PeerReference whose `peer` long is the native object's handle. jagdx's
// interfaces are COM objects (IUnknown: reference counted, released through
// IUnknownReference.releasePeer); its plain structs and buffers (D3DLIGHT, GeometryBuffer,
// PixelBuffer, VertexElementCollection) are NativeHeapPeers, freed through
// NativeHeapPeerReference.releasePeer. Both kinds of handle live in one table here.

import { jniCallMethod, jniGetField } from '../jvm/jni';

/** A native object behind a peer handle. */
export interface NativeObject {
    /** COM reference count; plain native objects ignore it. */
    refs?: number;
    /** Set when the object goes (released or freed): a peer still holding it no longer resolves to it. */
    gone?: boolean;
    /** Called when the object goes: its last COM reference is released, or it is freed. */
    dispose?(): void;
}

// The native object attachPeer gave a Java peer, kept on the peer itself, so that natives resolve their
// receiver and arguments with one property read rather than the peer's PeerReference fields (jagdx's
// device natives run several times per draw, thousands of times a frame).
const ATTACHED = Symbol('jaclib native object');
type Attached = { [ATTACHED]?: NativeObject };

const objects = new Map<bigint, NativeObject>();
let nextHandle = 0x1000n;

/** Registers a native object (with one COM reference) and returns its handle. */
export function createPeer(object: NativeObject): bigint {
    const handle = nextHandle++;
    object.refs = 1;
    objects.set(handle, object);
    return handle;
}

/** The native object behind `handle`, or null. */
export function peerObject<T extends NativeObject>(handle: bigint): T | null {
    return (objects.get(handle) as T | undefined) ?? null;
}

/** The handle a jaclib Peer holds (0 when it has none). */
export function handleOf(peer: object | null): bigint {
    if (peer === null) return 0n;
    const reference = jniGetField<object | null>(peer, 'reference:Ljaclib/peer/PeerReference;');
    return reference === null ? 0n : jniGetField<bigint>(reference, 'peer:J');
}

/** The native object a jaclib Peer stands for, or null. */
export function nativeOf<T extends NativeObject>(peer: object | bigint | null): T | null {
    if (peer === null) return null;
    if (typeof peer === 'bigint') return peerObject<T>(peer);
    const attached = (peer as Attached)[ATTACHED];
    if (attached !== undefined && attached.gone !== true) return attached as T;
    return peerObject<T>(handleOf(peer));
}

/** Gives a jaclib Peer a native object (PeerReference.setPeer releases the one it had). */
export function attachPeer(peer: object, object: NativeObject): bigint {
    const handle = createPeer(object);
    const reference = jniGetField<object>(peer, 'reference:Ljaclib/peer/PeerReference;');
    jniCallMethod(reference, 'setPeer(J)V', handle);
    (peer as Attached)[ATTACHED] = object;
    return handle;
}

/** IUnknown.AddRef: the new reference count. */
export function addRef(handle: bigint): bigint {
    const object = objects.get(handle);
    if (object === undefined) return 0n;
    object.refs = (object.refs ?? 0) + 1;
    return BigInt(object.refs);
}

/** IUnknown.Release: the remaining reference count; the object goes at zero. */
export function release(handle: bigint): bigint {
    const object = objects.get(handle);
    if (object === undefined) return 0n;
    object.refs = (object.refs ?? 1) - 1;
    if (object.refs > 0) return BigInt(object.refs);
    objects.delete(handle);
    object.gone = true;
    object.dispose?.();
    return 0n;
}

/** Frees a plain native object whatever its count. */
export function free(handle: bigint): void {
    const object = objects.get(handle);
    if (object === undefined) return;
    objects.delete(handle);
    object.gone = true;
    object.dispose?.();
}
