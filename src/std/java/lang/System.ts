// Copied by rs-lazarus from its std/src/java/lang/System.ts into the Old School RuneScape (rev 131)
// client (built 2017-01-18), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { pageLink } from '../../web/page-link';
import { ObjectOps, requireNonNull } from '../../jvm';
import { ArrayIndexOutOfBoundsException } from './ArrayIndexOutOfBoundsException';
import { ArrayStoreException } from './ArrayStoreException';
import { PrintStream } from '../io/PrintStream';
import { Runtime } from './Runtime';
import type { SecurityManager } from './SecurityManager';

// java.lang.System
export class System {
    // java.lang.System.out:Ljava/io/PrintStream;
    static readonly out: PrintStream = new PrintStream();
    // java.lang.System.err:Ljava/io/PrintStream;
    static readonly err = new PrintStream(null, true);
    private static readonly overrides = new Map<string, string>();
    /** Set by the JNI bridge (`jvm/jni.ts`) when the client has native methods. */
    static $loadHook: ((filename: string) => void) | null = null;

    // java.lang.System.getenv(Ljava/lang/String;)Ljava/lang/String;
    static getenv(_name: string | null): string | null {
        requireNonNull(_name);
        return null; // A page has no process environment.
    }

    // java.lang.System.identityHashCode(Ljava/lang/Object;)I
    static identityHashCode(value: unknown): number {
        return ObjectOps.identityHashCode(value);
    }

    // java.lang.System.arraycopy(Ljava/lang/Object;ILjava/lang/Object;II)V
    static arraycopy(src: unknown, from: number, dst: unknown, to: number, length: number): void {
        requireNonNull(src);
        requireNonNull(dst);
        const refs = Array.isArray(src) && Array.isArray(dst);
        const bytes = ArrayBuffer.isView(src) && ArrayBuffer.isView(dst)
            && !(src instanceof DataView) && src.constructor === dst.constructor;
        if (!refs && !bytes) {
            throw new ArrayStoreException();
        }
        const a = src as ArrayLike<unknown>;
        const b = dst as ArrayLike<unknown>;
        if (from < 0 || to < 0 || length < 0 || from > a.length - length || to > b.length - length) {
            throw new ArrayIndexOutOfBoundsException();
        }
        if (refs) {
            if (src === dst) {
                dst.copyWithin(to, from, from + length);
            } else {
                for (let i = 0; i < length; i++) {
                    dst[to + i] = src[from + i];
                }
            }
        } else {
            const source = src as Int8Array;
            const dest = dst as Int8Array;
            // Same-kind typed-array copies preserve raw float bits and overlapping storage.
            if (dest === source) {
                dest.copyWithin(to, from, from + length);
            } else {
                dest.set(from === 0 && length === source.length ? source : source.subarray(from, from + length), to);
            }
        }
    }

    // java.lang.System.currentTimeMillis()J
    static currentTimeMillis(): bigint {
        return BigInt(globalThis.Date.now());
    }

    // java.lang.System.nanoTime()J
    static nanoTime(): bigint {
        if (typeof performance !== 'undefined') {
            return BigInt(Math.round(performance.now() * 1_000_000));
        }
        return BigInt(globalThis.Date.now()) * 1_000_000n;
    }

    // java.lang.System.setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;
    static setProperty(key: string | null, value: string | null): string | null {
        if (key === null || value === null) {
            throw new TypeError('NullPointerException');
        }
        const prev = System.getProperty(key);
        System.overrides.set(key, value);
        return prev;
    }

    // java.lang.System.getProperty(Ljava/lang/String;)Ljava/lang/String;
    static getProperty(key: string | null): string | null {
        if (key !== null) {
            const set = System.overrides.get(key);
            if (set !== undefined) {
                return set;
            }
        }
        const nav = typeof navigator !== 'undefined' ? navigator : undefined;
        switch (key) {
            case 'java.vendor':
                // a worker's navigator has no vendor; the page reports its own
                return nav?.vendor || pageLink()?.state.vendor || 'Sun Microsystems Inc.';
            case 'java.version':
                // GameShell and the hardware-info block read the legacy 1.<major>.<minor>_<update> form.
                return '1.8.0_202';
            case 'os.name': {
                const raw = (nav?.platform || 'Windows').toLowerCase();
                if (raw.startsWith('mac')) {
                    return 'Mac OS X';
                }
                if (raw.startsWith('linux')) {
                    return 'Linux';
                }
                return 'Windows';
            }
            case 'os.arch':
                return 'x86';
            case 'os.version':
                return '5.1';
            case 'user.home':
                return '';
            default:
                return null;
        }
    }

    // java.lang.System.exit(I)V
    static exit(_status: number): void {
        // No-op in browser environment
    }

    // java.lang.System.gc()V
    static gc(): void {
        Runtime.getRuntime().gc();
    }

    // java.lang.System.runFinalization()V
    static runFinalization(): void {
    }

    // java.lang.System.load(Ljava/lang/String;)V
    static load(filename: string | null): void {
        // Loading a library file always succeeds here, as it would for the real DLL; whether a
        // native method then runs depends on the JNI bridge having that library's code.
        if (filename !== null) {
            System.$loadHook?.(filename);
        }
    }

    // java.lang.System.loadLibrary(Ljava/lang/String;)V
    static loadLibrary(libname: string | null): void {
        if (libname !== null) {
            System.$loadHook?.(libname);
        }
    }

    // java.lang.System.getSecurityManager()Ljava/lang/SecurityManager;
    static getSecurityManager(): SecurityManager | null {
        return null;
    }
}
