import type { Reference } from './Reference';

// java.lang.ref.ReferenceQueue
export class ReferenceQueue {
    // java.lang.ref.ReferenceQueue.poll()Ljava/lang/ref/Reference;
    poll(): Reference | null {
        return null;
    }

    // java.lang.ref.ReferenceQueue.remove(J)Ljava/lang/ref/Reference;
    remove(_timeout?: bigint): Reference | null {
        return null;
    }
}
