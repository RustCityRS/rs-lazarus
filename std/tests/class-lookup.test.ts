import { expect, test } from 'bun:test';
import { ObjectOps } from '../src/jvm';
import { Boolean as LangBoolean } from '../src/java/lang/Boolean';
import { Byte } from '../src/java/lang/Byte';
import { Character } from '../src/java/lang/Character';
import { Class } from '../src/java/lang/Class';
import { ClassLoader } from '../src/java/lang/ClassLoader';
import { ClassNotFoundException } from '../src/java/lang/ClassNotFoundException';
import { Double } from '../src/java/lang/Double';
import { Float } from '../src/java/lang/Float';
import { InstantiationException } from '../src/java/lang/InstantiationException';
import { Integer } from '../src/java/lang/Integer';
import { Long } from '../src/java/lang/Long';
import { NullPointerException } from '../src/java/lang/NullPointerException';
import { Short } from '../src/java/lang/Short';

test('Object.getClass returns the Java class literal for boxed preferences and strings', () => {
    const values = [
        ['Boolean', LangBoolean.valueOf(false)],
        ['Byte', new Byte(1)],
        ['Character', new Character(65)],
        ['Double', new Double(1.5)],
        ['Float', Float.valueOf(1.5)],
        ['Integer', Integer.valueOf(4)],
        ['Long', Long.valueOf(4n)],
        ['Short', Short.valueOf(1)],
        ['String', ''],
    ] as const;
    for (const [name, value] of values) {
        const actual = ObjectOps.getClass(value);
        expect(actual).toBe(Class.literal(`java.lang.${name}`));
        expect(Class.literal('java.io.Serializable').isAssignableFrom(actual)).toBe(true);
        expect(Class.literal('java.lang.Comparable').isAssignableFrom(actual)).toBe(true);
    }
    const number = Class.literal('java.lang.Number');
    expect(number.isAssignableFrom(ObjectOps.getClass(Integer.valueOf(4)))).toBe(true);
    expect(number.isAssignableFrom(ObjectOps.getClass('4'))).toBe(false);
    expect(Integer.TYPE.isAssignableFrom(ObjectOps.getClass(Integer.valueOf(4)))).toBe(false);
});

test('Class.newInstance constructs class literals through their declared no-argument constructor', () => {
    class Config {}
    const type = Class.literal('pkg.Config');
    Class.describe(Config, type.name, {
        constructors: [
            ['(I)V', () => { throw new Error('Wrong overload'); }],
            ['()V', () => new Config()],
        ],
    });
    expect(type.newInstance()).toBeInstanceOf(Config);
    expect(type.newInstance()).not.toBe(type.newInstance());

    const override = new Config();
    Class.register(type.name, () => override);
    expect(type.newInstance()).toBe(override);

    Class.describe(null, 'pkg.NeedsArgument', { constructors: [['(I)V', () => new Config()]] });
    expect(() => Class.literal('pkg.NeedsArgument').newInstance()).toThrow(InstantiationException);
    expect(() => Integer.TYPE.newInstance()).toThrow(InstantiationException);
});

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

test('Class.getResourceAsStream resolves root and package-relative JAR resources', () => {
    ClassLoader.registerResource('candy_bar_middle.gif', new Int8Array([71, 73, 70]));
    ClassLoader.registerResource('jagex3/loading/bar.gif', new Int8Array([1, 2]));

    expect(Class.literal('hg').getResourceAsStream('candy_bar_middle.gif')?.read()).toBe(71);
    expect(Class.literal('jagex3.loading.Screen').getResourceAsStream('/candy_bar_middle.gif')?.read()).toBe(71);
    expect(Class.literal('jagex3.loading.Screen').getResourceAsStream('bar.gif')?.read()).toBe(1);
    expect(Class.literal('jagex3.loading.Screen').getResourceAsStream('candy_bar_middle.gif')).toBeNull();
    expect(() => Class.literal('hg').getResourceAsStream(null)).toThrow(NullPointerException);
});
