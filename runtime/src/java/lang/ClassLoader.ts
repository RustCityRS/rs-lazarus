import type { Class } from './Class';

type ClassLookup = (name: string | null) => Class;
let lookupClass: ClassLookup | null = null;

export function registerClassLookup(fn: ClassLookup): void {
    lookupClass = fn;
}

// java.lang.ClassLoader
export class ClassLoader {
    // java.lang.ClassLoader.loadClass(Ljava/lang/String;)Ljava/lang/Class;
    loadClass(name: string | null): Class {
        if (!lookupClass) {
            throw new Error('ClassLoader not initialized');
        }
        return lookupClass(name);
    }
}
