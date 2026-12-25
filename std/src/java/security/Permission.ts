// java.security.Permission
export abstract class Permission {
    // java.security.Permission.<init>(Ljava/lang/String;)V
    protected constructor(protected permissionName: string | null = null) {
    }

    // java.security.Permission.getName()Ljava/lang/String;
    getName(): string | null {
        return this.permissionName;
    }
}
