// Copied by rs-lazarus from its std/src/java/lang/Class.ts into the Old School RuneScape (rev 202)
// client (built 2021-11-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { prototypeImplements, requireNonNull } from '../../jvm';
import type { InputStream } from '../io/InputStream';
import { Package } from './Package';
import { Number as LangNumber } from './Number';
import { NoSuchFieldException } from './NoSuchFieldException';
import { ClassLoader, registerClassLookup } from './ClassLoader';
import { ClassNotFoundException } from './ClassNotFoundException';
import { InstantiationException } from './InstantiationException';
import { NoSuchMethodException } from './NoSuchMethodException';
import { Constructor, type ConstructorFactory } from './reflect/Constructor';
import { Field, type FieldEncoding, type FieldGetter } from './reflect/Field';
import { Method, type MethodHook } from './reflect/Method';
import { unboxReflectArg } from './reflect/unbox';

const DEFAULT_CLASS_LOADER = new ClassLoader();

/**
 * What reflection may ask about one of the client's own classes, emitted by the decompiler for the
 * classes it uses reflectively: the field list (JVM name, TypeScript property, descriptor), the
 * constructors (JVM descriptor and a factory taking the unboxed arguments) and where the class
 * sits in the hierarchy.
 */
export interface ClassInfo {
    readonly isEnum?: boolean;
    readonly superName?: string | null;
    readonly interfaces?: readonly string[];
    readonly fields?: readonly (readonly [name: string, prop: string, descriptor: string, encoding?: FieldEncoding, modifiers?: number])[];
    readonly constructors?: readonly (readonly [descriptor: string, make: ConstructorFactory])[];
    /**
     * Methods the client looks up by name (Class.getDeclaredMethod / getMethod with a constant name):
     * JVM name, descriptor, and a call of the decompiled method (the target is null for a static).
     */
    readonly methods?: readonly (readonly [name: string, descriptor: string, call: (target: unknown, args: unknown[]) => unknown, modifiers?: number])[];
}

function reflectedField(owner: string, [name, prop, descriptor, encoding, modifiers]: NonNullable<ClassInfo['fields']>[number]): Field {
    return new Field(owner, name, undefined, prop, descriptor, encoding, modifiers);
}

/** Creates a java.lang.reflect.Method from the generated JVM method table. */
function reflectedMethod(owner: string, [name, descriptor, call, modifiers]: NonNullable<ClassInfo['methods']>[number]): Method {
    const primitives = primitiveParameters(descriptor);
    return new Method(owner, name, (target, args) => {
        const values = (args ?? []).map((arg, i) => primitives[i] ? unboxReflectArg(arg) : arg);
        return call(target, values);
    }, descriptor, modifiers);
}

/** Which parameters of a method descriptor are primitives (reflection passes those boxed). */
function primitiveParameters(descriptor: string): boolean[] {
    const out: boolean[] = [];
    for (let i = 1; i < descriptor.length && descriptor[i] !== ')'; i++) {
        let array = false;
        while (descriptor[i] === '[') {
            array = true;
            i++;
        }
        if (descriptor[i] === 'L') i = descriptor.indexOf(';', i);
        out.push(!array && descriptor[i] !== ';');
    }
    return out;
}

const PRIMITIVE_DESCRIPTORS: Record<string, string> = {
    boolean: 'Z',
    byte: 'B',
    char: 'C',
    short: 'S',
    int: 'I',
    long: 'J',
    float: 'F',
    double: 'D',
};

/** The JVM descriptor of a constructor taking these parameter types. */
function constructorDescriptor(parameterTypes: Array<Class | null> | null): string {
    const params = (parameterTypes ?? []).map((c) => {
        const name = c === null ? 'java.lang.Object' : c.name;
        const primitive = PRIMITIVE_DESCRIPTORS[name];
        if (primitive !== undefined) return primitive;
        const internal = name.split('.').join('/');
        return name.startsWith('[') ? internal : `L${internal};`;
    });
    return `(${params.join('')})V`;
}

// java.lang.Class
export class Class {
    private static classPath: Set<string> | null = null;
    private static readonly cache = new Map<string, Class>();
    private static readonly factories = new Map<string, () => unknown>();
    private static readonly methodHooks = new Map<string, MethodHook>();
    private static readonly fieldHooks = new Map<string, FieldGetter>();
    private static readonly described = new Map<string, ClassInfo>();
    private static readonly namesByCtor = new WeakMap<object, string>();
    /** The classes of objects whose class reflection never describes, one per JS constructor. */
    private static readonly undescribed = new WeakMap<object, Class>();
    // java.lang.Class.name:Ljava/lang/String;
    public readonly name: string;
    /** The prototype of this class's objects, once getClass has seen one: it carries their interface marks. */
    private instancePrototype: object | null = null;
    private enumConstants?: unknown[];

    // Creates a java.lang.Class mirror from its registered name.
    constructor(name: string) {
        this.name = name;
    }

    // Installs the binary names available to this client's class loader before client code runs.
    static installClassPath(names: readonly string[] | null): void {
        Class.classPath = names === null ? null : new Set(names);
    }

    // Registers the generated constructor used by java.lang.Class.newInstance()Ljava/lang/Object;.
    static register(name: string, factory: () => unknown): void {
        Class.factories.set(name, factory);
    }

    // Registers a host implementation for java.lang.reflect.Method.invoke.
    static registerMethodHook(className: string, methodName: string, hook: MethodHook): void {
        Class.methodHooks.set(`${className}#${methodName}`, hook);
    }

    // Registers a host accessor for java.lang.reflect.Field.get.
    static registerFieldHook(className: string, fieldName: string, getter: FieldGetter): void {
        Class.fieldHooks.set(`${className}#${fieldName}`, getter);
    }

    /** Called from a decompiled class's static block; `name` is its binary name (e.g. `sf`). */
    static describe(ctor: object | null, name: string, info: ClassInfo): void {
        Class.described.set(name, info);
        if (ctor !== null) {
            Class.namesByCtor.set(ctor, name);
        }
    }

    /** The binary name of an object's class: the described JVM name, else the JS constructor's. */
    static nameOf(obj: object): string {
        const ctor = (obj as { constructor?: { name?: string } }).constructor;
        if (ctor !== undefined) {
            const described = Class.namesByCtor.get(ctor);
            if (described !== undefined) {
                return described;
            }
            if (ctor.name) {
                return ctor.name;
            }
        }
        return typeof obj;
    }

    /**
     * An object's class (Object.getClass): the described class of its JVM name, else one for its JS constructor.
     * Either remembers the objects' prototype, which says what interfaces they implement (isAssignableFrom).
     */
    static of(obj: object): Class {
        const ctor = (obj as { constructor?: object }).constructor;
        if (ctor === undefined) {
            return Class.literal(typeof obj);
        }
        const described = Class.namesByCtor.get(ctor);
        let cls: Class | undefined;
        if (described !== undefined) {
            cls = Class.literal(described);
        } else {
            cls = Class.undescribed.get(ctor);
            if (cls === undefined) {
                cls = new Class(Class.nameOf(obj));
                Class.undescribed.set(ctor, cls);
            }
        }
        cls.instancePrototype ??= Object.getPrototypeOf(obj) as object;
        return cls;
    }

    // Returns the class mirror for a resolved JVM type, including primitive TYPE fields and ldc literals.
    static literal(name: string): Class {
        let cls = Class.cache.get(name);
        if (!cls) {
            cls = new Class(name);
            Class.cache.set(name, cls);
        }
        return cls;
    }

    // java.lang.Class.forName(Ljava/lang/String;)Ljava/lang/Class;
    static forName(name: string | null): Class {
        const key = requireNonNull(name);
        let component = key;
        if (key.startsWith('[')) {
            let dimensions = 1;
            while (key[dimensions] === '[') {
                dimensions++;
            }
            if (dimensions > 255) {
                throw new ClassNotFoundException(key);
            }
            const element = key.slice(dimensions);
            if (element.length === 1 && 'ZBCSIJFD'.includes(element)) {
                return Class.literal(key);
            }
            if (!element.startsWith('L') || !element.endsWith(';')) {
                throw new ClassNotFoundException(key);
            }
            component = element.slice(1, -1);
        }
        if (PRIMITIVE_NAMES.has(component) || !component || component.includes('/') ||
            (Class.classPath !== null && !Class.classPath.has(component) &&
                !Class.described.has(component) && !Class.factories.has(component))) {
            throw new ClassNotFoundException(key);
        }
        return Class.literal(key);
    }

    // Walks the described superclasses and interfaces used by java.lang.Class public-member lookup.
    private lineage(): Class[] {
        const classes: Class[] = [], todo = [this.name], seen = new Set<string>();
        while (todo.length) {
            const name = todo.pop()!;
            if (seen.has(name)) {
                continue;
            }
            seen.add(name);
            classes.push(Class.literal(name));
            const info = Class.described.get(name);
            if (info?.superName) {
                todo.push(info.superName);
            }
            if (info?.interfaces) {
                todo.push(...info.interfaces);
            }
        }
        return classes;
    }

    // java.lang.Class.isPrimitive()Z
    isPrimitive(): boolean {
        return PRIMITIVE_NAMES.has(this.name);
    }

    // java.lang.Class.isArray()Z
    isArray(): boolean {
        return this.name.startsWith('[');
    }

    // java.lang.Class.getEnumConstants()[Ljava/lang/Object;
    getEnumConstants(): unknown[] | null {
        if (!this.enumConstants) {
            const info = Class.described.get(this.name);
            if (!info?.isEnum) {
                return null;
            }
            const values = info.methods?.find(([name, desc]) => name === 'values' && desc.startsWith('()['));
            if (!values) {
                return null;
            }
            this.enumConstants = values[2](null, []) as unknown[];
        }
        return this.enumConstants.slice();
    }

    // java.lang.Class.getPackage()Ljava/lang/Package;
    getPackage(): Package | null {
        const cut = this.name.lastIndexOf('.');
        return cut < 0 || this.isArray() ? null : new Package(this.name.slice(0, cut));
    }

    // java.lang.Class.getFields()[Ljava/lang/reflect/Field;
    getFields(): Field[] {
        return this.lineage().flatMap(cls => cls.getDeclaredFields().filter((f): f is Field => f !== null && (f.getModifiers() & 1) !== 0));
    }

    // java.lang.Class.getField(Ljava/lang/String;)Ljava/lang/reflect/Field;
    getField(name: string | null): Field {
        const key = requireNonNull(name);
        const field = this.getFields().find(f => f.name === key);
        if (!field) {
            throw new NoSuchFieldException(key);
        }
        return field;
    }

    // java.lang.Class.getMethods()[Ljava/lang/reflect/Method;
    getMethods(): Method[] {
        return this.lineage().flatMap(cls => cls.getDeclaredMethods().filter(m => (m.getModifiers() & 1) !== 0));
    }

    // java.lang.Class.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }

    // java.lang.Class.desiredAssertionStatus()Z
    desiredAssertionStatus(): boolean {
        return false;
    }

    // java.lang.Class.getDeclaredMethods()[Ljava/lang/reflect/Method;
    getDeclaredMethods(): Method[] {
        const methods = Class.described.get(this.name)?.methods ?? [];
        return methods.map(method => reflectedMethod(this.name, method));
    }

    // java.lang.Class.getClassLoader()Ljava/lang/ClassLoader;
    getClassLoader(): ClassLoader | null {
        // An array has its component's defining loader. Bootstrap classes and primitives
        // have a null loader, which the client's reflection checks use to identify them.
        const component = this.name.replace(/^\[+/, '');
        const name = component.startsWith('L') && component.endsWith(';') ? component.slice(1, -1) : component;
        if (PRIMITIVE_NAMES.has(name) || (this.name.startsWith('[') && name.length === 1)
            || /^(java|javax|sun)\./.test(name)) {
            return null;
        }
        return DEFAULT_CLASS_LOADER;
    }

    // java.lang.Class.newInstance()Ljava/lang/Object;
    newInstance(): unknown {
        const factory = Class.factories.get(this.name);
        if (factory !== undefined) {
            return factory();
        }
        const constructor = Class.described.get(this.name)?.constructors?.find(([descriptor]) => descriptor === '()V');
        if (constructor === undefined) {
            throw new InstantiationException(this.name);
        }
        return constructor[1]([]);
    }

    // java.lang.Class.getMethod(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;
    getMethod(name: string | null, parameterTypes?: Array<Class | null> | null): Method | null {
        const m = requireNonNull(name);
        const hook = Class.methodHooks.get(`${this.name}#${m}`);
        if (hook === undefined) {
            const params = parameterTypes === undefined ? null : constructorDescriptor(parameterTypes).slice(0, -1);
            const described = Class.described.get(this.name)?.methods?.find(([n, d]) => n === m && (params === null || d.startsWith(params)));
            if (described !== undefined) {
                return reflectedMethod(this.name, described);
            }
        }
        return new Method(this.name, m, hook);
    }

    // java.lang.Class.getDeclaredMethod(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;
    getDeclaredMethod(name: string | null, parameterTypes?: Array<Class | null> | null): Method | null {
        return this.getMethod(name, parameterTypes);
    }

    // java.lang.Class.getDeclaredField(Ljava/lang/String;)Ljava/lang/reflect/Field;
    getDeclaredField(name: string | null): Field | null {
        const f = requireNonNull(name);
        const hook = Class.fieldHooks.get(`${this.name}#${f}`);
        if (hook === undefined) {
            const field = Class.described.get(this.name)?.fields?.find(([n]) => n === f);
            if (field !== undefined) {
                return reflectedField(this.name, field);
            }
        }
        return new Field(this.name, f, hook);
    }

    // java.lang.Class.getDeclaredFields()[Ljava/lang/reflect/Field;
    getDeclaredFields(): Array<Field | null> {
        // Only the client's described classes have field lists (see Class.describe).
        const fields = Class.described.get(this.name)?.fields ?? [];
        return fields.map((field) => reflectedField(this.name, field));
    }

    // java.lang.Class.getDeclaredConstructor([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;
    getDeclaredConstructor(parameterTypes: Array<Class | null> | null): Constructor | null {
        const descriptor = constructorDescriptor(parameterTypes);
        const described = Class.described.get(this.name)?.constructors?.find(([d]) => d === descriptor);
        if (described !== undefined) {
            return new Constructor(described[1]);
        }
        const factory = Class.factories.get(this.name);
        if (factory !== undefined && descriptor === '()V') {
            return new Constructor(() => factory());
        }
        throw new NoSuchMethodException(`${this.name}.<init>${descriptor}`);
    }

    // java.lang.Class.getConstructor([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;
    getConstructor(parameterTypes: Array<Class | null> | null): Constructor | null {
        return this.getDeclaredConstructor(parameterTypes);
    }

    // java.lang.Class.isAssignableFrom(Ljava/lang/Class;)Z
    isAssignableFrom(cls: Class | null): boolean {
        const other = requireNonNull(cls);
        if (other === this || other.name === this.name) {
            return true;
        }
        if (PRIMITIVE_NAMES.has(other.name)) {
            return false;
        }
        if (this.name === 'java.lang.Object') {
            return true;
        }
        // Walk what is described of the other class's supertypes.
        const seen = new Set<string>();
        const queue = [other.name];
        while (queue.length > 0) {
            const name = queue.pop()!;
            if (name === this.name) {
                return true;
            }
            if (seen.has(name)) {
                continue;
            }
            seen.add(name);
            const info = Class.described.get(name);
            if (info === undefined) {
                continue;
            }
            if (info.superName) {
                queue.push(info.superName);
            }
            if (info.interfaces) {
                queue.push(...info.interfaces);
            }
        }
        // An interface the class implements, as its objects' prototype is marked: what the bytecode's own instanceof
        // tests. Most classes are not described (SceneTile.getAnimable filters scenery by the LocObject interface).
        return other.instancePrototype !== null && prototypeImplements(other.instancePrototype, this.name);
    }

    // java.lang.Class.getResourceAsStream(Ljava/lang/String;)Ljava/io/InputStream;
    getResourceAsStream(name: string | null): InputStream | null {
        const key = requireNonNull(name);
        let resolved: string;
        if (key.startsWith('/')) {
            resolved = key.slice(1);
        } else {
            const component = this.name.replace(/^\[+/, '');
            const base = component.startsWith('L') && component.endsWith(';') ? component.slice(1, -1) : component;
            const dot = base.lastIndexOf('.');
            resolved = dot < 0 ? key : `${base.slice(0, dot).split('.').join('/')}/${key}`;
        }
        return DEFAULT_CLASS_LOADER.getResourceAsStream(resolved);
    }
}

const PRIMITIVE_NAMES = new Set(['boolean', 'byte', 'char', 'short', 'int', 'long', 'float', 'double', 'void']);

Class.describe(LangNumber, 'java.lang.Number', {
    superName: 'java.lang.Object',
    interfaces: ['java.io.Serializable'],
});
Class.describe(null, 'java.lang.String', {
    superName: 'java.lang.Object',
    interfaces: ['java.io.Serializable', 'java.lang.Comparable', 'java.lang.CharSequence'],
});

registerClassLookup((name) => Class.forName(name));
