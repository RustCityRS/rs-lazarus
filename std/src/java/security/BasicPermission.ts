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
