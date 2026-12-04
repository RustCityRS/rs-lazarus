import type { Runnable } from '../../lang/Runnable';
import type { Thread } from '../../lang/Thread';

// java.util.concurrent.ThreadFactory
export interface ThreadFactory {
    // java.util.concurrent.ThreadFactory.newThread(Ljava/lang/Runnable;)Ljava/lang/Thread;
    newThread(target: Runnable | null): Thread | null;
}
