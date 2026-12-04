import type { PrivilegedAction } from './PrivilegedAction';
import { NullPointerException } from '../lang/NullPointerException';

// java.security.AccessController
export class AccessController {
    // java.security.AccessController.doPrivileged(Ljava/security/PrivilegedAction;)Ljava/lang/Object;
    static doPrivileged<T>(action: PrivilegedAction<T> | null): T {
        if (action === null) {
            throw new NullPointerException();
        }
        return action.run();
    }
}
