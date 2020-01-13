// Copied by rs-lazarus from its std/src/java/util/concurrent/Future.ts into the Old School
// RuneScape (rev 188) client (built 2020-01-13), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { interfaceToken } from '../../../jvm';
// java.util.concurrent.Future
export interface Future<T = unknown> {
    // java.util.concurrent.Future.get()Ljava/lang/Object;
    get(): Promise<T>;

    // java.util.concurrent.Future.cancel(Z)Z
    cancel(interrupt: boolean): boolean;

    // java.util.concurrent.Future.isDone()Z
    isDone(): boolean;

    // java.util.concurrent.Future.isCancelled()Z
    isCancelled(): boolean;
}

// Runtime identity of java.util.concurrent.Future.
export const Future = interfaceToken<Future>('java/util/concurrent/Future');
