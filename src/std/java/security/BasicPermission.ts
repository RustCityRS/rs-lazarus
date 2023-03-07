// Copied by rs-lazarus from its std/src/java/security/BasicPermission.ts into the Old School
// RuneScape (rev 212) client (built 2023-03-07), decompiled to TypeScript on 2026-12-25. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Permission } from './Permission';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NullPointerException } from '../lang/NullPointerException';

// java.security.BasicPermission
export abstract class BasicPermission extends Permission {
    // java.security.BasicPermission.<init>(Ljava/lang/String;)V
    // java.security.BasicPermission.<init>(Ljava/lang/String;Ljava/lang/String;)V
    protected constructor(name?: string | null, actions?: string | null) {
        super();
        if (name !== undefined) {
            this.$jdkInit(name, actions);
        }
    }

    // java.security.BasicPermission.<init>(Ljava/lang/String;)V
    // java.security.BasicPermission.<init>(Ljava/lang/String;Ljava/lang/String;)V
    $jdkInit(name: string | null, _actions?: string | null): void {
        if (name === null) {
            throw new NullPointerException();
        }
        if (!name.length) {
            throw new IllegalArgumentException('name cannot be empty');
        }
        this.permissionName = name;
    }
}
