import { pageLink } from '../../web/page-link';
import { PrintStream } from '../io/PrintStream';
import { Runtime } from './Runtime';
import type { SecurityManager } from './SecurityManager';

// java.lang.System
export class System {
    // java.lang.System.out:Ljava/io/PrintStream;
    static readonly out: PrintStream = new PrintStream();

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

    private static readonly overrides = new Map<string, string>();

    // java.lang.System.setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;
    static setProperty(key: string | null, value: string | null): string | null {
        if (key === null || value === null) throw new TypeError('NullPointerException');
        const prev = System.getProperty(key);
        System.overrides.set(key, value);
        return prev;
    }

    // java.lang.System.getProperty(Ljava/lang/String;)Ljava/lang/String;
    static getProperty(key: string | null): string | null {
        if (key !== null) {
            const set = System.overrides.get(key);
            if (set !== undefined) return set;
        }
        const nav = typeof navigator !== 'undefined' ? navigator : undefined;
        switch (key) {
            case 'java.vendor':
                // a worker's navigator has no vendor; the page reports its own
                return nav?.vendor || pageLink()?.state.vendor || 'Sun Microsystems Inc.';
            case 'java.version':
                return '1.6.0';
            case 'os.name': {
                const raw = (nav?.platform || 'Windows').toLowerCase();
                if (raw.startsWith('mac')) return 'Mac OS X';
                if (raw.startsWith('linux')) return 'Linux';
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
    static runFinalization(): void {}

    /** Set by the JNI bridge (`jvm/jni.ts`) when the client has native methods. */
    static $loadHook: ((filename: string) => void) | null = null;

    // java.lang.System.load(Ljava/lang/String;)V
    static load(filename: string | null): void {
        // Loading a library file always succeeds here, as it would for the real DLL; whether a
        // native method then runs depends on the JNI bridge having that library's code.
        if (filename !== null) System.$loadHook?.(filename);
    }

    // java.lang.System.getSecurityManager()Ljava/lang/SecurityManager;
    static getSecurityManager(): SecurityManager | null {
        return null;
    }
}
