// Copied by rs-lazarus from its std/src/java/security/AccessController.ts into the Old School
// RuneScape (rev 199) client (built 2021-08-10), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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
