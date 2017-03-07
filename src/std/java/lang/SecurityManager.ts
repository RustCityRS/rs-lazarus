// Copied by rs-lazarus from its std/src/java/lang/SecurityManager.ts into the Old School RuneScape
// (rev 138) client (built 2017-03-07), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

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
