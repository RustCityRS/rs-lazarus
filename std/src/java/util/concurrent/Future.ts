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
