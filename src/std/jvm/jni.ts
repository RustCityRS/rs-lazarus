// Copied by rs-lazarus from its std/src/jvm/jni.ts into the RuneScape 3 (rev 866) client (built
// 2016-03-01), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// JNI bridge between decompiled `native` methods and the native libraries the runtime provides:
// C compiled to WebAssembly, or TypeScript.
//
// Each native method body calls `JniMethod.invoke`. Its symbol is looked up in the libraries the
// client has loaded with System.load or Runtime.load0, among those the runtime has code for
// (`JniLibrary.load`, `registerScriptLibrary`). A script library is a table of TypeScript
// functions keyed by `owner.name(descriptor)`, called with the receiver and the Java arguments as
// the decompiled code holds them. A WebAssembly library with a binding (`bindJniLibrary`, from the generated `$jni.ts`)
// names everything after itself, and the binding says which of its exports each of this client's
// natives is. Any other library is searched by JNI name (`Java_<class>_<method>`, then the long
// overloaded form). A symbol nobody provides throws UnsatisfiedLinkError at the call, as on a JVM.
//
// The C side (`std/csrc/jni/jni_host.c`) calls back into the host imports below for every
// JNIEnv function. A jobject is a handle into the tables here: local handles live for one native
// call, global ones until DeleteGlobalRef. Fields and methods are resolved by JVM name and
// descriptor through the tables decompiled classes register with `registerJniClass`, after a
// bound library's own name for a member is turned into this client's (obfuscated) JVM name.

import { ArrayIndexOutOfBoundsException } from '../java/lang/ArrayIndexOutOfBoundsException';
import { wasmBytes } from './wasmAsset';
import { Class } from '../java/lang/Class';
import { Error as JavaError } from '../java/lang/Error';
import { IllegalArgumentException } from '../java/lang/IllegalArgumentException';
import { IllegalStateException } from '../java/lang/IllegalStateException';
import { NullPointerException } from '../java/lang/NullPointerException';
import { OutOfMemoryError } from '../java/lang/OutOfMemoryError';
import { RuntimeException } from '../java/lang/RuntimeException';
import { System } from '../java/lang/System';
import { ObjectOps } from '.';

/** A method name for native callers; the tuple form lists the parameters the decompiler kept. */
export type JniMethodName = string | readonly [string, readonly number[]];

/**
 * A field's property. The tuple form is a field the decompiler stores decoded (the obfuscator kept
 * it multiplied): native code reads `value * encoder` and its writes are stored times `decoder`,
 * so it sees the field's original JVM bits.
 */
export type JniFieldName =
    | string
    | readonly [prop: string, encoder: number, decoder: number]
    | readonly [prop: string, encoder: bigint, decoder: bigint];

/** The members of one class that native code may reach, keyed by JVM name and descriptor. */
export interface JniClassInfo {
    /** `name:descriptor` -> property, e.g. `'nativeid:J': 'nativeid'`. */
    readonly fields?: Readonly<Record<string, JniFieldName>>;
    /** `name(params)ret` -> method, e.g. `'WA(S)Z': 'askForTexture'`. */
    readonly methods?: Readonly<Record<string, JniMethodName>>;
    readonly staticFields?: Readonly<Record<string, JniFieldName>>;
    readonly staticMethods?: Readonly<Record<string, JniMethodName>>;
}

/** An int or long times a field's encoder or decoder; any other value, or no factor, unchanged. */
function scaleField(value: unknown, factor: number | bigint | undefined): unknown {
    if (typeof value === 'number' && typeof factor === 'number') return Math.imul(value, factor);
    if (typeof value === 'bigint' && typeof factor === 'bigint') return BigInt.asIntN(64, value * factor);
    return value;
}

interface RegisteredClass {
    readonly name: string;
    readonly info: JniClassInfo;
}

const registered = new WeakMap<object, RegisteredClass>();
const classesByName = new Map<string, object>();

/** Called from a decompiled class's static block; `name` is its JVM internal name. */
export function registerJniClass(ctor: object, name: string, info: JniClassInfo): void {
    registered.set(ctor, { name, info });
    classesByName.set(name, ctor);
}

/** A class native code asked for by name that the client does not define (e.g. an exception). */
class ClassToken {
    constructor(readonly name: string) {
    }
}

function classNameOf(cls: unknown): string {
    if (cls instanceof ClassToken) return cls.name;
    if (typeof cls === 'function') return registered.get(cls)?.name ?? cls.name;
    return String(cls);
}

// ---- Handles -------------------------------------------------------------------------------

const GLOBAL = 0x40000000;
const locals: unknown[] = [null];
const globals: unknown[] = [null];
const freeGlobals: number[] = [];

function local(value: unknown): number {
    if (value === null || value === undefined) return 0;
    locals.push(value);
    return locals.length - 1;
}

/** The object behind a jobject handle (null for 0). */
export function jniObject(handle: number): unknown {
    if (handle === 0) return null;
    if ((handle & GLOBAL) !== 0) return globals[handle & ~GLOBAL] ?? null;
    return locals[handle] ?? null;
}

function newGlobal(value: unknown): number {
    if (value === null || value === undefined) return 0;
    const slot = freeGlobals.pop() ?? globals.length;
    globals[slot] = value;
    return slot | GLOBAL;
}

function deleteGlobal(handle: number): void {
    if ((handle & GLOBAL) === 0) return;
    const slot = handle & ~GLOBAL;
    if (slot > 0 && slot < globals.length && globals[slot] !== null) {
        globals[slot] = null;
        freeGlobals.push(slot);
    }
}

function deleteLocal(handle: number): void {
    if (handle > 0 && (handle & GLOBAL) === 0 && handle < locals.length) locals[handle] = null;
}

// ---- Pending exception ---------------------------------------------------------------------

let pending: unknown = null;
let hasPending = false;

function setPending(error: unknown): void {
    if (!hasPending) {
        pending = error;
        hasPending = true;
    }
}

function rethrowPending(): void {
    if (hasPending) {
        const error = pending;
        pending = null;
        hasPending = false;
        throw error;
    }
}

const THROWABLES: Record<string, new (message?: string | null) => unknown> = {
    'java/lang/RuntimeException': RuntimeException,
    'java/lang/IllegalStateException': IllegalStateException,
    'java/lang/IllegalArgumentException': IllegalArgumentException,
    'java/lang/NullPointerException': NullPointerException,
    'java/lang/ArrayIndexOutOfBoundsException': ArrayIndexOutOfBoundsException,
    'java/lang/OutOfMemoryError': OutOfMemoryError,
};

function makeThrowable(cls: unknown, message: string | null): unknown {
    if (typeof cls === 'function' && !(cls instanceof ClassToken)) {
        try {
            return new (cls as new (m: string | null) => unknown)(message);
        } catch {
            // fall through to the generic form
        }
    }
    const name = classNameOf(cls);
    const ctor = THROWABLES[name];
    if (ctor !== undefined) return new ctor(message);
    return new RuntimeException(message === null ? name : `${name}: ${message}`);
}

function unsatisfiedLink(what: string): JavaError {
    return new JavaError(`UnsatisfiedLinkError: ${what}`);
}

// ---- Descriptors ---------------------------------------------------------------------------

/** Splits `(params)ret` into one descriptor per parameter and the return descriptor. */
function parseDescriptor(desc: string): { params: string[]; ret: string } {
    const params: string[] = [];
    let i = 1;
    while (i < desc.length && desc[i] !== ')') {
        const start = i;
        while (desc[i] === '[') i++;
        if (desc[i] === 'L') {
            i = desc.indexOf(';', i) + 1;
        } else {
            i++;
        }
        params.push(desc.slice(start, i));
    }
    return { params, ret: desc.slice(i + 1) };
}

/** Converts a JavaScript value to what a Java_* export takes for a parameter of type `d`. */
function toWasm(d: string): (value: unknown) => unknown {
    switch (d.charCodeAt(0)) {
        case 90 /* Z */:
            return (value) => (value === true || value === 1 ? 1 : 0);
        case 74 /* J */:
            return (value) => BigInt.asIntN(64, typeof value === 'bigint' ? value : BigInt((value as number) | 0));
        case 70 /* F */:
        case 68 /* D */:
            return (value) => +(value as number);
        case 76 /* L */:
        case 91 /* [ */:
            return local;
        default:
            return (value) => (value as number) | 0;
    }
}

/** Converts what a Java_* export returned for return type `d` back to a JavaScript value. */
function fromWasm(d: string): (value: unknown) => unknown {
    switch (d.charCodeAt(0)) {
        case 86 /* V */:
            return () => undefined;
        case 90 /* Z */:
            return (value) => value !== 0;
        case 76 /* L */:
        case 91 /* [ */:
            return (value) => jniObject(value as number);
        default:
            return (value) => value;
    }
}

/**
 * A native in a wasm library as decompiled code calls it: each argument converted for the export (its converter
 * picked once, from the descriptor) and passed straight through, with no argument array for the natives that take
 * at most eight (232 of the 250). The receiver and object arguments are local references, released on return; the
 * result is converted before they are, since it can be one.
 */
function libraryCall(lib: JniLibrary, fn: JniExport, params: readonly string[], ret: string): ScriptNative {
    const c = params.map(toWasm);
    const r = fromWasm(ret);
    const [c0, c1, c2, c3, c4, c5, c6, c7] = c;
    switch (c.length) {
        case 0:
            return (self) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        case 1:
            return (self, a) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self), c0(a)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        case 2:
            return (self, a, b) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self), c0(a), c1(b)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        case 3:
            return (self, a, b, d) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self), c0(a), c1(b), c2(d)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        case 4:
            return (self, a, b, d, e) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self), c0(a), c1(b), c2(d), c3(e)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        case 5:
            return (self, a, b, d, e, f) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self), c0(a), c1(b), c2(d), c3(e), c4(f)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        case 6:
            return (self, a, b, d, e, f, g) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self), c0(a), c1(b), c2(d), c3(e), c4(f), c5(g)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        case 7:
            return (self, a, b, d, e, f, g, h) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self), c0(a), c1(b), c2(d), c3(e), c4(f), c5(g), c6(h)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        case 8:
            return (self, a, b, d, e, f, g, h, i) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    value = r(fn(lib.env, local(self), c0(a), c1(b), c2(d), c3(e), c4(f), c5(g), c6(h), c7(i)));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
        default:
            return (self, ...args) => {
                const mark = locals.length;
                let value: unknown;
                try {
                    const wasmArgs: unknown[] = [lib.env, local(self)];
                    for (let i = 0; i < c.length; i++) wasmArgs.push(c[i](args[i]));
                    value = r(fn(...wasmArgs));
                } finally {
                    locals.length = mark;
                }
                rethrowPending();
                return value;
            };
    }
}

// ---- JNI names -----------------------------------------------------------------------------

function mangle(name: string): string {
    let out = '';
    for (const ch of name) {
        const code = ch.codePointAt(0) ?? 0;
        if (ch === '/') out += '_';
        else if (ch === '_') out += '_1';
        else if (ch === ';') out += '_2';
        else if (ch === '[') out += '_3';
        else if (/[A-Za-z0-9]/.test(ch)) out += ch;
        else out += '_0' + code.toString(16).padStart(4, '0');
    }
    return out;
}

function jniSymbols(owner: string, name: string, desc: string): [string, string] {
    const short = `Java_${mangle(owner)}_${mangle(name)}`;
    const params = desc.slice(1, desc.indexOf(')'));
    return [short, `${short}__${mangle(params)}`];
}

// ---- Libraries -----------------------------------------------------------------------------

type JniExport = (...args: unknown[]) => unknown;

interface JniLibraryExports {
    readonly memory: WebAssembly.Memory;
    readonly lazarus_jni_env: () => number;
    readonly _initialize?: () => void;
}

/** A native library compiled to WebAssembly against `std/csrc/jni`. */
export class JniLibrary {
    private exportsRef: JniLibraryExports | null = null;
    private exportTable: Record<string, unknown> = {};
    env = 0;

    private constructor(readonly name: string) {
    }

    get memory(): WebAssembly.Memory {
        if (this.exportsRef === null) {
            throw new Error(`JNI library ${this.name} is not instantiated`);
        }
        return this.exportsRef.memory;
    }

    symbol(name: string): JniExport | null {
        const fn = this.exportTable[name];
        return typeof fn === 'function' ? (fn as JniExport) : null;
    }

    /** Any export by name (a function, global or memory), or undefined. */
    exported(name: string): unknown {
        return this.exportTable[name];
    }

    /** Reads a NUL-terminated string from this library's memory. */
    readCString(ptr: number): string {
        const bytes = new Uint8Array(this.memory.buffer);
        let end = ptr;
        while (end < bytes.length && bytes[end] !== 0) {
            end++;
        }
        return new TextDecoder().decode(bytes.subarray(ptr, end));
    }

    /**
     * Fetches and instantiates a library and makes it available under `name` (the file name the
     * client loads, without `lib` and extension). `extraImports` supplies the library's own host
     * functions beside the JNI ones.
     */
    static async load(
        name: string,
        url: string,
        extraImports: (lib: JniLibrary) => WebAssembly.Imports = () => ({}),
    ): Promise<JniLibrary | null> {
        const existing = libraries.get(name);
        if (existing !== undefined) {
            return existing;
        }
        if (typeof WebAssembly === 'undefined') {
            return null;
        }
        try {
            const bytes = await wasmBytes(url);
            if (bytes === null) {
                return null;
            }
            const module = await WebAssembly.compile(bytes);
            return await JniLibrary.instantiate(name, module, extraImports);
        } catch (e) {
            console.warn(`[lazarus] JNI library ${name} could not be loaded from ${url}`, e);
            return null;
        }
    }

    static async instantiate(
        name: string,
        module: WebAssembly.Module,
        extraImports: (lib: JniLibrary) => WebAssembly.Imports = () => ({}),
    ): Promise<JniLibrary> {
        const lib = new JniLibrary(name);
        const imports: WebAssembly.Imports = {
            ...extraImports(lib),
            lazarus_jni: hostImports(lib),
            wasi_snapshot_preview1: {
                // Only wasi-libc's stack-protector canary asks; ENOSYS makes it use a fixed one.
                random_get: () => 52,
            },
        };
        const instance = await WebAssembly.instantiate(module, imports);
        const exports = instance.exports as unknown as JniLibraryExports;
        lib.exportsRef = exports;
        lib.exportTable = instance.exports as unknown as Record<string, unknown>;
        exports._initialize?.();
        lib.env = exports.lazarus_jni_env();
        libraries.set(name, lib);
        return lib;
    }
}

const libraries = new Map<string, JniLibrary>();
const loadedNames: string[] = [];

/** `C:\x\sw3d.dll`, `/x/libsw3d.so`, `libsw3d.dylib` -> `sw3d`. */
function libraryNameOf(path: string): string {
    const file = path.slice(Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')) + 1);
    const dot = file.lastIndexOf('.');
    const ext = dot > 0 ? file.slice(dot + 1).toLowerCase() : '';
    let base = dot > 0 ? file.slice(0, dot) : file;
    if (ext !== 'dll' && base.startsWith('lib')) base = base.slice(3);
    return base;
}

/** System.load / Runtime.load0: the client has loaded a library file. */
export function jniLoadFile(path: string): void {
    const name = libraryNameOf(path);
    if (!loadedNames.includes(name)) loadedNames.push(name);
    scriptInitializers.delete(name);
}

System.$loadHook = jniLoadFile;
Class.registerMethodHook('java.lang.Runtime', 'load0', (_target, args) => {
    const path = args?.[1];
    if (typeof path === 'string') {
        const name = libraryNameOf(path);
        const init = scriptInitializers.get(name);
        if (init) {
            // Method.invoke can suspend. Concurrent loads share initialization, and a synchronous
            // System.load that linked the ordinary natives first keeps those bindings for all handles.
            return init.pending ??= init.load().then(classes => {
                if (classes && !loadedNames.includes(name)) scriptLibraries.set(name, new Map(Object.entries(classes)));
                jniLoadFile(path);
                return null;
            }).finally(() => { init.pending = undefined; });
        }
        jniLoadFile(path);
    }
    return null;
});

// ---- Library bindings ----------------------------------------------------------------------

/**
 * How this client binds to a library that names its exports and callbacks after itself rather
 * than after one revision's obfuscated names (the `jni` rows of the revision's mapping).
 */
export interface JniLibraryBinding {
    /** `owner.name(descriptor)` of a client native -> the library's `Class.name` for it. */
    readonly natives?: Readonly<Record<string, string>>;
    /**
     * The library's name for a client member it reaches -> the member's JVM name, methods as
     * `name(params)ret` and fields as `name:descriptor`. Members not listed keep their name.
     */
    readonly members?: Readonly<Record<string, string>>;
}

interface Binding {
    /** `owner.name(descriptor)` -> export symbol. */
    readonly natives: ReadonlyMap<string, string>;
    readonly members: Readonly<Record<string, string>>;
}

const bindings = new Map<string, Binding>();

/**
 * Called from the generated `$jni.ts`. The library exports `Class.name` as
 * `Java_<library>_<Class>_<name>`, as though `<library>.<Class>` declared it.
 */
export function bindJniLibrary(library: string, binding: JniLibraryBinding): void {
    const natives = new Map<string, string>();
    for (const [key, target] of Object.entries(binding.natives ?? {})) {
        const dot = target.lastIndexOf('.');
        natives.set(key, `Java_${mangle(`${library}/${target.slice(0, dot)}`)}_${mangle(target.slice(dot + 1))}`);
    }
    bindings.set(library, { natives, members: binding.members ?? {} });
}

/** A bound library's name for a member (`field` as `name:sig`, else `name(sig)`) as this client's. */
function boundMember(lib: JniLibrary, name: string, sig: string, field: boolean): [string, string] {
    const target = bindings.get(lib.name)?.members[field ? `${name}:${sig}` : `${name}${sig}`];
    if (target === undefined) return [name, sig];
    const at = target.indexOf(field ? ':' : '(');
    return [target.slice(0, at), target.slice(field ? at + 1 : at)];
}

// ---- Script libraries ----------------------------------------------------------------------

/**
 * A native implemented in TypeScript. It takes the receiver (the declaring class for a static
 * native) and then the arguments as decompiled code passes them (`long` as bigint, `boolean` as
 * boolean, arrays as typed arrays); what it returns or throws reaches the caller unchanged.
 */
export type ScriptNative = (self: any, ...args: any[]) => unknown;

/** The natives of one Java class in a script library. */
export interface ScriptClass {
    /** `name(descriptor)` -> native, e.g. `'allocateHeap(I)V'`. */
    readonly natives: Readonly<Record<string, ScriptNative>>;
    /** Asked for natives the table does not list (a family of alike natives, such as gl*). */
    readonly resolve?: (name: string, descriptor: string) => ScriptNative | null;
}

const scriptLibraries = new Map<string, ReadonlyMap<string, ScriptClass>>();
type ScriptClasses = Readonly<Record<string, ScriptClass>>;
const scriptInitializers = new Map<string, { load: () => Promise<ScriptClasses | null>; pending?: Promise<null> }>();

/**
 * Makes a library implemented in TypeScript available under the name the client loads it by
 * (`jaggl` for `jaggl.dll` / `libjaggl.so`), as the natives of the classes it implements, keyed by
 * JVM internal name (`'jaggl/OpenGL'`). Runtime.load0 can initialize an optional asynchronous
 * backend when Java loads this particular library. System.load uses the immediately available one.
 */
export function registerScriptLibrary(name: string, classes: ScriptClasses, initialize?: () => Promise<ScriptClasses | null>): void {
    if (initialize && scriptLibraries.has(name) && loadedNames.includes(name)) return;
    scriptLibraries.set(name, new Map(Object.entries(classes)));
    if (initialize && !loadedNames.includes(name) && !scriptInitializers.has(name)) scriptInitializers.set(name, { load: initialize });
}

function findScript(owner: string, method: string, desc: string): ScriptNative | null {
    for (const name of loadedNames) {
        const cls = scriptLibraries.get(name)?.get(owner);
        if (cls === undefined) continue;
        const fn = cls.natives[`${method}${desc}`] ?? cls.resolve?.(method, desc) ?? null;
        if (fn !== null) return fn;
    }
    return null;
}

function findSymbol(owner: string, method: string, desc: string): { lib: JniLibrary; fn: JniExport } | null {
    const key = `${owner}.${method}${desc}`;
    for (const name of loadedNames) {
        const lib = libraries.get(name);
        if (lib === undefined) continue;
        // A bound library provides only what its binding names.
        const binding = bindings.get(name);
        const bound = binding?.natives.get(key);
        const symbols = binding === undefined ? jniSymbols(owner, method, desc) : bound === undefined ? [] : [bound];
        for (const symbol of symbols) {
            const fn = lib.symbol(symbol);
            if (fn !== null) return { lib, fn };
        }
    }
    return null;
}

// ---- Native methods ------------------------------------------------------------------------

/** One `native` method of a decompiled class, linked to its library on first call. */
/**
 * Static initializers that call native methods, by the classes whose natives they call. Java runs
 * such an initializer on the class's first use, once the client has loaded its library; run at
 * module load it would call a native that is not there yet. It runs instead just before the first
 * call into any of those classes' natives (which is when they are first of use), once.
 */
const deferredInits = new Map<string, Array<() => void>>();

export function deferNativeInit(owners: readonly string[], init: () => void): void {
    let done = false;
    const once = (): void => {
        if (done) return;
        done = true;
        init();
    };
    for (const owner of owners) {
        let list = deferredInits.get(owner);
        if (list === undefined) {
            list = [];
            deferredInits.set(owner, list);
        }
        list.push(once);
        // natives of this class already in use link again, which runs the initializer first
        for (const m of linkedNatives.get(owner) ?? []) m.unlink();
    }
}

/** Linked native methods by declaring class (see `deferNativeInit`). */
const linkedNatives = new Map<string, Set<JniMethod>>();

function runDeferredInits(owner: string): void {
    const list = deferredInits.get(owner);
    if (list === undefined) return;
    deferredInits.delete(owner);
    for (const init of list) init();
}

/** Calls a script native without spreading the arguments (GL natives run thousands of times a frame). */
function callScript(fn: ScriptNative, self: unknown, a: readonly unknown[]): unknown {
    switch (a.length) {
        case 0:
            return fn(self);
        case 1:
            return fn(self, a[0]);
        case 2:
            return fn(self, a[0], a[1]);
        case 3:
            return fn(self, a[0], a[1], a[2]);
        case 4:
            return fn(self, a[0], a[1], a[2], a[3]);
        case 5:
            return fn(self, a[0], a[1], a[2], a[3], a[4]);
        case 6:
            return fn(self, a[0], a[1], a[2], a[3], a[4], a[5]);
        default:
            return fn(self, ...a);
    }
}

/** One `native` method of a decompiled class, linked to its library on first call. */
export class JniMethod {
    private readonly params: string[];
    private readonly ret: string;

    /** Links on the first call, running the class's deferred static initializers first. */
    private readonly linker: ScriptNative = (self: unknown, ...args: unknown[]): unknown => {
        this.link();
        return callScript(this.call, self, args);
    };

    /**
     * Calls the native: `call(self, ...args)`, where `self` is the receiver, or the declaring class
     * for a static native. Once linked, a native implemented in TypeScript is this function itself,
     * called with nothing in between (GL natives run thousands of times a frame).
     */
    call: ScriptNative = this.linker;

    /**
     * Whether it is linked to a library compiled to WebAssembly rather than one in TypeScript: it
     * reaches arrays only through JNI's array functions, so it can take the WasmGC build's arrays
     * as they are (`useModuleArrays`). False until linked.
     */
    library = false;

    constructor(
        readonly owner: string,
        readonly name: string,
        readonly descriptor: string,
    ) {
        const parsed = parseDescriptor(descriptor);
        this.params = parsed.params;
        this.ret = parsed.ret;
    }

    /** As `call`, with the arguments in an array. */
    invoke(self: unknown, args: readonly unknown[]): unknown {
        return callScript(this.call, self, args);
    }

    /** Back to linking on the next call (a static initializer was deferred to it). */
    unlink(): void {
        this.call = this.linker;
        this.library = false;
    }

    private link(): void {
        runDeferredInits(this.owner);
        const script = findScript(this.owner, this.name, this.descriptor);
        if (script !== null) {
            this.call = script;
            this.library = false;
        } else {
            const found = findSymbol(this.owner, this.name, this.descriptor);
            if (found === null) {
                throw unsatisfiedLink(`${this.owner.replace(/\//g, '.')}.${this.name}${this.descriptor}`);
            }
            this.call = libraryCall(found.lib, found.fn, this.params, this.ret);
            this.library = true;
        }
        let set = linkedNatives.get(this.owner);
        if (set === undefined) {
            set = new Set();
            linkedNatives.set(this.owner, set);
        }
        set.add(this);
    }
}

// ---- Members -------------------------------------------------------------------------------

interface ResolvedField {
    readonly prop: string;
    /** The field's descriptor, for storing what native code sets as its type. */
    readonly sig: string;
    /** A decoded field's factors (`JniFieldName`): to its JVM bits, and back. */
    readonly encoder?: number | bigint;
    readonly decoder?: number | bigint;
}

/** A field table entry (`JniFieldName`) with the field's descriptor; null when `entry` is none. */
function resolveField(entry: unknown, sig: string): ResolvedField | null {
    if (typeof entry === 'string') return { prop: entry, sig };
    if (!Array.isArray(entry)) return null;
    const [prop, encoder, decoder] = entry as unknown as Exclude<JniFieldName, string>;
    return { prop, sig, encoder, decoder };
}

interface ResolvedMethod {
    readonly prop: string;
    readonly params: string[];
    readonly ret: string;
    readonly kept: readonly number[] | null;
}

const fieldIds: (ResolvedField | null)[] = [null];
const methodIds: (ResolvedMethod | null)[] = [null];
const fieldIdCache = new Map<string, number>();
const methodIdCache = new Map<string, number>();

// findMember's answers by class, kind and key: the walk up the class's supertypes runs once per member.
// Only found members are kept (a class's table is registered with the class, before any of its objects).
const enum MemberKind {
    Field,
    Method,
}

const memberCache = [
    new WeakMap<object, Map<string, unknown>>(),
    new WeakMap<object, Map<string, unknown>>(),
];

/** Walks `cls` and its superclasses for a registered member; null when none declares it. */
function findMember(cls: unknown, kind: MemberKind, key: string): unknown {
    if (typeof cls !== 'function') return null;
    const byClass = memberCache[kind];
    let members = byClass.get(cls);
    if (members === undefined) {
        members = new Map();
        byClass.set(cls, members);
    }
    const cached = members.get(key);
    if (cached !== undefined) return cached;
    const found = findMemberUncached(cls, kind, key);
    if (found !== null && found !== undefined) members.set(key, found);
    return found;
}

function findMemberUncached(cls: unknown, kind: MemberKind, key: string): unknown {
    let cur: unknown = cls;
    while (typeof cur === 'function') {
        const info = registered.get(cur)?.info;
        const table = kind === MemberKind.Field ? info?.fields : info?.methods;
        if (table !== undefined && Object.prototype.hasOwnProperty.call(table, key)) return table[key];
        cur = Object.getPrototypeOf(cur);
    }
    return null;
}

function fieldId(cls: unknown, name: string, sig: string): number {
    const key = `${name}:${sig}`;
    const cacheKey = `${classNameOf(cls)}|${key}`;
    const cached = fieldIdCache.get(cacheKey);
    if (cached !== undefined) return cached;
    const field = resolveField(findMember(cls, MemberKind.Field, key), sig);
    if (field === null) {
        setPending(new JavaError(`NoSuchFieldError: ${classNameOf(cls)}.${name}`));
        return 0;
    }
    fieldIds.push(field);
    const id = fieldIds.length - 1;
    fieldIdCache.set(cacheKey, id);
    return id;
}

function methodId(cls: unknown, name: string, sig: string): number {
    const key = `${name}${sig}`;
    const cacheKey = `${classNameOf(cls)}|${key}`;
    const cached = methodIdCache.get(cacheKey);
    if (cached !== undefined) return cached;
    const entry = findMember(cls, MemberKind.Method, key) as JniMethodName | null;
    if (entry === null) {
        setPending(new JavaError(`NoSuchMethodError: ${classNameOf(cls)}.${name}${sig}`));
        return 0;
    }
    const { params, ret } = parseDescriptor(sig);
    const resolved: ResolvedMethod =
        typeof entry === 'string'
            ? { prop: entry, params, ret, kept: null }
            : { prop: entry[0], params, ret, kept: entry[1] };
    methodIds.push(resolved);
    const id = methodIds.length - 1;
    methodIdCache.set(cacheKey, id);
    return id;
}

function classOf(obj: unknown): unknown {
    if (obj === null || obj === undefined) return null;
    if (typeof obj === 'object') return (obj as { constructor?: unknown }).constructor ?? null;
    return null;
}

// ---- Members for script libraries ----------------------------------------------------------
//
// What JNI code reaches through GetFieldID / GetMethodID, by JVM name and descriptor, so that a
// library implemented in TypeScript sees the client's members however the mapping names them.

function memberProp(obj: object, kind: MemberKind, key: string): JniMethodName {
    const entry = findMember(classOf(obj), kind, key) as JniMethodName | null;
    if (entry === null) {
        const what = kind === MemberKind.Field ? 'NoSuchFieldError' : 'NoSuchMethodError';
        throw new JavaError(`${what}: ${classNameOf(classOf(obj))}.${key}`);
    }
    return entry;
}

/** Reads instance field `name:descriptor` of `obj` as its JVM bits, e.g. `jniGetField(buffer, 'a:J')`. */
export function jniGetField<T = unknown>(obj: object, field: string): T {
    const entry = memberProp(obj, MemberKind.Field, field) as JniFieldName;
    const target = obj as Record<string, unknown>;
    return (typeof entry === 'string' ? target[entry] : scaleField(target[entry[0]], entry[1])) as T;
}

/** Writes instance field `name:descriptor` of `obj` from its JVM bits. */
export function jniSetField(obj: object, field: string, value: unknown): void {
    if (!jniSetFieldIfPresent(obj, field, value)) {
        throw new JavaError(`NoSuchFieldError: ${classNameOf(classOf(obj))}.${field}`);
    }
}

/** Writes a native structure member when the client retains that field in its JNI layout. */
export function jniSetFieldIfPresent(obj: object, field: string, value: unknown): boolean {
    const entry = findMember(classOf(obj), MemberKind.Field, field) as JniFieldName | null;
    if (entry === null) {
        return false;
    }
    const target = obj as Record<string, unknown>;
    if (typeof entry === 'string') target[entry] = value;
    else target[entry[0]] = scaleField(value, entry[2]);
    return true;
}

/** Calls instance method `name(params)ret` of `obj` with every Java argument. */
export function jniCallMethod(obj: object, method: string, ...args: unknown[]): unknown {
    const entry = memberProp(obj, MemberKind.Method, method);
    const prop = typeof entry === 'string' ? entry : entry[0];
    const callArgs = typeof entry === 'string' ? args : entry[1].map((i) => args[i]);
    return ((obj as Record<string, unknown>)[prop] as (...a: unknown[]) => unknown).apply(obj, callArgs);
}

function findClass(name: string): unknown {
    return classesByName.get(name) ?? new ClassToken(name);
}

/** Reads one jvalue of type `d` (8 bytes each) from a library's memory. */
function readArg(view: DataView, offset: number, d: string): unknown {
    switch (d.charCodeAt(0)) {
        case 90 /* Z */:
            return view.getUint8(offset) !== 0;
        case 66 /* B */:
            return view.getInt8(offset);
        case 67 /* C */:
            return view.getUint16(offset, true);
        case 83 /* S */:
            return view.getInt16(offset, true);
        case 74 /* J */:
            return view.getBigInt64(offset, true);
        case 70 /* F */:
            return view.getFloat32(offset, true);
        case 68 /* D */:
            return view.getFloat64(offset, true);
        case 76 /* L */:
        case 91 /* [ */:
            return jniObject(view.getInt32(offset, true));
        default:
            return view.getInt32(offset, true);
    }
}

const ASYNC_FUNCTION = Object.getPrototypeOf(async () => {}).constructor;

function isAsyncFunction(fn: unknown): fn is (...a: unknown[]) => Promise<unknown> {
    return typeof fn === 'function' && fn instanceof ASYNC_FUNCTION;
}

/**
 * Async callbacks from native code, run one at a time and each on a fiber of its own. On a JVM
 * they would run on the native caller's thread, one after another (sw3d's texture requests hold
 * the texture source's monitor). Run concurrently on the caller's fiber, the monitor would not
 * exclude them, and texture generation, which shares static scratch caches, corrupts itself.
 * A request identical to one still queued or running is dropped: sw3d asks again every frame.
 *
 * Each callback starts in a task of its own. A frame can ask for a hundred textures at once, and
 * run back to back as microtasks they would hold the page (no painting, no input, no frames) until
 * the last was generated.
 */
let deferredTail: Promise<void> = Promise.resolve();
const deferredKeys = new WeakMap<object, Set<string>>();
let taskChannel: MessageChannel | null = null;
const taskQueue: Array<() => void> = [];

/** Resolves in a new task: a MessageChannel message, which, unlike setTimeout, is not clamped to 4 ms. */
function nextTask(): Promise<void> {
    if (typeof MessageChannel === 'undefined') return new Promise((resolve) => setTimeout(resolve, 0));
    if (taskChannel === null) {
        taskChannel = new MessageChannel();
        taskChannel.port1.onmessage = () => taskQueue.shift()?.();
    }
    const channel = taskChannel;
    return new Promise((resolve) => {
        taskQueue.push(resolve);
        channel.port2.postMessage(0);
    });
}

function deferCallback(target: object, prop: string, fn: (...a: unknown[]) => unknown, args: unknown[]): void {
    const key = `${prop}(${args.map((a) => (typeof a === 'object' && a !== null ? '#' : String(a))).join(',')})`;
    let pending = deferredKeys.get(target);
    if (pending === undefined) {
        pending = new Set();
        deferredKeys.set(target, pending);
    }
    if (pending.has(key)) return;
    pending.add(key);
    const run = async (): Promise<void> => {
        await nextTask();
        const previous = ObjectOps.fiber();
        ObjectOps.setFiber(ObjectOps.allocFiber());
        let result: unknown;
        try {
            result = fn.apply(target, args);
        } finally {
            ObjectOps.setFiber(previous);
        }
        try {
            await result;
        } catch (e) {
            console.error(`[lazarus] ${prop}, called from native code, failed`, e);
        } finally {
            pending.delete(key);
        }
    };
    deferredTail = deferredTail.then(run, run);
}

type PrimitiveArray =
    | Int8Array
    | Uint8Array
    | Int16Array
    | Uint16Array
    | Int32Array
    | BigInt64Array
    | Float32Array
    | Float64Array;

/**
 * Java arrays held outside JavaScript: the WasmGC build keeps the client's arrays in its module.
 * A native of a library compiled to WebAssembly gets them as they are (see `JniMethod.library`)
 * and reaches their elements only through JNI's array functions, which copy just the range it
 * asks for between the array and the library's memory. Registered by the WasmGC build's glue.
 */
export interface ModuleArrays {
    /** Bytes per element if `value` is one of the module's arrays (0: an array of references), else -1. */
    elementSize(value: unknown): number;
    length(array: unknown): number;
    /** Copies elements [start, start + length) of `array` into `memory` at `address`. */
    read(array: unknown, start: number, length: number, memory: WebAssembly.Memory, address: number): void;
    /** Copies `length` elements from `memory` at `address` into `array` from `start`. */
    write(array: unknown, start: number, length: number, memory: WebAssembly.Memory, address: number): void;
    /** An element of an array of references, as JavaScript sees it. */
    get(array: unknown, index: number): unknown;
    set(array: unknown, index: number, value: unknown): void;
}

let moduleArrays: ModuleArrays | null = null;

/** Lets natives take the module's arrays as they are (the WasmGC build). */
export function useModuleArrays(arrays: ModuleArrays): void {
    moduleArrays = arrays;
}

/** The module's arrays' element size for `value`, or -1 for any other value. */
function moduleElementSize(value: unknown): number {
    if (moduleArrays === null || value === null || typeof value !== 'object' || ArrayBuffer.isView(value) || Array.isArray(value)) return -1;
    return moduleArrays.elementSize(value);
}

function primitiveArray(handle: number): PrimitiveArray | null {
    const value = jniObject(handle);
    if (value === null) {
        setPending(new NullPointerException(null));
        return null;
    }
    return ArrayBuffer.isView(value) ? (value as PrimitiveArray) : null;
}

/** Copies elements [start, start + length) between a Java array and library memory. */
function copyRegion(lib: JniLibrary, handle: number, start: number, length: number, ptr: number, toNative: boolean): void {
    const value = jniObject(handle);
    if (moduleElementSize(value) > 0) {
        const arrays = moduleArrays!;
        const n = arrays.length(value);
        if (start < 0 || length < 0 || start + length > n) {
            setPending(new ArrayIndexOutOfBoundsException(`${start}+${length} of ${n}`));
            return;
        }
        if (length === 0) return;
        if (toNative) arrays.read(value, start, length, lib.memory, ptr);
        else arrays.write(value, start, length, lib.memory, ptr);
        return;
    }
    const array = primitiveArray(handle);
    if (array === null) return;
    if (start < 0 || length < 0 || start + length > array.length) {
        setPending(new ArrayIndexOutOfBoundsException(`${start}+${length} of ${array.length}`));
        return;
    }
    const size = array.BYTES_PER_ELEMENT;
    const javaBytes = new Uint8Array(array.buffer, array.byteOffset + start * size, length * size);
    const nativeBytes = new Uint8Array(lib.memory.buffer, ptr, length * size);
    if (toNative) nativeBytes.set(javaBytes);
    else javaBytes.set(nativeBytes);
}

function newArray(type: string, length: number): unknown {
    switch (type) {
        case 'Z':
            return new Uint8Array(length);
        case 'B':
            return new Int8Array(length);
        case 'C':
            return new Uint16Array(length);
        case 'S':
            return new Int16Array(length);
        case 'J':
            return new BigInt64Array(length);
        case 'F':
            return new Float32Array(length);
        case 'D':
            return new Float64Array(length);
        default:
            return new Int32Array(length);
    }
}

/**
 * Field and method IDs by class and by the addresses of the name and signature strings. Native
 * code passes string literals, which never move, so after the first lookup nothing is decoded:
 * sw3d reads `nativeid` this way at the start of nearly every call.
 */
type IdCache = WeakMap<object, Map<number, Map<number, number>>>;

function cachedId(
    cache: IdCache,
    lib: JniLibrary,
    cls: number,
    namePtr: number,
    sigPtr: number,
    resolve: (cls: unknown, name: string, sig: string) => number,
): number {
    const owner = jniObject(cls);
    if (owner === null || (typeof owner !== 'object' && typeof owner !== 'function')) {
        return resolve(owner, lib.readCString(namePtr), lib.readCString(sigPtr));
    }
    let byName = cache.get(owner);
    if (byName === undefined) {
        byName = new Map();
        cache.set(owner, byName);
    }
    let bySig = byName.get(namePtr);
    if (bySig === undefined) {
        bySig = new Map();
        byName.set(namePtr, bySig);
    }
    let id = bySig.get(sigPtr);
    if (id === undefined) {
        id = resolve(owner, lib.readCString(namePtr), lib.readCString(sigPtr));
        if (id !== 0) bySig.set(sigPtr, id);
    }
    return id;
}

function hostImports(lib: JniLibrary): Record<string, (...args: never[]) => unknown> {
    const fieldCache: IdCache = new WeakMap();
    const methodCache: IdCache = new WeakMap();
    // GetPointerField / SetPointerField (jni.h): the property of an object's long field, by the address of the
    // field's name (a string literal) and the object's class, resolved once.
    const pointerFields = new Map<number, WeakMap<object, ResolvedField | null>>();
    const pointerTarget = (handle: number, namePtr: number): [Record<string, unknown>, ResolvedField] | null => {
        const target = jniObject(handle) as Record<string, unknown> | null;
        if (target === null || typeof target !== 'object') {
            setPending(new NullPointerException(null));
            return null;
        }
        let byClass = pointerFields.get(namePtr);
        if (byClass === undefined) {
            byClass = new WeakMap();
            pointerFields.set(namePtr, byClass);
        }
        const cls = classOf(target) as object;
        let prop = byClass.get(cls);
        if (prop === undefined) {
            const [name, sig] = boundMember(lib, lib.readCString(namePtr), 'J', true);
            prop = resolveField(findMember(cls, MemberKind.Field, `${name}:${sig}`), sig);
            byClass.set(cls, prop);
        }
        if (prop === null) {
            setPending(new JavaError(`NoSuchFieldError: ${classNameOf(cls)}.${lib.readCString(namePtr)}`));
            return null;
        }
        return [target, prop];
    };
    return {
        get_pointer_field: (handle: number, namePtr: number) => {
            const at = pointerTarget(handle, namePtr);
            if (at === null) return 0;
            const value = scaleField(at[0][at[1].prop], at[1].encoder);
            // An address: the long's low 32 bits.
            return typeof value === 'bigint' ? Number(value) | 0 : (value as number) | 0;
        },
        set_pointer_field: (handle: number, namePtr: number, value: number) => {
            const at = pointerTarget(handle, namePtr);
            if (at !== null) at[0][at[1].prop] = scaleField(BigInt(value >>> 0), at[1].decoder);
        },
        find_class: (namePtr: number) => local(findClass(lib.readCString(namePtr))),
        throw_new: (cls: number, msgPtr: number) => {
            setPending(makeThrowable(jniObject(cls), msgPtr === 0 ? null : lib.readCString(msgPtr)));
            return 0;
        },
        new_global_ref: (handle: number) => newGlobal(jniObject(handle)),
        delete_global_ref: (handle: number) => deleteGlobal(handle),
        delete_local_ref: (handle: number) => deleteLocal(handle),
        get_object_class: (handle: number) => {
            const obj = jniObject(handle);
            if (obj === null) {
                setPending(new NullPointerException(null));
                return 0;
            }
            return local(classOf(obj));
        },
        get_method_id: (cls: number, namePtr: number, sigPtr: number) =>
            cachedId(methodCache, lib, cls, namePtr, sigPtr, (c, name, sig) =>
                methodId(c, ...boundMember(lib, name, sig, false)),
            ),
        call_method_i32: (objHandle: number, id: number, argsPtr: number) => {
            const method = methodIds[id];
            const target = jniObject(objHandle) as Record<string, unknown> | null;
            if (method === null || method === undefined || target === null) {
                setPending(new NullPointerException(null));
                return 0;
            }
            const view = new DataView(lib.memory.buffer);
            const args = method.params.map((d, i) => readArg(view, argsPtr + i * 8, d));
            const callArgs = method.kept === null ? args : method.kept.map((i) => args[i]);
            const fn = target[method.prop] as (...a: unknown[]) => unknown;
            if (isAsyncFunction(fn)) {
                // The decompiled method is async (it may wait on a monitor or the cache) and
                // native code cannot wait, so the native hears "not now" (false / 0 / null) and
                // the call runs later. sw3d's texture requests treat that as "draw without it and
                // ask again"; by then the upload has landed.
                deferCallback(target, method.prop, fn, callArgs);
                return 0;
            }
            try {
                const result = fn.apply(target, callArgs);
                switch (method.ret.charCodeAt(0)) {
                    case 86 /* V */:
                        return 0;
                    case 90 /* Z */:
                        return result === true || result === 1 ? 1 : 0;
                    case 76 /* L */:
                    case 91 /* [ */:
                        return local(result);
                    default:
                        return (result as number) | 0;
                }
            } catch (e) {
                setPending(e);
                return 0;
            }
        },
        get_field_id: (cls: number, namePtr: number, sigPtr: number) =>
            cachedId(fieldCache, lib, cls, namePtr, sigPtr, (c, name, sig) =>
                fieldId(c, ...boundMember(lib, name, sig, true)),
            ),
        get_field_object: (objHandle: number, id: number) => {
            const field = fieldIds[id];
            const target = jniObject(objHandle) as Record<string, unknown> | null;
            if (field === null || field === undefined || target === null) {
                setPending(new NullPointerException(null));
                return 0;
            }
            return local(target[field.prop]);
        },
        get_field_i32: (objHandle: number, id: number) => {
            const field = fieldIds[id];
            const target = jniObject(objHandle) as Record<string, unknown> | null;
            if (field === null || field === undefined || target === null) {
                setPending(new NullPointerException(null));
                return 0;
            }
            const value = target[field.prop];
            return typeof value === 'boolean' ? (value ? 1 : 0) : (scaleField((value as number) | 0, field.encoder) as number);
        },
        set_field_i32: (objHandle: number, id: number, value: number) => {
            const field = fieldIds[id];
            const target = jniObject(objHandle) as Record<string, unknown> | null;
            if (field === null || field === undefined || target === null) {
                setPending(new NullPointerException(null));
                return;
            }
            switch (field.sig) {
                case 'Z':
                    target[field.prop] = value !== 0;
                    break;
                case 'B':
                    target[field.prop] = (value << 24) >> 24;
                    break;
                case 'C':
                    target[field.prop] = value & 0xffff;
                    break;
                case 'S':
                    target[field.prop] = (value << 16) >> 16;
                    break;
                default:
                    target[field.prop] = scaleField(value | 0, field.decoder);
            }
        },
        get_field_i64: (objHandle: number, id: number) => {
            const field = fieldIds[id];
            const target = jniObject(objHandle) as Record<string, unknown> | null;
            if (field === null || field === undefined || target === null) {
                setPending(new NullPointerException(null));
                return 0n;
            }
            const value = target[field.prop];
            const bits = typeof value === 'bigint' ? BigInt.asIntN(64, value) : BigInt((value as number) | 0);
            return scaleField(bits, field.encoder) as bigint;
        },
        set_field_i64: (objHandle: number, id: number, value: bigint) => {
            const field = fieldIds[id];
            const target = jniObject(objHandle) as Record<string, unknown> | null;
            if (field === null || field === undefined || target === null) {
                setPending(new NullPointerException(null));
                return;
            }
            target[field.prop] = scaleField(BigInt.asIntN(64, value), field.decoder);
        },
        array_length: (handle: number) => {
            const value = jniObject(handle) as { length?: number } | null;
            if (value === null) {
                setPending(new NullPointerException(null));
                return 0;
            }
            if (moduleElementSize(value) >= 0) return moduleArrays!.length(value) | 0;
            return (value.length ?? 0) | 0;
        },
        array_element_size: (handle: number) => {
            const size = moduleElementSize(jniObject(handle));
            if (size > 0) return size;
            return primitiveArray(handle)?.BYTES_PER_ELEMENT ?? 4;
        },
        new_object_array: (length: number, init: number) => {
            if (length < 0) {
                setPending(new JavaError(`NegativeArraySizeException: ${length}`));
                return 0;
            }
            return local(new Array<unknown>(length).fill(jniObject(init)));
        },
        set_object_array_element: (handle: number, index: number, valueHandle: number) => {
            const array = jniObject(handle) as unknown[] | null;
            if (array === null) {
                setPending(new NullPointerException(null));
                return;
            }
            const module = moduleElementSize(array) === 0;
            if (index < 0 || index >= (module ? moduleArrays!.length(array) : array.length)) {
                setPending(new ArrayIndexOutOfBoundsException(index));
                return;
            }
            if (module) moduleArrays!.set(array, index, jniObject(valueHandle));
            else array[index] = jniObject(valueHandle);
        },
        get_object_array_element: (handle: number, index: number) => {
            const value = jniObject(handle) as unknown[] | null;
            if (value === null) {
                setPending(new NullPointerException(null));
                return 0;
            }
            const module = moduleElementSize(value) === 0;
            if (index < 0 || index >= (module ? moduleArrays!.length(value) : value.length)) {
                setPending(new ArrayIndexOutOfBoundsException(index));
                return 0;
            }
            return local(module ? moduleArrays!.get(value, index) : value[index]);
        },
        new_array: (type: number, length: number) => {
            if (length < 0) {
                setPending(new JavaError(`NegativeArraySizeException: ${length}`));
                return 0;
            }
            return local(newArray(String.fromCharCode(type), length));
        },
        get_array_region: (handle: number, start: number, length: number, ptr: number) =>
            copyRegion(lib, handle, start, length, ptr, true),
        set_array_region: (handle: number, start: number, length: number, ptr: number) =>
            copyRegion(lib, handle, start, length, ptr, false),
        copy_array: (handle: number, ptr: number, capacity: number) => {
            const value = jniObject(handle);
            if (moduleElementSize(value) > 0) {
                const n = moduleArrays!.length(value);
                if (n <= capacity && n > 0) moduleArrays!.read(value, 0, n, lib.memory, ptr);
                return n;
            }
            const array = primitiveArray(handle);
            if (array === null) return 0;
            if (array.length <= capacity && array.length > 0) {
                new Uint8Array(lib.memory.buffer, ptr, array.byteLength).set(new Uint8Array(array.buffer, array.byteOffset, array.byteLength));
            }
            return array.length;
        },
    };
}
