// Copied by rs-lazarus from its std/tools/wasm/glue.ts into the Old School RuneScape (rev 199)
// client (built 2021-08-10), decompiled to TypeScript on 2026-12-28. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The WasmGC build's glue. Writes three modules into the project's src/:
//
//   wasm-rt.ts       the module's exports and how values cross (used by the other two)
//   wasm-mirrors.ts  a JS class per client class (its mirror), and the JS-side modules ($jni.ts,
//                    $reflection.ts, $classpath.ts) run against the mirrors
//   wasm-boot.ts     the runtime (std) as the module's imports, then boot.ts's body
//
//   bun std/tools/wasm/glue.ts <project dir> <ir.json from frontend.ts> <client.wasm.json>
//
// The runtime stays TypeScript. Values cross as follows:
// - numbers and longs as themselves, booleans as 0/1, strings as JS strings (anyref);
// - primitive arrays: the runtime gets a typed-array copy (through the module's linear memory),
//   copied back after the call unless the member only reads it;
// - client objects: the runtime gets the object's mirror, one per object (a WeakMap keyed by the
//   wasm struct). A class extending a runtime class (`GameShell extends Applet`) has a mirror that
//   is a subclass of it, made by the `super()` call; any other class a plain mirror, made on first
//   use. Mirrors follow the Java class hierarchy and carry what JavaScript touches (frontend.ts):
//   methods the runtime calls, and the fields, methods and constructors the JS-side modules use;
// - JNI natives get mirrors for objects, typed arrays (and JS arrays of objects) for arrays. The
//   arrays a native call sees (arguments, and fields it reads) are copied back when the outermost
//   native call returns, and kept in step around the calls it makes back into the module;
// - exceptions are JS values thrown with `WebAssembly.JSTag`.
// A runtime member the client awaits is a `WebAssembly.Suspending` import (JSPI); an async client
// method the runtime calls goes through `WebAssembly.promising`.

import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [projectDir, irPath, metaPath] = process.argv.slice(2);
if (!projectDir || !irPath || !metaPath) {
    console.error('usage: bun glue.ts <project dir> <ir.json> <client.wasm.json>');
    process.exit(2);
}

interface External {
    key: string;
    kind: string;
    module: string;
    symbol: string;
    member: string;
    params: string[];
    ret: string;
    await: boolean;
}
interface MirrorMethod {
    name: string;
    export: string;
    params: string[];
    ret: string;
    async: boolean;
    static: boolean;
    /**
     * Of two Java overloads the runtime declares as one method (the front end's overloadGuard):
     * the override; a first argument not a number is the other's, which goes to `super`'s.
     */
    guard?: boolean;
}
interface MirrorField {
    name: string;
    desc: string;
    static: boolean;
    get: string;
    set: string;
}
interface Mirror {
    class: string;
    name: string;
    super: string | null;
    extends: string | null;
    abstract: boolean;
    marks: string[];
    fields: MirrorField[];
    methods: MirrorMethod[];
    news: string[];
}

const ir = JSON.parse(readFileSync(irPath, 'utf8')) as {
    externals: External[];
    mirrors: Mirror[];
    interfaces: Array<{ class: string; name: string; token: string }>;
    jsModules: string[];
    /** Runtime modules the client imports as values: imported for their side effects too. */
    stdModules?: string[];
    /** The classes with finalizers, by the number `$fin.run` takes. */
    finClasses?: string[];
    /** The runtime classes and interfaces a client object can be an instance of. */
    runtimeSupers?: string[];
};
const meta = JSON.parse(readFileSync(metaPath, 'utf8')) as {
    strings: string[];
    classIds: Record<string, number>;
    /** [module, full name, the short name the module imports it by] */
    imports: [string, string, string][];
    /** [full name, the short name the module exports it by] */
    exports: [string, string][];
    tries?: [number, boolean, string?][];
};
/**
 * Whether a value of type `d` is a plain runtime object: an instance of a runtime class that no
 * client object can be (front end runtimeSupers), which crosses as it is, with no lookup of a
 * mirror (toJs) or a wrapped client object (fromJs). Object, String and the module's own classes
 * do not count; nor does anything when the front end gave no list.
 */
const runtimeSupers = ir.runtimeSupers ? new Set(ir.runtimeSupers) : null;
const moduleTypes = new Set([...Object.keys(meta.classIds), ...ir.interfaces.map((i) => i.class)]);
function plainRuntime(d: string): boolean {
    if (runtimeSupers === null || !d.startsWith('L') || !d.endsWith(';')) return false;
    const id = d.slice(1, -1);
    return id.includes('#') && !moduleTypes.has(id) && !runtimeSupers.has(id);
}

/** --names: keep the full import names for ?wasmdebug's logs and counts (dev builds) */
const debugNames = process.argv.includes('--names');
const srcDir = join(projectDir, 'src');

// The module imports and exports by short names (lazarus-wasm), so the generated code carries
// only those: the full keys would be a third of the module and much of the JavaScript.
const exportNames = new Map(meta.exports.map(([full, short]) => [full, short]));
const exported = new Set(exportNames.keys());
const importNames = new Map(meta.imports.map(([m, full, short]) => [`${m} ${full}`, short]));
const importedKeys = new Set(meta.imports.filter(([m]) => m === 'std').map(([, k]) => k));
/** A client method's export (its short name, a JS identifier). */
function exp(full: string): string {
    const s = exportNames.get(full);
    if (s === undefined) throw new Error(`glue: ${full} is not exported by the module`);
    return s;
}
/** The short name the module imports a runtime member (`std`) or glue helper (`glue`) by, or undefined. */
function imp(module: 'std' | 'glue', full: string): string | undefined {
    return importNames.get(`${module} ${full}`);
}

// ---------------------------------------------------------------- runtime modules

// Only modules re-exported by the runtime barrel. Some projects vendor just a subset of std.
const hasJvm = existsSync(join(srcDir, 'std/jvm/index.ts'));
function entryPoint(module: string): string {
    if (hasJvm && /^jvm\/(index|arrays|class-initialization|exceptions|interfaces|math|object|string|suspension)$/.test(module)) return 'jvm';
    return module;
}

/** One import per runtime module, including modules used only for registration side effects. */
class Modules {
    readonly map = new Map<string, string>();
    readonly sideEffects = new Set<string>();
    constructor(readonly prefix: string) {}
    alias(module: string): string {
        module = entryPoint(module);
        let a = this.map.get(module);
        if (!a) {
            a = `${this.prefix}${this.map.size}`;
            this.map.set(module, a);
        }
        return a;
    }
    /** The JS expression for a runtime symbol. */
    sym(module: string, symbol: string): string {
        if (module === '$lib') return `globalThis.${symbol}`;
        // a module-level function: `<module>#` (the member names it)
        if (symbol === '') return this.alias(module);
        return `${this.alias(module)}.${symbol}`;
    }
    lines(named: string[]): string {
        const imports = new Map<string, Set<string>>();
        const other: string[] = [];
        for (const line of named) {
            const match = /^import \{([^}]+)\} from '\.\/std\/([^']+)';/.exec(line);
            if (!match) {
                other.push(line);
                continue;
            }
            const module = entryPoint(match[2]);
            const names = imports.get(module) ?? new Set<string>();
            for (const name of match[1].split(',')) names.add(name.trim());
            imports.set(module, names);
        }
        const lines = [...other];
        const bindings: string[] = [];
        for (const m of new Set([...imports.keys(), ...this.sideEffects, ...this.map.keys()])) {
            const alias = this.map.get(m);
            const names = [...(imports.get(m) ?? [])];
            if (alias) {
                lines.push(`import * as ${alias} from './std/${m}';`);
                for (const name of names) {
                    const [symbol, local = symbol] = name.split(' as ');
                    bindings.push(`const ${local} = ${alias}.${symbol};`);
                }
            } else if (names.length) lines.push(`import { ${names.join(', ')} } from './std/${m}';`);
            else lines.push(`import './std/${m}';`);
        }
        return [...lines, ...bindings].join('\n');
    }
}
const bootMods = new Modules('m');
for (const m of ir.stdModules ?? []) bootMods.sideEffects.add(entryPoint(m));
const mirrorMods = new Modules('$m');

const isPrimArray = (d: string) => /^\[[ZBSCIJFD]$/.test(d);
const isRef = (d: string) => d.startsWith('L') || d.startsWith('[');

/** Converts a wasm argument for the runtime. */
function argIn(d: string, v: string): string {
    if (d === 'Z') return `(${v} !== 0)`;
    if (isPrimArray(d)) return `arrToJs(${v}, '${d}')`;
    // an object array: a JS array of the elements as JavaScript sees them
    if (d.startsWith('[')) return `jniIn(${v}, ${JSON.stringify(d)})`;
    if (isRef(d)) return plainRuntime(d) ? v : `toJs(${v})`;
    return v;
}
/** Converts a runtime result for wasm. */
function retOut(d: string, v: string): string {
    if (d === 'V') return v;
    if (d === 'Z') return `(${v} ? 1 : 0)`;
    if (d === 'J') return `toLong(${v})`;
    if (isPrimArray(d)) return `arrFromJs(${v}, '${d}')`;
    if (d.startsWith('[')) return `jniOut(${v}, ${JSON.stringify(d)})`;
    // a runtime method may give undefined for null
    if (isRef(d)) return plainRuntime(d) ? `(${v} ?? null)` : `fromJs(${v})`;
    return `toNum(${v})`;
}

/** One of the module's java.nio buffers (tools/wasm/runtime/java/nio), which cross as std buffers (nioIn). */
const isNio = (d: string) => /^L\$wasm\/java\/nio\/(Byte|Short|Int|Float|Char|Long|Double)?Buffer;$/.test(d);

/**
 * Runtime members known to only read the arrays and buffers they take, during the call: GL and
 * GLU calls other than the getters, generators, pixel reads, residency queries and GLU's image
 * scaling and projections. The rest may write them, and what they wrote comes back.
 */
function readsBuffersOnly(e: External): boolean {
    return /^glu?[A-Z]/.test(e.member) && !/^glu?(Get|Gen|ReadPixels|Are|ScaleImage|Project|UnProject)/.test(e.member);
}

/**
 * How many bytes from its position a GL call reads of its buffer argument `i`, as an expression of
 * the wrapper's arguments, where the call says (as std's render-codec takes them); else -1, to the
 * capacity. A heap buffer crosses as a copy of just those (nioIn).
 */
function nioSpan(e: External, i: number): string {
    if (e.member === 'glBufferDataARB' && i === 2) return 'a1';
    if (e.member === 'glBufferSubDataARB' && i === 3) return 'a2';
    // GL_UNSIGNED_BYTE, GL_UNSIGNED_SHORT, GL_UNSIGNED_INT indices
    if (e.member === 'glDrawElements' && i === 3) return '(a2 === 5121 ? a1 : a2 === 5123 ? a1 * 2 : a2 === 5125 ? a1 * 4 : -1)';
    return '-1';
}

const TYPED: Record<string, string> = {
    '[Z': 'Uint8Array', '[B': 'Int8Array', '[S': 'Int16Array', '[C': 'Uint16Array',
    '[I': 'Int32Array', '[J': 'BigInt64Array', '[F': 'Float32Array', '[D': 'Float64Array',
};

/** How an array argument comes back: the whole array, the `(buf, off, len)` range, or not at all. */
interface ArrayPlan {
    /**
     * in: read only; out: write only; copy: a copy kept by the callee; inout: unknown, both ways;
     * keep: kept by the callee and read (or written) later, while the client keeps writing it:
     * one copy per wasm array, brought up to date when the runtime reads it (jvm/kept-arrays)
     */
    mode: 'in' | 'out' | 'copy' | 'inout' | 'keep';
    /** parameter index of the offset into the array, and of the length (of the range used) */
    off?: number;
    len?: number;
}

/** Runtime classes whose constructor keeps its primitive array as the object's storage. */
const KEEPS_ARRAYS = ['DataBufferInt', 'MemoryImageSource'];

/** How each primitive-array argument of a runtime member is used, so only what is needed crosses. */
function arrayPlans(e: External): Map<number, ArrayPlan> {
    const plans = new Map<number, ArrayPlan>();
    const p = e.params;
    const num = (i: number) => /^[IDJ]$/.test(p[i] ?? '');
    const range = (i: number) => num(i + 1) && num(i + 2);
    const arrays = p.map((d, i) => (isPrimArray(d) ? i : -1)).filter((i) => i >= 0);
    // decompress(dest, destLen, src, srcLen, srcOff) (BZip2): writes dest, reads src
    if (e.member === 'decompress' && e.symbol === 'Bzip2Wasm') {
        plans.set(0, { mode: 'out', len: 1 });
        plans.set(2, { mode: 'in', off: 4, len: 3 });
        return plans;
    }
    // a waited-for call: other threads run meanwhile and reuse linear memory, so no views
    const viewsOk = !e.await && e.kind !== 'new';
    const keeps = (e.kind === 'new' && KEEPS_ARRAYS.includes(e.symbol)) || (e.symbol === 'MemoryImageSource' && e.member === 'newPixels');
    for (const i of arrays) {
        if (keeps) plans.set(i, { mode: 'keep' });
        else if (e.kind === 'new') plans.set(i, { mode: 'copy' });
        else if (['read', 'readFully'].includes(e.member) && i === 0 && range(0)) plans.set(i, { mode: 'out', off: 1, len: 2 });
        // read only: streams' write, digests' update, NIO buffers' put(src[, off, len]) (D3D
        // shader constants go through FloatBuffer.put per draw)
        else if (['write', 'update', 'fromBytesRange', 'fromBytes', 'setPixels', 'put'].includes(e.member)) {
            const r = e.member !== 'setPixels' && range(i) ? { off: i + 1, len: i + 2 } : {};
            plans.set(i, viewsOk ? { mode: 'in', ...r } : { mode: 'copy' });
        }
        // JOGL's GL and GLU calls other than the getters and generators only read their arrays,
        // at once (std's GL driver copies what it keeps, as for jaggl's natives)
        else if (readsBuffersOnly(e)) plans.set(i, viewsOk ? { mode: 'in' } : { mode: 'copy' });
        else plans.set(i, { mode: 'inout' });
    }
    return plans;
}

/** The parameter descriptors of a method descriptor, and its return descriptor. */
function parseDesc(d: string): { params: string[]; ret: string } {
    const params: string[] = [];
    let i = 1;
    while (i < d.length && d[i] !== ')') {
        const start = i;
        while (d[i] === '[') i++;
        i = d[i] === 'L' ? d.indexOf(';', i) + 1 : i + 1;
        params.push(d.slice(start, i));
    }
    return { params, ret: d.slice(i + 1) };
}

/** Array and offset argument indices, length expression and copy-back direction. No offset argument means array index zero. */
function jniArrayRange(owner: string, name: string, desc: string): { array: number; off?: number; len: string; write: boolean } | null {
    const { params } = parseDesc(desc);
    // jaclib/jagdx buffers: (array, arrayOffset, bufferOffset, length), after any handle
    const buffers = ['jaclib/memory/heap/NativeHeap', 'jaclib/memory/NativeBuffer', 'jagdx/GeometryBuffer', 'jagdx/PixelBuffer'];
    if (buffers.includes(owner) && /^(put|get)(ub|i)?$/.test(name)) {
        const a = params.findIndex(isPrimArray);
        if (a >= 0 && params.length === a + 4 && params.slice(a + 1).every((p) => p === 'I')) return { array: a, off: a + 1, len: `a${a + 3}`, write: name.startsWith('get') };
    }
    // NativeHeap's offset is in the heap. Both directions start at the beginning of the Java byte array.
    if (owner === 'jaggl/memory/NativeHeap' && (name === 'put' || name === 'get') && desc === '(I[BII)V') return { array: 1, len: 'a3', write: name === 'get' };
    if (owner === 'jaggl/OpenGL' && name === 'glBufferDataARBub' && desc === '(II[BII)V') return { array: 2, off: 3, len: 'a1', write: false };
    if (owner === 'jaggl/OpenGL' && name === 'glBufferSubDataARBub' && desc === '(III[BI)V') return { array: 3, off: 4, len: 'a2', write: false };
    // Each ARB local parameter is a single vec4, often selected from a large animation table.
    if (owner === 'jaggl/OpenGL' && name === 'glProgramLocalParameter4fvARB' && desc === '(II[FI)V') return { array: 2, off: 3, len: '4', write: false };
    return null;
}

/**
 * Natives known to only read their primitive arrays (by name): GL calls other than the getters,
 * generators and pixel reads, and the jaclib/jagdx/jagex3/jagtheora natives that put, set,
 * create, copy or write from an array. The rest (and the obfuscated sw3d natives) may write them.
 */
function jniReadsArrays(owner: string, name: string): boolean {
    if (owner === 'jaggl/OpenGL' || owner === 'jaggl/opengl') return name.startsWith('gl') && !/^gl(Get|Gen|ReadPixels)/.test(name);
    return /^(put|_Create|Set|copy|write)/.test(name);
}

// ---------------------------------------------------------------- mirrors

const mirrorById = new Map(ir.mirrors.map((m) => [m.class, m]));
const classIdOf = (c: string) => meta.classIds[c];
const depth = (m: Mirror): number => (m.super ? 1 + depth(mirrorById.get(m.super)!) : 0);
const ordered = [...ir.mirrors].sort((a, b) => depth(a) - depth(b) || a.class.localeCompare(b.class));

/** wasm -> JS for a mirror's results and field reads. */
function wIn(d: string, v: string): string {
    if (d === 'Z') return `(${v} !== 0)`;
    if (d === 'Ljava/lang/String;') return v;
    if (isRef(d)) return `$rt.jniIn(${v}, ${JSON.stringify(d)})`;
    return v;
}
/** JS -> wasm for a mirror's arguments and field writes. */
function wOut(d: string, v: string): string {
    if (d === 'Z') return `(${v} ? 1 : 0)`;
    if (d === 'J') return `$rt.toLong(${v})`;
    if (d === 'Ljava/lang/String;') return `$rt.fromJs(${v})`;
    if (isRef(d)) return `$rt.jniOut(${v}, ${JSON.stringify(d)})`;
    return `$rt.toNum(${v})`;
}

const mirrorClasses: string[] = [];
const mirrorNames = new Set<string>();
for (const m of ordered) {
    const id = classIdOf(m.class);
    if (id === undefined) continue; // not in the module
    mirrorNames.add(m.name);
    const members: string[] = [];
    const base = m.super ? mirrorById.get(m.super)!.name : m.extends ? mirrorMods.sym(...(m.extends.split('#') as [string, string])) : '$rt.Mirror';
    // construction: internally `new X(WRAP, w, args)`; from JavaScript `new X(...)`, a `$new` factory
    const news = m.news.filter((n) => exported.has(n));
    if (m.extends) {
        members.push(`    constructor(tag: any, w: any, args: any[]) { if (tag !== $rt.WRAP) return ${m.name}.$new(...arguments); super(...(args ?? [])); this.$w = w; }`);
    } else if (news.length) {
        members.push(`    constructor(...a: any[]) { if (a[0] !== $rt.WRAP) return ${m.name}.$new(...a); super(...a); }`);
    }
    if (news.length || m.extends) {
        const cases = news.map((n) => {
            const { params } = parseDesc(n.slice(n.indexOf('$new') + 4));
            const conv = params.map((d, i) => wOut(d, `a[${i}]`));
            return `if (a.length === ${params.length}) return $rt.toJs($rt.ex.${exp(n)}(${conv.join(', ')}));`;
        });
        members.push(`    static $new(...a: any[]): any { ${cases.join(' ')} throw new Error('[lazarus] no constructor of ${m.name} for ' + a.length + ' arguments from JavaScript'); }`);
    }
    for (const f of m.fields) {
        if (!exported.has(f.get)) continue;
        const st = f.static ? 'static ' : '';
        const self = f.static ? '' : 'this.$w';
        members.push(`    ${st}get ${f.name}() { return ${wIn(f.desc, `$rt.ex.${exp(f.get)}(${self})`)}; }`);
        members.push(`    ${st}set ${f.name}(v: any) { $rt.ex.${exp(f.set)}(${self}${self ? ', ' : ''}${wOut(f.desc, 'v')}); }`);
    }
    for (const mm of m.methods) {
        if (!exported.has(mm.export)) continue;
        const args = mm.params.map((_, i) => `a${i}`);
        const conv = mm.params.map((d, i) => wOut(d, `a${i}`));
        const st = mm.static ? 'static ' : '';
        const callArgs = [...(mm.static ? [] : ['this.$w']), ...conv].join(', ');
        const hasArrays = mm.params.some((d) => d.startsWith('['));
        // the other overload's call, as the TypeScript's guard makes it
        const guard = (a0: string) => (mm.guard ? `if (typeof ${a0} !== 'number') return super.${mm.name}(${a0}); ` : '');
        if (mm.async) {
            members.push(`    ${st}${mm.name}(${args.join(', ')}) { ${guard('a0')}return $rt.promisingExport(${JSON.stringify(exp(mm.export))})(${callArgs}).then((v: any) => ${wIn(mm.ret, 'v')}); }`);
        } else if (hasArrays) {
            // arrays go and come back through the generic path (copies kept in step)
            members.push(`    ${st}${mm.name}(...a: any[]) { ${guard('a[0]')}return $rt.callIn(${JSON.stringify(exp(mm.export))}, ${mm.static ? 'undefined' : 'this.$w'}, a, ${JSON.stringify(mm.params)}, ${JSON.stringify(mm.ret)}); }`);
        } else {
            const call = `$rt.ex.${exp(mm.export)}(${callArgs})`;
            members.push(`    ${st}${mm.name}(${args.join(', ')}) { ${guard('a0')}if ($rt.jni.depth > 0) return $rt.callIn(${JSON.stringify(exp(mm.export))}, ${mm.static ? 'undefined' : 'this.$w'}, [${args.join(', ')}], ${JSON.stringify(mm.params)}, ${JSON.stringify(mm.ret)}); return ${wIn(mm.ret, call)}; }`);
        }
    }
    mirrorClasses.push(`export class ${m.name} extends ${base} {\n${members.join('\n')}\n}`);
}
const marks = ordered
    .filter((m) => classIdOf(m.class) !== undefined && m.marks.length)
    .map((m) => `markInterfaces(${m.name}, ${m.marks.map((n) => JSON.stringify(n)).join(', ')});`);
const factories = ordered
    .filter((m) => classIdOf(m.class) !== undefined)
    .map((m) => `    ${classIdOf(m.class)}: (w: any, args: any[]) => new ${m.name}($rt.WRAP, w, args),`);
const byClass = ordered.filter((m) => classIdOf(m.class) !== undefined).map((m) => `    ${JSON.stringify(m.class)}: ${m.name},`);

// the JS-side modules, run here against the mirrors: their runtime imports merged, their client
// imports (from '.') being the mirrors themselves
const stdImports = new Map<string, Set<string>>();
const jsBodies: string[] = [];
const tokenNames = new Set(ir.interfaces.map((i) => i.name));
for (const name of ir.jsModules) {
    const file = join(srcDir, `${name}.ts`);
    if (!existsSync(file)) continue;
    const text = readFileSync(file, 'utf8');
    const body: string[] = [];
    for (const line of text.split('\n')) {
        const im = /^import (type )?\{([^}]*)\} from '([^']+)';/.exec(line);
        if (im) {
            if (im[1] || im[3] === '.' || im[3].startsWith('./$')) continue;
            let set = stdImports.get(im[3]);
            if (!set) stdImports.set(im[3], (set = new Set()));
            for (const n of im[2].split(',').map((x) => x.trim()).filter(Boolean)) set.add(n);
            continue;
        }
        if (line.startsWith('import ') || line.startsWith('//')) continue;
        body.push(line);
    }
    jsBodies.push(`// ---- ${name}.ts\n${body.join('\n').trim()}`);
}
for (const [, names] of stdImports) {
    for (const n of names) {
        const local = n.includes(' as ') ? n.split(' as ')[1].trim() : n;
        if (mirrorNames.has(local) || tokenNames.has(local)) throw new Error(`glue: ${local} is both a client class and a runtime import of the JS-side modules`);
    }
}
for (const n of ['markInterfaces', 'interfaceToken']) {
    let set = stdImports.get('./std/jvm/interfaces');
    if (!set) stdImports.set('./std/jvm/interfaces', (set = new Set()));
    set.add(n);
}

const mirrorsOut = `// Generated by rs-lazarus std/tools/wasm/glue.ts: the JavaScript side of the WasmGC build's
// client classes (their mirrors), and the JS-side modules run against them. Regenerating
// overwrites this file.
/* eslint-disable */
// @ts-nocheck
import * as $rt from './wasm-rt';
${mirrorMods.lines([...stdImports].map(([p, names]) => `import { ${[...names].join(', ')} } from '${p}';`))}

${ir.interfaces.map((i) => `export const ${i.name} = interfaceToken(${JSON.stringify(i.token)});`).join('\n')}

${mirrorClasses.join('\n\n')}

${marks.join('\n')}

/** Mirror class by IR class id (static natives' receiver). */
export const MIRROR_BY_CLASS: Record<string, any> = {
${byClass.join('\n')}
};

$rt.setMirrors({
${factories.join('\n')}
});

${jsBodies.join('\n\n')}
`;

// ---------------------------------------------------------------- imports

/** A runtime member's key in the import object: the short name the module imports it by. */
function stdKey(e: External): string {
    return JSON.stringify(imp('std', e.key)!);
}
/** What ?wasmdebug logs for a runtime member: its full key in dev builds (--names). */
function debugLabel(e: External): string {
    return JSON.stringify(debugNames ? e.key : imp('std', e.key)!);
}

const std: string[] = [];
const jniMethods: string[] = [];
let usesJni = false;
for (const e of ir.externals) {
    if (!importedKeys.has(e.key)) continue; // unreachable in the module
    const ps = e.params.map((_, i) => `a${i}`);
    if (e.kind === 'jni' || e.kind === 'jnistatic') {
        // a native through the JNI bridge: `JniMethod.call(self, ...args)` as the TypeScript calls it
        usesJni = true;
        const at = e.member.indexOf('(');
        const name = e.member.slice(0, at);
        const jdesc = e.member.slice(at);
        const j = parseDesc(jdesc);
        const jm = `J${jniMethods.length}`;
        jniMethods.push(`const ${jm} = new JniMethod(${JSON.stringify(e.symbol)}, ${JSON.stringify(name)}, ${JSON.stringify(jdesc)});`);
        // Give the native the arrays or ranges it reads, and copy back any range it writes.
        const readOnly = jniReadsArrays(e.symbol, name);
        const range = jniArrayRange(e.symbol, name, jdesc);
        const conv = e.params.map((d, i) => {
            if (d === 'Z') return `a${i} !== 0`;
            if (range?.array === i || (readOnly && isPrimArray(d))) return `v${i}`;
            if (!isRef(d)) return `a${i}`;
            const param = j.params[i] ?? d;
            if (e.symbol === 'jaggl/opengl' && param === 'Ljava/lang/Object;') return `legacyGLIn(a${i}, ${readOnly})`;
            return `jniIn(a${i}, ${JSON.stringify(param)})`;
        });
        const off = range?.off === undefined ? '0' : `a${range.off}`;
        if (range?.off !== undefined) conv[range.off] = 'arrayOffset';
        const rangePre = range
            ? `const [v${range.array}, arrayOffset] = rangeView(a${range.array}, '${e.params[range.array]}', ${off}, ${range.len}); `
            : '';
        const viewed = readOnly ? e.params.map((d, i) => (isPrimArray(d) && !(range && i === range.array) ? i : -1)).filter((i) => i >= 0) : [];
        const viewPre =
            viewed.length === 1
                ? `const v${viewed[0]} = view1(a${viewed[0]}, '${e.params[viewed[0]]}'); `
                : viewed.length
                  ? `const [${viewed.map((i) => `v${i}`).join(', ')}] = viewsIn([${viewed.map((i) => `[a${i}, '${e.params[i]}', 0, -1]`).join(', ')}]); `
                  : '';
        const rangeBack = range && range.write ? `rangeBack(a${range.array}, v${range.array}, '${e.params[range.array]}', ${off}, ${range.len});` : '';
        // a static native's receiver, its class's mirror: looked up once
        if (e.kind === 'jnistatic') jniMethods.push(`const ${jm}s = ${e.module ? `MIRROR_BY_CLASS[${JSON.stringify(e.module)}] ?? null` : 'null'};`);
        const self = e.kind === 'jni' ? 'toJs(r)' : `${jm}s`;
        const returning = (call: string, back: string): string => {
            if (back) return `const rv = ${call}; ${back} return ${e.ret === 'V' ? '' : e.ret === 'Z' ? 'rv ? 1 : 0' : 'rv'};`;
            if (e.ret === 'V') return `${call}; return;`;
            if (e.ret === 'Z') return `return ${call} ? 1 : 0;`;
            if (e.ret === 'J') return `return toLong(${call});`;
            if (e.ret === 'I') return `return toNum(${call}) | 0;`;
            if (e.ret === 'F' || e.ret === 'D') return `return toNum(${call});`;
            return `return jniOut(${call}, ${JSON.stringify(isRef(j.ret) ? j.ret : e.ret)});`;
        };
        const ret = returning(`${jm}.call(${[self, ...conv].join(', ')})`, rangeBack);
        const params = [...(e.kind === 'jni' ? ['r'] : []), ...ps];
        // a GL or Direct3D call (static, numbers only, thousands a frame): no client object or
        // array can reach it, so nothing to track; just the call
        if (e.kind === 'jnistatic' && (e.symbol === 'jaggl/OpenGL' || e.symbol.startsWith('jagdx/')) && !e.params.some(isRef) && !isRef(e.ret)) {
            std.push(`    ${stdKey(e)}: (${params.join(', ')}) => { ${ret} },`);
            continue;
        }
        // linked to a library compiled to WebAssembly (sw3d, hw3d, jagtheora): its arrays go as
        // they are (jni.lib: jniIn leaves them), and JNI copies just the ranges it asks for; nothing
        // is copied out before the call or back after it
        const libConv = e.params.map((d, i) => (d === 'Z' ? `a${i} !== 0` : isRef(d) ? `jniIn(a${i}, ${JSON.stringify(j.params[i] ?? d)})` : `a${i}`));
        const libRet = returning(`${jm}.call(${[self, ...libConv].join(', ')})`, '');
        std.push(
            `    ${stdKey(e)}: (${params.join(', ')}) => { const lib = jni.lib; jni.depth++; try { if (jni.moduleArrays && ${jm}.library) { jni.lib = true; ${libRet} } jni.lib = false; ${viewPre}${rangePre}${ret} } finally { jni.lib = lib; jniExit(); } },`,
        );
        continue;
    }
    const recv = ['virtual', 'getfield', 'putfield', 'super'].includes(e.kind) || (e.kind === 'spawn' && e.symbol === 'this') ? ['r'] : [];
    const params = [...recv, ...ps];
    const conv = e.params.map((d, i) => argIn(d, `a${i}`));
    // the module's java.nio buffers go as std buffers standing in for them (nioIn), and what the
    // runtime did to them comes back after the call (nioBack). A spawn calls the client: its
    // buffers stay the module's.
    const nioParams = e.kind === 'spawn' ? [] : e.params.map((d, i) => (isNio(d) ? i : -1)).filter((i) => i >= 0);
    for (const i of nioParams) conv[i] = `n${i}`;
    if (e.kind !== 'spawn' && isNio(e.ret)) {
        throw new Error(`${e.key}: the runtime would give the client a java.nio buffer of std's, which the module's java.nio (tools/wasm/runtime/java/nio) cannot take`);
    }
    const arrays = e.params.map((d, i) => (isPrimArray(d) ? i : -1)).filter((i) => i >= 0);
    // the runtime module of the member, imported even when only the receiver is used (virtual
    // calls, field accesses): it may register what the client finds by reflection. A spawn's
    // module is the client class, which is no module here.
    const receiverOnly = ['virtual', 'getfield', 'putfield'].includes(e.kind) || (e.kind === 'super' && e.member === '<init>');
    if (receiverOnly && e.module !== '$glue' && e.module !== '$lib') bootMods.sideEffects.add(entryPoint(e.module));
    const target = receiverOnly || e.module === '$glue' || e.kind === 'spawn' ? null : bootMods.sym(e.module, e.symbol);
    // the receiver: a plain runtime object (JOGL's GL) as it is, else its mirror or peer
    const self = plainRuntime(`L${e.module}#${e.symbol};`) ? 'r' : 'toJs(r)';
    let call: string;
    switch (e.kind) {
        case 'static':
            if (e.module === '$glue') call = `GLUE.${e.symbol}.${e.member}(${conv.join(', ')})`;
            else call = e.member ? `${target}.${e.member}(${conv.join(', ')})` : `${target}(${conv.join(', ')})`;
            break;
        case 'virtual':
            call = `${self}.${e.member}(${conv.join(', ')})`;
            break;
        case 'new':
            call = e.module === '$glue' ? `GLUE.${e.symbol}.new_()` : `new ${target}(${conv.join(', ')})`;
            break;
        case 'getstatic':
            call = `${target}.${e.member}`;
            break;
        case 'putstatic':
            call = `(${target}.${e.member} = ${conv[0]})`;
            break;
        case 'getfield':
            call = `${self}.${e.member}`;
            break;
        case 'putfield':
            call = `(${self}.${e.member} = ${conv[0]})`;
            break;
        case 'instanceof':
            call = `instanceOf(a0, ${target}, ${JSON.stringify(e.symbol)})`;
            break;
        case 'cast':
            call = `castTo(a0, ${target}, ${JSON.stringify(e.symbol)})`;
            break;
        case 'super':
            if (e.member === '<init>') call = `makePeer(r, [${conv.join(', ')}])`;
            else call = `${target}.prototype.${e.member}.call(toJs(r)${conv.length ? ', ' : ''}${conv.join(', ')})`;
            break;
        case 'spawn': {
            const full = `${e.module}.${e.member}(${e.params.join('')})${e.ret}`;
            call = `spawn(${JSON.stringify(exp(full))}, [${params.join(', ')}])`;
            break;
        }
        default:
            call = `unsupported(${JSON.stringify(e.key)})`;
    }
    let pre = '';
    let post = '';
    let callExpr = call;
    const objArrays = e.params.map((d, i) => (d.startsWith('[') && !isPrimArray(d) ? i : -1)).filter((i) => i >= 0);
    if (objArrays.length && !arrays.length && e.kind !== 'spawn') {
        const args = conv.slice();
        for (const i of objArrays) {
            pre += `const o${i} = jniIn(a${i}, ${JSON.stringify(e.params[i])}); `;
            post += `objBack(a${i}, o${i}, ${JSON.stringify(e.params[i])}); `;
            args[i] = `o${i}`;
        }
        callExpr = call.replace(conv.join(', '), args.join(', '));
    }
    if (arrays.length && e.kind !== 'spawn') {
        const plans = arrayPlans(e);
        const args = conv.slice();
        const views: number[] = [];
        const pres: string[] = [];
        const posts: string[] = [];
        for (const i of arrays) {
            const d = e.params[i];
            const C = TYPED[d];
            const p = plans.get(i)!;
            switch (p.mode) {
                case 'in':
                    // read only: pass the range the runtime consumes
                    views.push(i);
                    args[i] = `t${i}`;
                    if (p.off !== undefined) args[p.off] = '0';
                    break;
                case 'out': {
                    args[i] = `t${i}`;
                    if (p.off === undefined) {
                        pres.push(`const t${i} = new ${C}(Math.max(0, a${p.len} | 0));`);
                        posts.push(`if (typeof rv === 'number' && rv > 0) arrBackAt(a${i}, t${i}, '${d}', 0, rv);`);
                        break;
                    }
                    // Only rebase valid reads. On a bad range the stream must see the original
                    // arguments so it can reject the call before consuming any input.
                    const off = `a${p.off}`, len = `a${p.len}`;
                    pres.push(`const valid${i} = a${i} != null && ${off} >= 0 && ${len} >= 0 && ${off} <= ex.$arrLen(a${i}) - ${len};`);
                    pres.push(`const t${i} = valid${i} ? new ${C}(${len}) : arrToJs(a${i}, '${d}');`);
                    args[p.off] = `valid${i} ? 0 : ${off}`;
                    posts.push(`if (valid${i}) { if (typeof rv === 'number' && rv > 0) arrBackAt(a${i}, t${i}, '${d}', ${off}, rv); else if (rv === undefined) arrBackAt(a${i}, t${i}, '${d}', ${off}, ${len}); }`);
                    break;
                }
                case 'copy':
                    pres.push(`const t${i} = arrToJs(a${i}, '${d}');`);
                    args[i] = `t${i}`;
                    break;
                case 'keep':
                    pres.push(`const t${i} = keep(a${i}, '${d}');`);
                    args[i] = `t${i}`;
                    break;
                default:
                    pres.push(`const t${i} = arrToJs(a${i}, '${d}');`);
                    args[i] = `t${i}`;
                    posts.push(`arrBack(a${i}, t${i}, '${d}');`);
            }
        }
        if (views.length === 1 && plans.get(views[0])!.off === undefined && plans.get(views[0])!.len === undefined) {
            // one whole array (glLightfv's): viewsIn without the bookkeeping
            pres.unshift(`const t${views[0]} = view1(a${views[0]}, '${e.params[views[0]]}');`);
        } else if (views.length) {
            const specs = views.map((i) => {
                const p = plans.get(i)!;
                return `[a${i}, '${e.params[i]}', ${p.off !== undefined ? `a${p.off}` : '0'}, ${p.len !== undefined ? `a${p.len}` : '-1'}]`;
            });
            pres.unshift(`const [${views.map((i) => `t${i}`).join(', ')}] = viewsIn([${specs.join(', ')}]);`);
        }
        pre = pres.join(' ');
        callExpr = call.replace(conv.join(', '), args.join(', '));
        const retain = e.kind === 'new' && e.symbol === 'PixelGrabber' ? `retain(rv, a5, t5, '[I');` : '';
        post = `${posts.join(' ')} ${retain}`;
    } else if (e.kind === 'virtual' && e.member === 'grabPixels') {
        post = 'restore(r);';
    }
    if (nioParams.length) {
        // prepare the runtime's NIO arguments before invoking it
        pre = `${nioParams.map((i) => `const n${i} = nioIn(a${i}, ${nioSpan(e, i)});`).join(' ')} ${pre}`;
        if (!readsBuffersOnly(e)) post = `${post} ${nioParams.map((i) => `nioBack(a${i}, n${i});`).join(' ')}`;
    }
    const fn = e.await
        ? `new WebAssembly.Suspending(async (${params.join(', ')}) => { ${pre} const tw = DEBUG ? awaitStart(${debugLabel(e)}) : 0; const rv = await ${callExpr}; if (DEBUG) awaitEnd(${debugLabel(e)}, tw); ${post} return ${retOut(e.ret, 'rv')}; })`
        : pre || post
          ? `(${params.join(', ')}) => { ${pre} const rv = ${callExpr}; ${post} return ${retOut(e.ret, 'rv')}; }`
          : `(${params.join(', ')}) => ${retOut(e.ret, callExpr)}`;
    std.push(`    ${stdKey(e)}: ${fn},`);
}

// boot.ts without its client imports (the mirrors) and the JS-side modules (in wasm-mirrors.ts),
// run once the module is ready
const bootTs = readFileSync(join(srcDir, 'boot.ts'), 'utf8');
const bootImports: string[] = [];
const bootBody: string[] = [];
let bootClientNames: string[] = [];
for (const line of bootTs.split('\n')) {
    if (line.startsWith('import ')) {
        const fromDot = /^import \{([^}]*)\} from '\.';/.exec(line);
        if (fromDot) {
            bootClientNames = fromDot[1].split(',').map((x) => x.trim()).filter(Boolean);
            continue;
        }
        if (/^import '\.\/\$/.test(line)) continue;
        bootImports.push(line);
    } else if (!line.startsWith('//')) bootBody.push(line);
}

const NPE = bootMods.sym('java/lang/NullPointerException', 'NullPointerException');
const CCE = bootMods.sym('java/lang/ClassCastException', 'ClassCastException');
// Exceptions the project may not carry (the decompiler vendors only the std classes the client
// uses): a client that never names one cannot tell it from the TypeScript build's class-less
// RangeError, which it is then thrown as.
function javaException(path: string, message: string): string {
    const name = path.slice(path.lastIndexOf('/') + 1);
    if (!existsSync(join(srcDir, 'std', `${path}.ts`))) return `new RangeError(${JSON.stringify(message ? `${name}: ${message}` : name)})`;
    return `new ${bootMods.sym(path, name)}(${message ? JSON.stringify(message) : ''})`;
}
const newASE = javaException('java/lang/ArrayStoreException', '');
const newNASE = javaException('java/lang/NegativeArraySizeException', '');
const newCopyBounds = javaException('java/lang/ArrayIndexOutOfBoundsException', '');
const jniMod = usesJni ? bootMods.alias('jvm/jni') : null;
// try bodies run behind a trampoline that turns a wasm trap into the Java exception. One whose
// body may suspend runs on a stack of its own and is waited for (the caller sets its fiber again
// after: glue.fiber_get / fiber_set).
const objectOps = bootMods.sym('jvm/object', 'ObjectOps');
// the current fiber: the module's env.fiber global, which the runtime's ObjectOps keeps it in too
if (!readFileSync(join(srcDir, 'std/jvm/object.ts'), 'utf8').includes('useFiberCell')) {
    throw new Error(`${srcDir}/std is older than this glue (no useFiberCell in jvm/object.ts): decompile the project again`);
}
const useFiberCell = bootMods.sym('jvm/object', 'useFiberCell');
// java.lang.Runtime.gc() trims the soft references' pins: the module's own too (its SoftReference)
const softTrimExport = exportNames.get('$wasm/java/lang/ref/SoftReference.trimPinned(D)V');
const softTrim = softTrimExport && readFileSync(join(srcDir, 'std/java/lang/ref/SoftReference.ts'), 'utf8').includes('trimHooks')
    ? `${bootMods.sym('java/lang/ref/SoftReference', 'SoftReference')}.trimHooks.push((f: number) => ex.${softTrimExport}(f));`
    : null;
// native memory (sun.misc.Unsafe and direct buffers' addresses): the module's memory 0, and its
// allocator, natives/memory's, which takes back what is freed (the decompiler vendors it for a
// client whose module allocates there). A module that allocates none gets a memory of its own.
const nativeMemMod = existsSync(join(srcDir, 'std/natives/memory.ts')) ? bootMods.alias('natives/memory') : null;
if (nativeMemMod === null && (imp('glue', 'native_alloc') !== undefined || imp('glue', 'native_free') !== undefined)) {
    throw new Error(`${srcDir}/std has no natives/memory.ts, whose allocator the module's native memory needs (java.nio's direct buffers, Unsafe): decompile the project again`);
}
const nativeMemory = nativeMemMod ? `${nativeMemMod}.nativeMemory()` : 'new WebAssembly.Memory({ initial: 1 })';
// Clients with native buffers reserve a page through their allocator. In other clients the
// imported memory belongs entirely to the array bridge.
const transferAddress = nativeMemMod ? `Number(${nativeMemMod}.allocate(TRANSFER_BYTES))` : '0';
const nativeAlloc = `(size: number) => Number(${nativeMemMod}.allocate(size))`;
const nativeFree = `(address: number) => ${nativeMemMod}.free(BigInt(address))`;
// the runtime's hooks for arrays it keeps from the client (a std without them has none)
const wasmBytes = bootMods.sym('jvm/wasmAsset', 'wasmBytes');
const keptArrays = existsSync(join(srcDir, 'std/jvm/kept-arrays.ts')) ? bootMods.sym('jvm/kept-arrays', 'KeptArrays') : null;
// the module's java.nio buffers handed to runtime methods (nioIn): std's java.nio classes to stand
// in for them, native memory, and the module's Buffer.cross* exports to read them by
let nioSetup: string | null = null;
if (exportNames.has('$wasm/java/nio/Buffer.crossKind(L$wasm/java/nio/Buffer;)I') || ir.externals.some((e) => e.kind !== 'spawn' && e.params.some(isNio))) {
    if (!readFileSync(join(srcDir, 'std/java/nio/Buffer.ts'), 'utf8').includes('static external(')) {
        throw new Error(`${srcDir}/std is older than this glue (no BufferStorage.external in java/nio/Buffer.ts): decompile the project again`);
    }
    const B = 'L$wasm/java/nio/Buffer;';
    const cross: Record<string, string> = {
        kind: `crossKind(${B})I`, array: `crossArray(${B})Ljava/lang/Object;`, base: `crossBase(${B})I`, bigEndian: `crossBigEndian(${B})Z`,
        capacity: `crossCapacity(${B})I`, readOnly: `crossReadOnly(${B})Z`, position: `crossPosition(${B})I`, limit: `crossLimit(${B})I`,
        setPosition: `crossSetPosition(${B}I)V`, setLimit: `crossSetLimit(${B}I)V`,
    };
    const fns = Object.entries(cross).map(([k, m]) => {
        const short = exportNames.get(`$wasm/java/nio/Buffer.${m}`);
        if (!short) throw new Error(`the module does not export $wasm/java/nio/Buffer.${m}, which nioIn reads buffers by (front end older than this glue?)`);
        return `${k}: ex.${short}`;
    });
    const nio = (c: string) => `${c}: ${bootMods.sym(`java/nio/${c}`, c)}`;
    const typed = ['ByteBuffer', 'ShortBuffer', 'IntBuffer', 'FloatBuffer', 'CharBuffer', 'LongBuffer', 'DoubleBuffer', 'ByteOrder']
        .filter((c) => existsSync(join(srcDir, 'std/java/nio', `${c}.ts`)));
    nioSetup = `useNio({ ${typed.map(nio).join(', ')}, BufferStorage: ${bootMods.sym('java/nio/Buffer', 'BufferStorage')}, native: nativeMem, ${fns.join(', ')} });`;
}
const tryOwners = debugNames
    ? Object.fromEntries((meta.tries ?? []).flatMap((t) => (imp('glue', `try:${t[0]}`) ? [[imp('glue', `try:${t[0]}`)!, `try:${t[0]} ${t[1] ? 'async ' : ''}${t[2] ?? ''}`]] : [])))
    : {};
const tries: Array<[string, string]> = (meta.tries ?? []).map(([n, suspends]) => [
    `try:${n}`,
    suspends
        ? `new WebAssembly.Suspending(async (...a: any[]) => { try { return await promisingExport("$try${n}")(...a); } catch (e) { throw javaTrap(e); } })`
        : `(...a: any[]) => { try { return ex.$try${n}(...a); } catch (e) { throw javaTrap(e); } }`,
]);

/** The glue helpers the module may import (glue.*), by full name. */
const glueHelpers: Array<[string, string]> = [
    ['throw', `(kind: number) => {
            if (kind === 0) throw new ${NPE}();
            if (kind === 1) throw new RangeError('ArrayIndexOutOfBoundsException');
            if (kind === 3) throw ${newASE};
            if (kind === 4) throw new ${CCE}();
            if (kind === 5) throw ${newCopyBounds};
            throw new RangeError('ArithmeticException: / by zero');
        }`],
    // the module's runtime classes' native memory (tools/wasm/runtime/$native.ts): direct buffers
    ['native_alloc', nativeAlloc],
    ['native_free', nativeFree],
    // the module's monitors (tools/wasm/runtime/$monitor.ts): the scheduler's checkpoint, a wait
    // for a monitor (until monitor_release), and Object.wait (std's, which notify wakes)
    ['monitor_checkpoint', `new WebAssembly.Suspending((f: number) => ${bootMods.sym('jvm/thread-scheduler', 'backgroundCheckpoint')}(f))`],
    ['monitor_block', `new WebAssembly.Suspending((o: any) => new Promise<void>((resolve) => {
            let q = monitorQueues.get(o);
            if (q === undefined) monitorQueues.set(o, (q = []));
            q.push(resolve);
        }))`],
    ['monitor_release', `(o: any) => {
            const resolve = monitorQueues.get(o)?.shift();
            if (resolve) resolve();
        }`],
    ['monitor_wait', `new WebAssembly.Suspending((o: any, t: bigint, f: number) => ${objectOps}.wait(toJs(o), t, f))`],
    // the module's SoftReference: past half the JS heap's limit, let go of half its pins
    ['memory_pressure', `() => {
            const m = (performance as any).memory;
            return m && m.jsHeapSizeLimit > 0 && m.usedJSHeapSize > m.jsHeapSizeLimit / 2 ? 0.5 : 0;
        }`],
    // SoftReference.ts's weakRefTo / derefWeak in the module's own SoftReference: raw references
    ['weak_new', `(x: any) => (typeof x === 'object' && x !== null) || typeof x === 'function' ? new WeakRef(x) : null`],
    ['weak_deref', `(w: any) => (w === null ? null : (w.deref() ?? null))`],
    ['caught', `(e: any) => {
            if (DEBUG) console.log('[wasm] caught:', e);
        }`],
    ['concat', '(a: any, b: any) => strOf(a) + strOf(b)'],
    ['str_of', '(a: any) => strOf(a)'],
    ['box_i', '(v: number) => v'],
    ['box_d', '(v: number) => v'],
    ['box_j', '(v: bigint) => v'],
    ['unbox_i', '(v: any) => toNum(v) | 0'],
    ['unbox_d', '(v: any) => toNum(v)'],
    ['unbox_j', '(v: any) => toLong(v)'],
    ['fmod', '(a: number, b: number) => a % b'],
    ['same', '(a: any, b: any) => a === b'],
    // System.currentTimeMillis / nanoTime as numbers (the module makes them longs)
    ['millis', '() => Date.now()'],
    ['nanos', "typeof performance !== 'undefined' ? () => Math.round(performance.now() * 1_000_000) : () => Date.now() * 1_000_000"],
    ['fiber_get', `() => ${objectOps}.fiber()`],
    ['fiber_set', `(f: number) => ${objectOps}.setFiber(f)`],
    // ObjectOps.trackFinalizer: the object's \`$fin\` bag and its class's number for \`$fin.run\`,
    // which calls finalize() on a stand-in over the bag once the object is collected
    ['fin_track', `(() => {
            const finalizers = new FinalizationRegistry(([bag, k]: [any, number]) => {
                try {
                    ex.${exportNames.get('$fin.run(ILjava/lang/Object;)V') ?? '$none'}(k, bag);
                } catch (err) {
                    console.error('[lazarus] Finalizer error in ' + (${JSON.stringify(ir.finClasses ?? [])}[k] ?? k) + ':', err);
                }
            });
            return (o: any, bag: any, k: number) => finalizers.register(o, [bag, k]);
        })()`],
    ...tries,
];
const glueKnown = new Set(glueHelpers.map(([n]) => n));
for (const [m, full] of meta.imports) {
    if (m === 'glue' && !glueKnown.has(full)) throw new Error(`glue: the module imports glue.${full}, which the glue does not have`);
}
const glueEntries = glueHelpers
    .filter(([n]) => imp('glue', n) !== undefined)
    .map(([n, code]) => `        ${JSON.stringify(imp('glue', n))}: ${code},`)
    .join('\n');

// ---------------------------------------------------------------- wasm-rt.ts

const rtOut = `// Generated by rs-lazarus std/tools/wasm/glue.ts: the WasmGC build's exports and how values cross
// between the module and JavaScript. Regenerating overwrites this file.
/* eslint-disable */
// @ts-nocheck

/** The module's exports. */
export let ex: any = null;
export function setExports(e: any, arrayTransferAddress: number): void {
    ex = e;
    transferBase = arrayTransferAddress;
    bindArrayExports(e);
}
export const DEBUG = typeof location !== 'undefined' && location.search.includes('wasmdebug');
export const CLASS_NAMES: string[] = [];
for (const [n, id] of Object.entries(${JSON.stringify(meta.classIds)})) CLASS_NAMES[id as number] = n;

// ---- mirrors
/** Marks a mirror's construction from here (else JavaScript is calling a client constructor). */
export const WRAP = Symbol('lazarus.wrap');
/** The root of plain mirrors. */
export class Mirror {
    $w: any;
    constructor(_tag: any, w: any) {
        this.$w = w;
    }
}
let MIRRORS: Record<number, (w: any, args: any[]) => any> = {};
export function setMirrors(m: Record<number, (w: any, args: any[]) => any>): void {
    MIRRORS = m;
}
const peers = new WeakMap<object, any>();
/** A wasm value as JavaScript sees it: a client object as its mirror. */
export function toJs(v: any): any {
    if (v === null || v === undefined || typeof v !== 'object') return v;
    const p = peers.get(v);
    if (p !== undefined) return p;
    const id = ex.$classId(v);
    if (id < 0) return v;
    const make = MIRRORS[id];
    if (!make) return v;
    const m = make(v, []);
    peers.set(v, m);
    return m;
}
export function fromJs(v: any): any {
    if (v === undefined) return null;
    if (v !== null && typeof v === 'object') {
        if (v.$w !== undefined) return v.$w;
        // a primitive array the runtime gives as an Object (Method.invoke's result): the wasm
        // array a native call saw it as, else a copy
        if (ArrayBuffer.isView(v)) {
            const w = seenBack.get(v);
            if (w !== undefined) return w;
            const d = typedDesc(v);
            if (d) return arrFromJs(v, d);
        }
    }
    return v;
}
function typedDesc(v: any): string | null {
    if (v instanceof Int8Array) return '[B';
    if (v instanceof Int32Array) return '[I';
    if (v instanceof Int16Array) return '[S';
    if (v instanceof Uint16Array) return '[C';
    if (v instanceof Uint8Array) return '[Z';
    if (v instanceof Float32Array) return '[F';
    if (v instanceof Float64Array) return '[D';
    if (v instanceof BigInt64Array) return '[J';
    return null;
}
/** The \`super()\` call of a class extending a runtime class: makes its mirror, a runtime object. */
export function makePeer(w: any, args: any[]): void {
    const make = MIRRORS[ex.$classId(w)];
    if (!make) throw new Error('no runtime superclass for ' + CLASS_NAMES[ex.$classId(w)]);
    peers.set(w, make(w, args));
}
export function toLong(v: any): bigint {
    return typeof v === 'bigint' ? v : BigInt(Math.trunc(Number(v)));
}
export function toNum(v: any): number {
    return typeof v === 'number' ? v : typeof v === 'boolean' ? (v ? 1 : 0) : Number(v);
}

// ---- arrays
const KINDS: Record<string, [string, any]> = {
    '[Z': ['u8', Uint8Array], '[B': ['i8', Int8Array], '[S': ['i16', Int16Array], '[C': ['u16', Uint16Array],
    '[I': ['i32', Int32Array], '[J': ['i64', BigInt64Array], '[F': ['f32', Float32Array], '[D': ['f64', Float64Array],
};
/** The module's array copy exports take an absolute address in its linear memory. */
const TO_MEM: Record<string, any> = {};
const FROM_MEM: Record<string, any> = {};
function bindArrayExports(e: any): void {
    for (const k of ['i8', 'i16', 'i32', 'i64', 'f32', 'f64', 'u8', 'u16']) {
        TO_MEM[k] = e['$arrToMem_' + k];
        FROM_MEM[k] = e['$arrFromMem_' + k];
    }
}

// One WebAssembly page, reserved for the lifetime of this instance. Transfers finish
// synchronously before the JavaScript callee runs or another client thread resumes.
export const TRANSFER_BYTES = 65536;
let transferBase = 0;
let transferPage: Uint8Array | undefined;
function transferBytes(a: any, kind: string, first: number, elementSize: number, bytes: Uint8Array, intoArray: boolean): void {
    const copy = intoArray ? FROM_MEM[kind] : TO_MEM[kind];
    const heap = ex.memory.buffer;
    if (bytes.buffer === heap) {
        copy(a, first, bytes.byteLength / elementSize, bytes.byteOffset);
        return;
    }
    // Native allocations may grow memory between calls and detach the previous view.
    if (transferPage?.buffer !== heap) transferPage = new Uint8Array(heap, transferBase, TRANSFER_BYTES);
    const page = transferPage;
    for (let pos = 0; pos < bytes.byteLength; pos += TRANSFER_BYTES) {
        const size = Math.min(TRANSFER_BYTES, bytes.byteLength - pos);
        const offset = first + pos / elementSize;
        if (intoArray) {
            page.set(bytes.subarray(pos, pos + size));
            copy(a, offset, size / elementSize, transferBase);
        } else {
            copy(a, offset, size / elementSize, transferBase);
            bytes.set(page.subarray(0, size), pos);
        }
    }
}

/** Copies a range into the caller's typed array, preserving JS typed-array conversions. */
function arrInto(a: any, target: any, d: string, off = 0): void {
    const [kind, C] = KINDS[d];
    const t = target instanceof C ? target : new C(target.length);
    transferBytes(a, kind, off, C.BYTES_PER_ELEMENT, new Uint8Array(t.buffer, t.byteOffset, t.byteLength), false);
    if (t !== target) target.set(t);
}
function writeArray(a: any, d: string, off: number, source: any): void {
    const [kind, C] = KINDS[d];
    const t = source instanceof C ? source : new C(source);
    transferBytes(a, kind, off, C.BYTES_PER_ELEMENT, new Uint8Array(t.buffer, t.byteOffset, t.byteLength), true);
}
export function arrToJs(a: any, d: string, off = 0, len?: number): any {
    if (a === null || a === undefined) return null;
    const C = KINDS[d][1];
    const t = new C(len ?? (ex.$arrLen(a) - off));
    arrInto(a, t, d, off);
    return t;
}

/** Small read-only native arguments (e.g. GL matrices) have fixed length. Keep both byte
 * views across calls so each draw only copies the values which may have changed. */
interface ArgumentView {
    descriptor: string;
    array: any;
    bytes: Uint8Array;
    page: Uint8Array;
    copy: (a: any, first: number, length: number, address: number) => void;
}
const view1Cache = new WeakMap<object, ArgumentView>();
export function view1(a: any, d: string): any {
    if (a === null || a === undefined) return null;
    let t = view1Cache.get(a);
    if (t === undefined || t.descriptor !== d) {
        const n = ex.$arrLen(a);
        if (n >= 256) return arrToJs(a, d, 0, n);
        const [kind, C] = KINDS[d];
        const array = new C(n);
        const bytes = new Uint8Array(array.buffer);
        const page = new Uint8Array(ex.memory.buffer, transferBase, bytes.length);
        t = { descriptor: d, array, bytes, page, copy: TO_MEM[kind] };
        view1Cache.set(a, t);
    } else if (t.page.buffer !== ex.memory.buffer) {
        // Growth detaches the page, but the JS argument must survive a native allocation.
        t.page = new Uint8Array(ex.memory.buffer, transferBase, t.bytes.length);
    }
    if (t.bytes.length !== 0) {
        t.copy(a, 0, t.array.length, transferBase);
        t.bytes.set(t.page);
    }
    return t.array;
}
/** JS owns the argument views so a native allocation can grow memory during the call. */
export function viewsIn(specs: Array<[any, string, number, number]>): any[] {
    return specs.map(([a, d, off, len]) => arrToJs(a, d, off, len < 0 ? undefined : len));
}
/** Pass just the JNI range at offset zero. Invalid arguments reach the native with their original offset. */
export function rangeView(a: any, d: string, off: number, len: number): [any, number] {
    if (a === null || a === undefined) return [null, off];
    if (off < 0 || len < 0 || off + len > ex.$arrLen(a)) return [arrToJs(a, d), off];
    return [arrToJs(a, d, off, len), 0];
}
export function rangeBack(a: any, t: any, d: string, off: number, len: number): void {
    if (a === null || a === undefined || len <= 0) return;
    if (off >= 0 && off + len <= ex.$arrLen(a)) arrBackAt(a, t, d, off, len);
}
export function arrBack(a: any, t: any, d: string, off = 0, len?: number): void {
    if (a === null || a === undefined || t === null) return;
    writeArray(a, d, off, off === 0 && len === undefined ? t : t.subarray(off, len === undefined ? t.length : off + len));
}
export function arrBackAt(a: any, t: any, d: string, dst: number, len: number): void {
    if (a === null || a === undefined || t === null || len <= 0) return;
    writeArray(a, d, dst, len === t.length ? t : t.subarray(0, len));
}
export function arrFromJs(t: any, d: string): any {
    if (t === null || t === undefined) return null;
    // already a wasm array (one that crossed inside an Object[], as reflection passes arguments)
    if (!ArrayBuffer.isView(t)) return t;
    const a = ex['$arrNew_' + KINDS[d][0]](t.length);
    writeArray(a, d, 0, t);
    return a;
}
/** Arrays kept as runtime storage stay synchronized with the client through refreshKept / flushKept. */
const keptCopy = new WeakMap<object, any>();
const keptFrom = new WeakMap<object, [any, string]>();
export function keep(a: any, d: string): any {
    if (a === null || a === undefined) return null;
    let t = keptCopy.get(a);
    if (t === undefined) {
        t = arrToJs(a, d);
        keptCopy.set(a, t);
        keptFrom.set(t, [a, d]);
    }
    return t;
}
function keptRange(t: any, from: number, to: number): [any, string, number, number] | null {
    const k = keptFrom.get(t);
    if (k === undefined) return null;
    if (to < 0 || to > t.length) to = t.length;
    if (from < 0) from = 0;
    return to > from ? [k[0], k[1], from, to - from] : null;
}
export function refreshKeptArray(t: any, from: number, to: number): void {
    const r = keptRange(t, from, to);
    if (r === null) return;
    const [a, d, off, len] = r;
    arrInto(a, t.subarray(off, off + len), d, off);
}
export function flushKeptArray(t: any, from: number, to: number): void {
    const r = keptRange(t, from, to);
    if (r === null) return;
    const [a, d, off, len] = r;
    arrBack(a, t, d, off, len);
}

// ---- java.nio buffers
/**
 * The module's java.nio buffers (tools/wasm/runtime/java/nio) as arguments of runtime methods
 * that take a java.nio buffer (JOGL's GL): a std buffer stands in for each. A direct buffer's is
 * made once and views the same native memory, so it is live: GL keeps a vertex pointer and reads
 * it at draw time. A heap buffer's is made for the call, over a copy of the elements the call may
 * read: from the position on, to the capacity, or as many bytes as the call says it reads (span);
 * JNI reads a heap buffer only during the call too. After a call that may write its buffers
 * (nioBack), what the runtime wrote and where it moved the position and limit come back.
 */
let NIO: any = null;
const nioDirect = new WeakMap<object, any>();
/** A heap buffer's stand-in: its buffer's storage array, descriptor, first copied index, the copy, its position and limit. */
const nioHeap = new WeakMap<object, [any, string, number, any, number, number]>();
/** Element sizes by buffer kind (Buffer.storageKind): byte, short, int, float, char, long, double. */
const NIO_SIZE = [1, 2, 4, 4, 2, 8, 8];
/**
 * A typed buffer's own array descriptor and std class, indexed by Buffer.storageKind.
 */
const NIO_TYPED: Record<number, [string, string]> = { 1: ['[S', 'ShortBuffer'], 2: ['[I', 'IntBuffer'], 3: ['[F', 'FloatBuffer'], 4: ['[C', 'CharBuffer'], 5: ['[J', 'LongBuffer'], 6: ['[D', 'DoubleBuffer'] };
/** std's java.nio classes, native memory, and the module's Buffer.cross* exports (the boot's). */
export function useNio(nio: any): void {
    NIO = nio;
}
/** A std buffer of kind over a ByteBuffer's bytes in the given order, read-only if so. */
function nioView(kind: number, bytes: any, big: boolean, readOnly: boolean): any {
    const N = NIO;
    bytes.order(big ? N.ByteOrder.BIG_ENDIAN : N.ByteOrder.LITTLE_ENDIAN);
    const s = kind === 0 ? bytes : kind === 1 ? bytes.asShortBuffer() : kind === 2 ? bytes.asIntBuffer() : bytes.asFloatBuffer();
    return readOnly && kind === 3 ? s.asReadOnlyBuffer() : s;
}
export function nioIn(b: any, span: number): any {
    if (b === null || b === undefined) return null;
    const N = NIO;
    let s = nioDirect.get(b);
    if (s !== undefined) {
        // a ByteBuffer's order may have changed since
        if (s instanceof N.ByteBuffer) s.order(N.bigEndian(b) !== 0 ? N.ByteOrder.BIG_ENDIAN : N.ByteOrder.LITTLE_ENDIAN);
        s.limit(N.limit(b));
        s.position(N.position(b));
        return s;
    }
    const kind = N.kind(b), cap = N.capacity(b), big = N.bigEndian(b) !== 0, readOnly = N.readOnly(b) !== 0;
    const a = N.array(b), pos = N.position(b), lim = N.limit(b);
    if (a === null) {
        const size = cap * NIO_SIZE[kind], mem = N.native;
        // A retained GL pointer must keep the Wasm buffer and its native allocation alive.
        // The storage calls this only on creation and after memory growth.
        const storage = N.BufferStorage.external(() => new Uint8Array(mem.buffer, N.base(b) >>> 0, size));
        s = nioView(kind, N.ByteBuffer.overStorage(storage, size), big, readOnly);
        nioDirect.set(b, s);
        s.limit(lim);
        s.position(pos);
        return s;
    }
    // the elements [pos, pos + n): a byte array holds a ByteBuffer's bytes or a view's of them,
    // a typed array a typed buffer's own elements
    const base = N.base(b), elem = NIO_SIZE[kind];
    const n = span < 0 ? cap - pos : Math.min(cap - pos, Math.ceil(span / elem));
    const [d, cls] = ex.$arrKind(a) === 1 ? ['[B', 'ByteBuffer'] : NIO_TYPED[kind];
    const from = d === '[B' ? base + pos * elem : base + pos;
    const count = d === '[B' ? n * elem : n;
    const copy = arrToJs(a, d, from, count);
    if (d === '[B') s = nioView(kind, N.ByteBuffer.wrap(copy), big, readOnly);
    else s = readOnly ? N[cls].wrap(copy).asReadOnlyBuffer() : N[cls].wrap(copy);
    const l = Math.min(lim - pos, n);
    s.limit(l);
    nioHeap.set(s, [a, d, from, copy, pos, l]);
    return s;
}
/** After a call that may write its buffers: a heap buffer's elements, and the position and limit the runtime left. */
export function nioBack(b: any, s: any): void {
    if (b === null || b === undefined || s === null) return;
    const N = NIO;
    const heap = nioHeap.get(s);
    const lim = s.limit(), pos = s.position();
    if (heap === undefined) {
        if (lim !== N.limit(b)) N.setLimit(b, lim);
        if (pos !== N.position(b)) N.setPosition(b, pos);
        return;
    }
    nioHeap.delete(s);
    const [a, d, from, copy, pos0, lim0] = heap;
    arrBackAt(a, copy, d, from, copy.length);
    if (lim !== lim0) N.setLimit(b, pos0 + lim);
    if (pos !== 0) N.setPosition(b, pos0 + pos);
}

/**
 * The module's arrays as natives of libraries compiled to WebAssembly reach them (jvm/jni's
 * useModuleArrays): each range JNI asks for copied straight between the array and the library's
 * memory, directly for native memory and through the transfer page for a library with its own memory.
 */
// Indexed by the compiler's $arrKind. Packed types with the same width have distinct Java identities.
const ARR_SIZE = [-1, 1, 2, 4, 8, 4, 8, 0, 1, 2];
const ARR_NAME = ['', 'i8', 'i16', 'i32', 'i64', 'f32', 'f64', 'any', 'u8', 'u16'];
const ARR_DESC = ['', '[B', '[S', '[I', '[J', '[F', '[D', '[Ljava/lang/Object;', '[Z', '[C'];

/** Legacy jaggl erases heap arrays and direct buffers to Object, with a separate byte offset. */
export function legacyGLIn(v: any, readOnly: boolean): any {
    if (v == null) return null;
    const kind = ex.$arrKind(v);
    if (kind) {
        const d = ARR_DESC[kind];
        return readOnly && isPrim(d) ? view1(v, d) : jniIn(v, d);
    }
    if (NIO && CLASS_NAMES[ex.$classId(v)]?.startsWith('$wasm/java/nio/')) return nioIn(v, -1);
    return toJs(v);
}
export function moduleArrays(native: WebAssembly.Memory): any {
    return {
        elementSize: (v: any) => ARR_SIZE[ex.$arrKind(v)],
        length: (a: any) => ex.$arrLen(a),
        read(a: any, start: number, length: number, memory: WebAssembly.Memory, address: number): void {
            const kind = ex.$arrKind(a);
            if (memory === native) {
                TO_MEM[ARR_NAME[kind]](a, start, length, address);
                return;
            }
            const dest = new Uint8Array(memory.buffer, address, length * ARR_SIZE[kind]);
            transferBytes(a, ARR_NAME[kind], start, ARR_SIZE[kind], dest, false);
        },
        write(a: any, start: number, length: number, memory: WebAssembly.Memory, address: number): void {
            const kind = ex.$arrKind(a);
            if (memory === native) {
                FROM_MEM[ARR_NAME[kind]](a, start, length, address);
                return;
            }
            const src = new Uint8Array(memory.buffer, address, length * ARR_SIZE[kind]);
            transferBytes(a, ARR_NAME[kind], start, ARR_SIZE[kind], src, true);
        },
        get: (a: any, i: number) => toJs(ex.$arrGet_any(a, i)),
        set: (a: any, i: number, v: any) => ex.$arrSet_any(a, i, fromJs(v)),
    };
}

// arrays a runtime object keeps and fills later (PixelGrabber)
const retained = new WeakMap<object, [any, any, string]>();
export function retain(obj: any, a: any, t: any, d: string): void {
    if (obj && a) retained.set(obj, [a, t, d]);
}
export function restore(r: any): void {
    const x = retained.get(toJs(r));
    if (x) arrBack(x[0], x[1], x[2]);
}

// ---- JNI: what a native call sees
/**
 * The arrays the current (outermost) native call has seen, wasm array -> its JS form (typed
 * array, or JS array of mirrors), and back. Copied back to the module when the call returns, and
 * kept in step around the calls it makes into the module.
 */
export const jni = {
    depth: 0,
    /**
     * Whether the innermost native call is into a library compiled to WebAssembly (sw3d, hw3d,
     * jagtheora): it reaches arrays only through JNI's array functions, which copy just the
     * ranges it asks for (moduleArrays), so the arrays it sees stay the module's own.
     */
    lib: false,
    /** Whether jvm/jni takes the module's arrays (useModuleArrays registered at boot). */
    moduleArrays: false,
};
const seen = new Map<any, any>();
const seenBack = new Map<any, any>();
const seenList: Array<[any, any, string]> = [];
const isPrim = (d: string) => d.length === 2 && d[0] === '[' && 'ZBSCIJFD'.includes(d[1]);

/** A wasm value of descriptor \`d\` as a native sees it. */
export function jniIn(v: any, d: string): any {
    if (v === null || v === undefined) return null;
    if (d[0] !== '[') return d === 'Ljava/lang/String;' ? v : toJs(v);
    if (jni.lib) return v;
    let t = jni.depth > 0 ? seen.get(v) : undefined;
    if (t !== undefined) return t;
    if (isPrim(d)) t = arrToJs(v, d);
    else {
        const n = ex.$arrLen(v);
        t = new Array(n);
        const ed = d.slice(1);
        for (let i = 0; i < n; i++) t[i] = jniIn(ex.$arrGet_any(v, i), ed);
    }
    if (jni.depth > 0) {
        seen.set(v, t);
        seenBack.set(t, v);
        seenList.push([v, t, d]);
    }
    return t;
}
/** What a native gives back, of descriptor \`d\`, as a wasm value. */
export function jniOut(v: any, d: string): any {
    if (v === null || v === undefined) return null;
    if (d[0] !== '[') return fromJs(v);
    const w = seenBack.get(v);
    if (w !== undefined) return w;
    if (isPrim(d)) return arrFromJs(v, d);
    if (!Array.isArray(v)) return v; // already a wasm array
    const n = v.length;
    const a = ex.$arrNew_any(n);
    const ed = d.slice(1);
    for (let i = 0; i < n; i++) ex.$arrSet_any(a, i, jniOut(v[i], ed));
    return a;
}
/** A JS array of elements the runtime may have changed, back into the wasm array it came from. */
export function objBack(a: any, t: any, d: string): void {
    if (a === null || a === undefined || t === null || t === undefined) return;
    const ed = d.slice(1);
    for (let i = 0; i < t.length; i++) ex.$arrSet_any(a, i, jniOut(t[i], ed));
}
function syncOut(): void {
    for (const [a, t, d] of seenList) {
        if (isPrim(d)) arrBack(a, t, d);
        else for (let i = 0; i < t.length; i++) ex.$arrSet_any(a, i, jniOut(t[i], d.slice(1)));
    }
}
function syncIn(): void {
    for (const [a, t, d] of seenList) {
        if (isPrim(d)) arrInto(a, t, d);
        else for (let i = 0; i < t.length; i++) t[i] = jniIn(ex.$arrGet_any(a, i), d.slice(1));
    }
}
/** The end of a native call: at the outermost, what it saw goes back to the module. */
export function jniExit(): void {
    if (--jni.depth > 0) return;
    if (seenList.length) {
        syncOut();
        seen.clear();
        seenBack.clear();
        seenList.length = 0;
    }
}
/**
 * JavaScript calling a client method with arrays, or while a native call is active: what the
 * native has written goes to the module first, and what the method wrote comes back after.
 * A JS typed array the module has not seen goes as a copy, copied back after.
 */
export function callIn(name: string, self: any, args: any[], params: string[], ret: string): any {
    const active = jni.depth > 0;
    if (active) syncOut();
    const fresh: Array<[any, any, string]> = [];
    const conv = params.map((d, i) => {
        const v = args[i];
        if (d === 'Z') return v ? 1 : 0;
        if (d === 'J') return toLong(v);
        if (d === 'Ljava/lang/String;') return v ?? null;
        if (d[0] === '[') {
            if (v === null || v === undefined) return null;
            const w = seenBack.get(v);
            if (w !== undefined) return w;
            const a = jniOut(v, d);
            if (isPrim(d) && a !== v) fresh.push([a, v, d]);
            return a;
        }
        if (d[0] === 'L') return fromJs(v);
        return toNum(v);
    });
    const f = ex[name];
    const rv = self === undefined ? f(...conv) : f(self, ...conv);
    for (const [a, t, d] of fresh) arrInto(a, t, d);
    if (active) syncIn();
    if (ret === 'Z') return rv !== 0;
    if (ret === 'V') return undefined;
    if (ret === 'Ljava/lang/String;') return rv;
    if (ret[0] === 'L' || ret[0] === '[') return jniIn(rv, ret);
    return rv;
}

// ---- calls
const promising = new Map<string, any>();
export function promisingExport(name: string): any {
    let f = promising.get(name);
    if (!f) {
        f = WebAssembly.promising(ex[name]);
        promising.set(name, f);
    }
    return f;
}
export function spawn(name: string, args: any[]): void {
    // an async client method not awaited: it runs on its own stack, as TypeScript would let it
    void promisingExport(name)(...args).catch((err: unknown) => console.error('[lazarus] uncaught in ' + name, err));
}
export function strOf(v: any): string {
    if (typeof v === 'string') return v;
    if (v === null || v === undefined) return 'null';
    if (typeof v === 'object' && ex.$classId(v) >= 0) {
        const p = toJs(v);
        if (p && typeof p.toString === 'function' && p.toString !== Object.prototype.toString) return String(p);
        return CLASS_NAMES[ex.$classId(v)] + '@wasm';
    }
    return String(v);
}
`;

// ---------------------------------------------------------------- wasm-boot.ts

const bootOut = `// Generated by rs-lazarus std/tools/wasm/glue.ts: boots the WasmGC build of this client
// (client.wasm). Regenerating overwrites this file.
/* eslint-disable */
// @ts-nocheck
${bootMods.lines([...bootImports, "import { showClientBootError } from './std/web/page-link';"])}
import {
    ex, setExports, TRANSFER_BYTES, DEBUG, CLASS_NAMES, toJs, fromJs, makePeer, toLong, toNum, arrToJs, viewsIn, view1, arrBack, arrBackAt, arrFromJs,
    retain, restore, jni, jniIn, jniOut, jniExit, legacyGLIn, objBack, rangeView, rangeBack, promisingExport, spawn, strOf,
    keep, refreshKeptArray, flushKeptArray, moduleArrays, useNio, nioIn, nioBack,
} from './wasm-rt';
import { MIRROR_BY_CLASS${bootClientNames.length ? ', ' + bootClientNames.join(', ') : ''} } from './wasm-mirrors';
${jniMod ? `const JniMethod = ${jniMod}.JniMethod;` : ''}

if (typeof WebAssembly === 'undefined' || typeof WebAssembly.Suspending !== 'function' || typeof WebAssembly.promising !== 'function' || !WebAssembly.JSTag) {
    showClientBootError('This client requires WebAssembly promise integration and exception handling. Use Safari 27, Chrome or Edge 137, Firefox 153, or later.');
    throw new Error('[lazarus] this browser lacks WebAssembly JavaScript Promise Integration or exception handling');
}

// a literal marked \\u0002 holds a lone surrogate, its units outside ASCII written as \\uXXXX
const STRINGS: string[] = ${JSON.stringify(meta.strings)}.map((s: string) =>
    s.charCodeAt(0) === 2 ? s.slice(1).replace(/\\\\u([0-9a-f]{4})/g, (_: string, h: string) => String.fromCharCode(parseInt(h, 16))) : s,
);
// the performance overlay names the build
(globalThis as any).lazarusBuild = 'WasmGC';

${jniMethods.join('\n')}

const awaitCounts = new Map<string, number>();
(globalThis as any).lazarusAwaitCounts = awaitCounts;
const pendingAwaits = new Map<string, number>();
(globalThis as any).lazarusPendingAwaits = pendingAwaits;
function awaitStart(key: string): number {
    const n = (awaitCounts.get(key) ?? 0) + 1;
    awaitCounts.set(key, n);
    if (n <= 3) console.log("[wasm] await", key);
    pendingAwaits.set(key, (pendingAwaits.get(key) ?? 0) + 1);
    return performance.now();
}
const awaitTime = new Map<string, number>();
(globalThis as any).lazarusAwaitTime = awaitTime;
function awaitEnd(key: string, t: number): void {
    awaitTime.set(key, (awaitTime.get(key) ?? 0) + performance.now() - t);
    pendingAwaits.set(key, (pendingAwaits.get(key) ?? 1) - 1);
    if ((awaitCounts.get(key) ?? 0) <= 3) console.log("[wasm] resumed after " + (performance.now() - t).toFixed(1) + " ms:", key);
}
/** A cast to a runtime class or interface: the value, or a ClassCastException (checkCast's). */
function castTo(v: any, C: any, name: string): any {
    if (v !== null && v !== undefined && !(toJs(v) instanceof C)) throw new ${CCE}('cannot cast to ' + name);
    return v;
}
function instanceOf(v: any, C: any, name: string): boolean {
    const r = toJs(v) instanceof C;
    if (DEBUG && !r && v !== null) console.log("[wasm] not a " + name + ":", v);
    return r;
}
/** A wasm trap as the exception the TypeScript build throws for the same fault. */
function javaTrap(e: any): any {
    // Some engines expose a thrown JS value as a tagged exception across the try trampoline.
    if (e instanceof WebAssembly.Exception && e.is(WebAssembly.JSTag)) return e.getArg(WebAssembly.JSTag, 0);
    if (!(e instanceof WebAssembly.RuntimeError)) return e;
    if (DEBUG) console.log('[wasm] trap:', e.message, e.stack);
    const m = String(e.message);
    // String.charAt past the end (the js-string builtin): as the runtime's charAt throws
    if (/string offset/.test(m)) return new RangeError('StringIndexOutOfBoundsException');
    if (/out of bounds/i.test(m)) return new RangeError('ArrayIndexOutOfBoundsException');
    // array.new of a negative length (a huge unsigned one to wasm)
    if (/array is too large/.test(m)) return ${newNASE};
    if (/null/.test(m)) return new ${NPE}();
    if (/by zero/.test(m)) return new RangeError('ArithmeticException: / by zero');
    if (/cast/.test(m)) return new ${CCE}();
    // wasm-opt turns a trap it proves certain (a field never set, so always null; a constant zero
    // divisor) into \`unreachable\`, which no longer says which: a runtime exception of no class,
    // as the TypeScript build's TypeError or RangeError would be (the front end and backend report
    // every \`unreachable\` of their own as an unsupported construct, so none is left in a clean build)
    if (/unreachable/.test(m)) return new RangeError('RuntimeException: a trap wasm-opt proved certain (null, / by zero or cast)');
    return e;
}
function unsupported(key: string): never {
    throw new Error('[lazarus] unsupported runtime member ' + key);
}

/** The deferred native initializers' exports, by the full name the module passes. */
const DEFERRED: Record<string, string> = ${JSON.stringify(Object.fromEntries(meta.exports.filter(([full]) => full.includes('.$defer'))))};

const GLUE: any = {
    str: {
        int: (v: number) => String(v),
        bool: (v: boolean) => (v ? 'true' : 'false'),
        long: (v: bigint) => String(v),
        num: (v: number) => String(v),
        ofString: (v: any) => strOf(v),
        eq: (a: any, b: any) => a === b,
    },
    js: {
        await: (p: any) => p,
        typeIs: (v: any, t: string) => typeof toJs(v) === t,
    },
    jni: {
        // a static initializer that calls natives runs before the first of those natives
        defer: (owners: string, exp: string) => ${jniMod ? `${jniMod}.deferNativeInit(owners.split(','), () => ex[DEFERRED[exp]]())` : 'undefined'},
    },
    Object: { new_: () => ({}) },
};

// the current fiber, one cell for the module (global.get / global.set) and the runtime
const fiberGlobal = new WebAssembly.Global({ value: 'f64', mutable: true }, 0);
${useFiberCell}(fiberGlobal);
// native memory: the module's memory 0
const nativeMem: WebAssembly.Memory = ${nativeMemory};
// the module's monitors: threads waiting for each object's monitor (monitor_block)
const monitorQueues = new WeakMap<object, Array<() => void>>();

const imports: any = {
    std: {
${std.join('\n')}
    },
    glue: {
${glueEntries}
    },
    Math: {
        sin: Math.sin, cos: Math.cos, tan: Math.tan, asin: Math.asin, acos: Math.acos, atan: Math.atan,
        exp: Math.exp, log: Math.log, cbrt: Math.cbrt, atan2: Math.atan2, pow: Math.pow, random: Math.random,
    },
    str: Object.fromEntries(STRINGS.map((s, i) => [String(i), s])),
    // JS string builtins: the engine's own when it has them (compile option below), else these
    'wasm:js-string': {
        test: (v: unknown) => (typeof v === 'string' ? 1 : 0),
        length: (s: string) => s.length,
        charCodeAt: (s: string, i: number) => {
            const c = s.charCodeAt(i);
            if (c !== c) throw new WebAssembly.RuntimeError('string offset out of bounds');
            return c;
        },
    },
    env: { jstag: (WebAssembly as any).JSTag, fiber: fiberGlobal, native: nativeMem },
};

// ?wasmdebug: count every plain runtime call
const TRY_OWNERS: Record<string, string> = ${JSON.stringify(tryOwners)};
const STD_NAMES: Record<string, string> = ${JSON.stringify(debugNames ? Object.fromEntries(meta.imports.filter(([m]) => m === 'std').map(([, full, short]) => [short, full])) : {})};
const callCounts = new Map<string, number>();
(globalThis as any).lazarusCallCounts = callCounts;
if (DEBUG) {
    for (const [k, f] of Object.entries(imports.std)) {
        if (typeof f !== "function") continue;
        const label = STD_NAMES[k] ?? k;
        imports.std[k] = (...a: any[]) => {
            callCounts.set(label, (callCounts.get(label) ?? 0) + 1);
            return (f as any)(...a);
        };
    }
    // and the try trampolines (glue.try:<n>), by their owner (dev builds)
    for (const [k, label] of Object.entries(TRY_OWNERS)) {
        const f = imports.glue[k];
        if (typeof f !== "function") continue;
        imports.glue[k] = (...a: any[]) => {
            callCounts.set(label, (callCounts.get(label) ?? 0) + 1);
            return (f as any)(...a);
        };
    }
}

async function loadClient(): Promise<void> {
    // wasm/client.wasm: baked into the bundle like the client's other wasm files, else fetched
    const bytes = await ${wasmBytes}('/wasm/client.wasm');
    if (bytes === null) throw new Error('client.wasm not found');
    const { instance } = await (WebAssembly as any).instantiate(bytes, imports, { builtins: ['js-string'] });
    setExports(instance.exports, ${transferAddress});
${jniMod ? `    // natives of libraries compiled to WebAssembly take the module's arrays as they are\n    if (instance.exports.$arrKind && typeof ${jniMod}.useModuleArrays === 'function') {\n        ${jniMod}.useModuleArrays(moduleArrays(nativeMem));\n        jni.moduleArrays = true;\n    }\n` : ''}${keptArrays ? `    ${keptArrays}.refresh = refreshKeptArray;\n    ${keptArrays}.flush = flushKeptArray;\n` : ''}${softTrim ? `    ${softTrim}\n` : ''}${nioSetup ? `    ${nioSetup}\n` : ''}    (globalThis as any).lazarusWasm = instance.exports;
    (globalThis as any).lazarusImports = imports;
    instance.exports.init();
}

void loadClient().then(() => {
${bootBody.join('\n').trim().split('\n').map((l) => '    ' + l).join('\n')}
}).catch((err) => {
    if (err instanceof WebAssembly.CompileError) showClientBootError('The browser could not compile the game client. ' + err.message);
    console.error('[lazarus] Failed to load client.wasm:', err);
});
`;

writeFileSync(join(srcDir, 'wasm-rt.ts'), rtOut);
writeFileSync(join(srcDir, 'wasm-mirrors.ts'), mirrorsOut);
writeFileSync(join(srcDir, 'wasm-boot.ts'), bootOut);
console.error(`glue: ${std.length} runtime members (${jniMethods.length} natives), ${mirrorClasses.length} mirrors, ${jsBodies.length} JS-side modules -> src/wasm-{rt,mirrors,boot}.ts`);
