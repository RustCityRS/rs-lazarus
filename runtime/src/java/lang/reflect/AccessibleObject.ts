// java.lang.reflect.AccessibleObject
export class AccessibleObject {
    // java.lang.reflect.AccessibleObject.override:Z
    private accessible = false;

    // java.lang.reflect.AccessibleObject.setAccessible(Z)V
    setAccessible(flag: boolean): void {
        this.accessible = flag;
    }

    // java.lang.reflect.AccessibleObject.isAccessible()Z
    isAccessible(): boolean {
        return this.accessible;
    }
}
