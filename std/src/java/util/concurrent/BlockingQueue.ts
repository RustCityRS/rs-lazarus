import type { Queue } from '../Queue';

// java.util.concurrent.BlockingQueue
export interface BlockingQueue<T = unknown> extends Queue<T> {
    // java.util.concurrent.BlockingQueue.remainingCapacity()I
    remainingCapacity(): number;
}
