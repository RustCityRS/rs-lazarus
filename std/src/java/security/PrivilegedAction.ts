// java.security.PrivilegedAction
export interface PrivilegedAction<T = unknown> {
    // java.security.PrivilegedAction.run()Ljava/lang/Object;
    run(): T;
}
