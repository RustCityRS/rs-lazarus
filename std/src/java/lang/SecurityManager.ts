import type { Permission } from '../security/Permission';
import type { ThreadGroup } from './ThreadGroup';
import { Thread } from './Thread';
import { NullPointerException } from './NullPointerException';
import { SecurityException } from './SecurityException';

// java.lang.SecurityManager
export class SecurityManager {
    // java.lang.SecurityManager.getThreadGroup()Ljava/lang/ThreadGroup;
    getThreadGroup(): ThreadGroup {
        return Thread.currentThread().getThreadGroup();
    }

    // java.lang.SecurityManager.checkPermission(Ljava/security/Permission;)V
    checkPermission(permission: Permission | null): void {
        if (!permission) {
            throw new NullPointerException();
        }
        throw new SecurityException('Access denied: ' + permission.getName());
    }

    // java.lang.SecurityManager.checkExec(Ljava/lang/String;)V
    checkExec(_cmd: string | null): void {
    }
}
