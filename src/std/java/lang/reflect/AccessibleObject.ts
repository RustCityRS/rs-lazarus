// Copied by rs-lazarus from its std/src/java/lang/reflect/AccessibleObject.ts into the Old School
// RuneScape (rev 229) client (built 2025-02-11), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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
