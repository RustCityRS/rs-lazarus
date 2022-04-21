// Copied by rs-lazarus from its std/src/java/lang/reflect/Modifier.ts into the Old School RuneScape
// (rev 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// java.lang.reflect.Modifier
export class Modifier {
    static readonly PUBLIC = 0x00000001;
    static readonly PRIVATE = 0x00000002;
    static readonly PROTECTED = 0x00000004;
    static readonly STATIC = 0x00000008;
    static readonly FINAL = 0x00000010;
    static readonly SYNCHRONIZED = 0x00000020;
    static readonly VOLATILE = 0x00000040;
    static readonly TRANSIENT = 0x00000080;
    static readonly NATIVE = 0x00000100;
    static readonly INTERFACE = 0x00000200;
    static readonly ABSTRACT = 0x00000400;
    static readonly STRICT = 0x00000800;

    // java.lang.reflect.Modifier.isPublic(I)Z
    static isPublic(mod: number): boolean {
        return (mod & Modifier.PUBLIC) !== 0;
    }

    // java.lang.reflect.Modifier.isPrivate(I)Z
    static isPrivate(mod: number): boolean {
        return (mod & Modifier.PRIVATE) !== 0;
    }

    // java.lang.reflect.Modifier.isProtected(I)Z
    static isProtected(mod: number): boolean {
        return (mod & Modifier.PROTECTED) !== 0;
    }

    // java.lang.reflect.Modifier.isStatic(I)Z
    static isStatic(mod: number): boolean {
        return (mod & Modifier.STATIC) !== 0;
    }

    // java.lang.reflect.Modifier.isFinal(I)Z
    static isFinal(mod: number): boolean {
        return (mod & Modifier.FINAL) !== 0;
    }

    // java.lang.reflect.Modifier.isSynchronized(I)Z
    static isSynchronized(mod: number): boolean {
        return (mod & Modifier.SYNCHRONIZED) !== 0;
    }

    // java.lang.reflect.Modifier.isVolatile(I)Z
    static isVolatile(mod: number): boolean {
        return (mod & Modifier.VOLATILE) !== 0;
    }

    // java.lang.reflect.Modifier.isTransient(I)Z
    static isTransient(mod: number): boolean {
        return (mod & Modifier.TRANSIENT) !== 0;
    }

    // java.lang.reflect.Modifier.isNative(I)Z
    static isNative(mod: number): boolean {
        return (mod & Modifier.NATIVE) !== 0;
    }

    // java.lang.reflect.Modifier.isInterface(I)Z
    static isInterface(mod: number): boolean {
        return (mod & Modifier.INTERFACE) !== 0;
    }

    // java.lang.reflect.Modifier.isAbstract(I)Z
    static isAbstract(mod: number): boolean {
        return (mod & Modifier.ABSTRACT) !== 0;
    }

    // java.lang.reflect.Modifier.isStrict(I)Z
    static isStrict(mod: number): boolean {
        return (mod & Modifier.STRICT) !== 0;
    }
}
