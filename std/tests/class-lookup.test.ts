import { expect, test } from 'bun:test';
import { Class } from '../src/java/lang/Class';
import { ClassLoader } from '../src/java/lang/ClassLoader';
import { ClassNotFoundException } from '../src/java/lang/ClassNotFoundException';
import { Integer } from '../src/java/lang/Integer';

test('reflection resolves JAR and platform names and reports an absent optional class during lookup', () => {
    const loader = new ClassLoader();
    const missing = 'pkg.Algorithm$Mappings';
    Class.installClassPath(['client', 'pkg.Algorithm', 'java.lang.String', 'java.util.Map$Entry']);
    try {
        for (const name of ['client', 'pkg.Algorithm', 'java.lang.String', 'java.util.Map$Entry']) {
            expect(loader.loadClass(name)).toBe(Class.literal(name));
            expect(Class.forName(name)).toBe(loader.loadClass(name));
        }
        // Even a previously interned mirror does not place a class on the class path.
        Class.literal(missing);
        expect(() => loader.loadClass(missing)).toThrow(ClassNotFoundException);
        expect(() => Class.forName(missing)).toThrow(ClassNotFoundException);
        expect(Integer.TYPE).toBe(Class.literal('int'));
        expect(() => Class.forName('int')).toThrow(ClassNotFoundException);
        for (const name of ['[I', '[[I', '[Lpkg.Algorithm;', '[[Ljava.util.Map$Entry;']) {
            expect(Class.forName(name)).toBe(Class.literal(name));
            expect(() => loader.loadClass(name)).toThrow(ClassNotFoundException);
        }
        for (const name of ['[V', '[Lpkg.Algorithm$Mappings;', 'pkg/Algorithm']) {
            expect(() => Class.forName(name)).toThrow(ClassNotFoundException);
        }
    } finally {
        Class.installClassPath(null);
    }
});
